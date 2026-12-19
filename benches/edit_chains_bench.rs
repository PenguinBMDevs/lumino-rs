//! 20M 随机音符编辑链路基准（配合 Tracy 调试点）。
//!
//! 覆盖链路：
//! 1. 音符插入（20M 乱序音符一次批量插入，另含多轨分摊插入）
//! 2. 音符批量选中（全选 `select_all_notes` + 框选全链路）
//! 3. 音符复制粘贴（`build_clipboard_binary` + `paste_binary_payload`）
//! 4. 音符删除（全选批量删除 + 中部 10% 整块/错块连续区间对照，另含多轨走带全选删除）
//! 5. MIDI + 工程文件导出（延迟快照构建 / `export_midi` / 文件夹入口 + 完整链路）
//! 6. 撤销重做（删除 Snapshot 回退 / 重放）
//! 7. 素材（`.lmmaterial`）单轨 / 多轨导出与加载全链路（含素材库扫描预览）
//!
//! 修改类链路统一拆成「文档提交 / 下一帧消费（UI 线程渲染实例重建）/ 完整链路」
//! 三行口径：数据层是延迟消费的，单独看提交阶段会漏掉整轨实例重建成本；消费
//! 计时不含渲染线程的 GPU 上传与绘制。素材导出/加载同样按「构建/解码 + 下一帧
//! 消费 + 释放」全链路计量。
//!
//! 默认随机数据集 2000W 音符（`LUMINO_CHAINS_BENCH_NOTES` 可调）；多轨模式把
//! 同一批 2000W 音符按轮转分摊到 N 轨（`LUMINO_CHAINS_BENCH_TRACKS`，默认 4）。
//! 构建并抓取 Tracy（基准统一用 fast-release，编译更快）：
//! ```text
//! cargo bench -p lumino-rs --bench edit_chains_bench --features tracy --profile fast-release
//! tracy-capture -o edit_chains.tracy -s 120
//! ```
//! 环境变量：
//! - `LUMINO_CHAINS_BENCH_NOTES`：随机音符数（默认 20_000_000）
//! - `LUMINO_CHAINS_BENCH_CYCLES`：编辑链路轮数（默认 2）
//! - `LUMINO_CHAINS_BENCH_EXPORT_CYCLES`：导出轮数（默认 1，20M 导出较重）
//! - `LUMINO_CHAINS_BENCH_MATERIAL_CYCLES`：素材导出+加载轮数（默认 1；0 = 跳过素材基准）
//! - `LUMINO_CHAINS_BENCH_TRACKS`：多轨模式音轨数（默认 4）
//! - `LUMINO_CHAINS_BENCH_SEED`：随机种子（默认 0x5EED_2026）

use std::time::Instant;

#[path = "edit_chains_bench/consume.rs"]
mod consume;
#[path = "edit_chains_bench/data.rs"]
mod data;
#[path = "edit_chains_bench/export.rs"]
mod export;
#[path = "edit_chains_bench/material.rs"]
mod material;
#[path = "edit_chains_bench/multitrack.rs"]
mod multitrack;
#[path = "edit_chains_bench/ops.rs"]
mod ops;
#[path = "edit_chains_bench/stats.rs"]
mod stats;

use stats::BenchStats;

/// 默认随机音符数：2000W。
const DEFAULT_NOTES: usize = 20_000_000;
/// 默认编辑链路轮数（另加装配不计时）。
const DEFAULT_CYCLES: usize = 2;
/// 默认导出处数（20M 音符导出耗时/内存较高）。
const DEFAULT_EXPORT_CYCLES: usize = 1;
/// 默认为素材导出+加载轮数（20M 素材构建+归档压缩较重）。
const DEFAULT_MATERIAL_CYCLES: usize = 1;
/// 默认多轨模式音轨数（2000W 音符按轮转分摊）。
const DEFAULT_TRACKS: usize = 4;
/// 默认随机种子。
const DEFAULT_SEED: u64 = 0x5EED_2026;

