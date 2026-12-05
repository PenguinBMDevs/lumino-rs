//! H-D1 边界守卫：`ui` 生产代码不得新增线程与阻塞文件 IO。
//!
//! 基线来自 `docs/2026-12-05-UI-D1-App层职责边界.md` 的实测值（2026-12-05）：
//!
//! - Root 侧 `thread::spawn`：**6 处 / 5 文件**（H-D1a 已迁移设备枚举 2 处，
//!   D1b~D1d 剩余迁移目标，只能减）；
//! - Host 侧 `thread::Builder`：**1 处 / `host.rs`**（窗口壳层定时重绘，永久允许）；
//! - `std::fs::`：**19 处 / 4 文件**（D1c~D1d 迁移目标，只能减）；
//! - Root 持有的后台接收端：**4 处 / `root.rs`**（D1a 已删除 2 个设备扫描
//!   `Receiver`，D1b~D1d 迁移目标，只能减）。
//!
//! 用守卫而不是 CI 规则的理由：基线写死在测试里，新增一行就红；迁移掉一片
//! 也要同步下调基线，等于强制把进展写回设计稿。允许清单**只能减不能增**。
//!
//! H-D1e 追加：`ui_dirty = true` 后紧跟 `request_redraw` 的两件套也不得再出现，
//! 统一走 `host::invalidate`；只置脏 / 条件置脏的直写保留，但必须自行安排重绘。

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

/// 允许出现的线程站点（相对 `crates/editor/ui/src`，正斜杠）。
///
/// `host.rs` 的 1 处是 `schedule_redraw_at` 的定时重绘线程，属窗口壳层职责。
const THREAD_SPAWN_BASELINE: &[(&str, usize)] = &[
    ("host.rs", 1),
    ("root/file_dialog.rs", 2),
    ("root/handlers/material/scan.rs", 1),
    ("root/handlers/sidebar/i2m.rs", 1),
    ("root/handlers/sidebar/right_sidebar.rs", 1),
];

/// Root 允许持有的后台接收端数量（D1 目标：6 → 0；H-D1a 已删除 2 个设备扫描通道）。
///
/// 统计口径：`root.rs` 中 `Option<std::sync::mpsc::Receiver` 与
/// `file_dialog::DialogRx)` 的出现次数（都只出现在字段声明上）。
const ROOT_RECEIVER_BASELINE: usize = 4;

/// 允许出现的阻塞文件 IO 站点（相对 `crates/editor/ui/src`，正斜杠）。
const BLOCKING_FS_BASELINE: &[(&str, usize)] = &[
    ("right_sidebar/convert.rs", 5),
    ("right_sidebar/i2m_cache.rs", 9),
    ("right_sidebar/material.rs", 3),
    ("root/handlers/material/menu.rs", 2),
];

fn collect_production_rs(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if path.file_name().is_some_and(|name| name == "tests") {
                continue;
            }
            collect_production_rs(&path, out);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            let is_test_file =
                name == "tests.rs" || name.ends_with("_tests.rs") || name.starts_with("tests_");
            if !is_test_file {
                out.push(path);
            }
        }
    }
}

fn production_counts(needles: &[&str]) -> BTreeMap<String, usize> {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    collect_production_rs(&src, &mut files);

    let mut counts = BTreeMap::new();
    for path in files {
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        let total: usize = needles
            .iter()
            .map(|needle| text.match_indices(needle).count())
            .sum();
        if total > 0 {
            let relative = path
                .strip_prefix(&src)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");
            counts.insert(relative, total);
        }
    }
    counts
}