fn main() {
    println!("=== Lumino 编辑链路基准（随机数据集 + Tracy 调试点）===");
    let note_count = env_usize("LUMINO_CHAINS_BENCH_NOTES", DEFAULT_NOTES);
    let cycles = env_usize("LUMINO_CHAINS_BENCH_CYCLES", DEFAULT_CYCLES);
    let export_cycles = env_usize("LUMINO_CHAINS_BENCH_EXPORT_CYCLES", DEFAULT_EXPORT_CYCLES);
    let material_cycles = env_usize_allow_zero(
        "LUMINO_CHAINS_BENCH_MATERIAL_CYCLES",
        DEFAULT_MATERIAL_CYCLES,
    );
    let multi_tracks = env_usize("LUMINO_CHAINS_BENCH_TRACKS", DEFAULT_TRACKS);
    let seed = env_u64("LUMINO_CHAINS_BENCH_SEED", DEFAULT_SEED);
    println!(
        "配置: 音符 {note_count} | 编辑轮数 {cycles} | 导出轮数 {export_cycles} | 素材轮数 {material_cycles} | 多轨数 {multi_tracks} | seed 0x{seed:X}"
    );
    println!(
        "Tracy: {}",
        if cfg!(feature = "tracy") {
            "已启用（tracy-client 自动启动，可用 tracy-capture 抓取 zone）"
        } else {
            "未启用（构建时加 --features tracy 可抓取 zone）"
        }
    );
    println!();

    let t_gen = Instant::now();
    let mut dataset = data::generate_random_notes(note_count, seed);
    println!(
        "随机数据集: {} 音符 | total_ticks {} | 生成+排序 {:.2}s",
        dataset.notes.len(),
        dataset.total_ticks,
        t_gen.elapsed().as_secs_f64()
    );

    let mut stats = BenchStats::new();

    ops::run_insert(
        &mut stats,
        &dataset.random_insert_notes,
        dataset.total_ticks,
        cycles,
    );
    // 多轨插入复用同一批乱序输入（按轮转分摊到多轨；不消费随机原始列表）。
    multitrack::run_multitrack_insert(
        &mut stats,
        &dataset.random_insert_notes,
        dataset.total_ticks,
        multi_tracks,
        cycles,
    );
    // 乱序输入仅插入链路需要，释放 2000W 副本以给后续导出/素材基准留内存。
    dataset.random_insert_notes = Vec::new();

    ops::run_select_all(&mut stats, &dataset.notes, dataset.total_ticks, cycles);
    ops::run_marquee_select(&mut stats, &dataset.notes, dataset.total_ticks, cycles);
    ops::run_copy_paste(&mut stats, &dataset.notes, dataset.total_ticks, cycles);
    ops::run_delete(&mut stats, &dataset.notes, dataset.total_ticks, cycles);
    multitrack::run_multitrack_delete(
        &mut stats,
        &dataset.notes,
        dataset.total_ticks,
        multi_tracks,
        cycles,
    );
    ops::run_undo_redo(&mut stats, &dataset.notes, dataset.total_ticks, cycles);
    export::run_export(
        &mut stats,
        &dataset.notes,
        dataset.total_ticks,
        export_cycles,
    );
    if material_cycles > 0 {
        let notes = std::mem::take(&mut dataset.notes);
        material::run_material(
            &mut stats,
            notes,
            dataset.total_ticks,
            multi_tracks,
            material_cycles,
        );
    }

    stats.report();
    println!("=== 完成 ===");
}

/// 读取非负整数环境变量（0 表示跳过可选链路；缺失/非法回退默认值）。
fn env_usize_allow_zero(key: &str, default: usize) -> usize {
    std::env::var(key)
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(default)
}

/// 读取正整数环境变量（缺失/非法/为 0 时回退默认值）。
fn env_usize(key: &str, default: usize) -> usize {
    std::env::var(key)
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .filter(|&v| v > 0)
        .unwrap_or(default)
}

/// 读取 u64 环境变量（缺失/非法时回退默认值）。
fn env_u64(key: &str, default: u64) -> u64 {
    std::env::var(key)
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(default)
}