fn assert_baseline(actual: &BTreeMap<String, usize>, baseline: &[(&str, usize)], kind: &str) {
    let expected: BTreeMap<String, usize> = baseline
        .iter()
        .map(|(path, count)| ((*path).to_string(), *count))
        .collect();

    let mut problems = Vec::new();
    for (path, count) in actual {
        match expected.get(path) {
            Some(allowed) if count <= allowed => {}
            Some(allowed) => problems.push(format!(
                "{path}: {count} 处（基线 {allowed}）—— {kind} 只能减不能增；\
                 确需新增请先在 D1 设计稿登记 owner 与回滚点"
            )),
            None => problems.push(format!(
                "{path}: {count} 处 —— 新 {kind} 站点；\
                 D1 的目标是 Root 零线程/零阻塞 IO，请把工作交给 Runner 或 Host"
            )),
        }
    }
    for (path, allowed) in &expected {
        match actual.get(path) {
            None => problems.push(format!(
                "{path}: 已无 {kind} 站点，但基线仍写着 {allowed}—— \
                 迁移完成请同步下调基线（这是棘轮，不是白名单）"
            )),
            Some(count) if count < allowed => problems.push(format!(
                "{path}: {count} 处，低于基线 {allowed}—— \
                 迁移完成请同步下调基线（这是棘轮，不是白名单）"
            )),
            _ => {}
        }
    }

    assert!(
        problems.is_empty(),
        "{kind} 边界检查失败：\n{}",
        problems.join("\n")
    );
}

/// Root 不得新增线程；Host 的定时重绘线程是唯一例外。
#[test]
fn thread_sites_do_not_grow() {
    let actual = production_counts(&["thread::spawn", "thread::Builder"]);
    assert_baseline(&actual, THREAD_SPAWN_BASELINE, "线程");
}

/// Root 不得新增阻塞文件 IO；迁移掉一处就同步下调基线。
#[test]
fn blocking_fs_sites_do_not_grow() {
    let actual = production_counts(&["std::fs::"]);
    assert_baseline(&actual, BLOCKING_FS_BASELINE, "文件 IO");
}

/// Root 不得新增后台接收端；迁移一片就同步下调基线。
#[test]
fn root_receivers_do_not_grow() {
    let root_rs = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/root.rs");
    let text = fs::read_to_string(&root_rs).expect("读取 root.rs");
    let receivers = text.matches("Option<std::sync::mpsc::Receiver").count()
        + text.matches("file_dialog::DialogRx)").count();
    assert_eq!(
        receivers, ROOT_RECEIVER_BASELINE,
        "Root 后台接收端必须只减不增（当前 {receivers}，基线 {ROOT_RECEIVER_BASELINE}）；\
         迁移完成请同步下调基线（这是棘轮，不是白名单）"
    );
}

/// 「`ui_dirty = true` + `request_redraw`」两件套不得再出现。
///
/// H-D1e 之后唯一入口是 `host::invalidate`（`update_root*` 已内置）；直写
/// `ui_dirty` 只允许「只置脏 / 条件置脏」且由同一函数稍后安排重绘。
#[test]
fn invalidate_pairs_do_not_reappear() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    collect_production_rs(&src, &mut files);

    let mut offenders = Vec::new();
    for path in files {
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        let lines: Vec<&str> = text.lines().collect();
        for (idx, line) in lines.iter().enumerate() {
            let trimmed = line.trim();
            if !trimmed.contains("ui_dirty = true;") || trimmed.starts_with("//") {
                continue;
            }
            let next = lines[idx + 1..]
                .iter()
                .map(|line| line.trim())
                .find(|line| !line.is_empty() && !line.starts_with("//"));
            if !next.is_some_and(|next| next.ends_with("window_ctx.window.request_redraw();")) {
                continue;
            }
            // `invalidate` 自身就是唯一的「置脏 + 重绘」实现，跳过它。
            let previous = lines[..idx]
                .iter()
                .map(|line| line.trim())
                .rev()
                .find(|line| !line.is_empty());
            if previous.is_some_and(|line| line.contains("fn invalidate")) {
                continue;
            }
            let relative = path
                .strip_prefix(&src)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");
            offenders.push(format!("{relative}:{}", idx + 1));
        }
    }

    assert!(
        offenders.is_empty(),
        "发现直写两件套（ui_dirty = true + request_redraw）：{}；\
         统一改用 host::invalidate（H-D1e）",
        offenders.join(", ")
    );
}
