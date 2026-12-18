//! 20M 随机音符编辑链路基准（配合 Tracy 调试点）。
//!
//! 覆盖六条链路：
//! 1. 音符插入（20M 乱序音符一次批量插入）
//! 2. 音符批量选中（全选 `select_all_notes` + 框选全链路）
//! 3. 音符复制粘贴（`build_clipboard_binary` + `paste_binary_payload`）
//! 4. 音符删除（全选批量删除 + 中部 10% 连续区间）
//! 5. MIDI + 工程文件导出（`export_midi` / `from_midi_document` / 文件夹入口）
//! 6. 撤销重做（删除 Snapshot 回退 / 重放）
//!
//! 默认随机数据集 2000W 音符（`LUMINO_CHAINS_BENCH_NOTES` 可调）。
//! 构建并抓取 Tracy（基准统一用 fast-release，编译更快）：
//! ```text
//! cargo bench -p lumino-rs --bench edit_chains_bench --features tracy --profile fast-release
//! tracy-capture -o edit_chains.tracy -s 120
//! ```
//! 环境变量：
//! - `LUMINO_CHAINS_BENCH_NOTES`：随机音符数（默认 20_000_000）
//! - `LUMINO_CHAINS_BENCH_CYCLES`：编辑链路轮数（默认 2）
//! - `LUMINO_CHAINS_BENCH_EXPORT_CYCLES`：导出轮数（默认 1，20M 导出较重）
//! - `LUMINO_CHAINS_BENCH_SEED`：随机种子（默认 0x5EED_2026）

use std::time::Instant;

#[path = "edit_chains_bench/data.rs"]
mod data;
#[path = "edit_chains_bench/export.rs"]
mod export;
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
/// 默认随机种子。
const DEFAULT_SEED: u64 = 0x5EED_2026;

fn main() {
    println!("=== Lumino 编辑链路基准（随机数据集 + Tracy 调试点）===");
    let note_count = env_usize("LUMINO_CHAINS_BENCH_NOTES", DEFAULT_NOTES);
    let cycles = env_usize("LUMINO_CHAINS_BENCH_CYCLES", DEFAULT_CYCLES);
    let export_cycles = env_usize("LUMINO_CHAINS_BENCH_EXPORT_CYCLES", DEFAULT_EXPORT_CYCLES);
    let seed = env_u64("LUMINO_CHAINS_BENCH_SEED", DEFAULT_SEED);
    println!(
        "配置: 音符 {note_count} | 编辑轮数 {cycles} | 导出轮数 {export_cycles} | seed 0x{seed:X}"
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
    let dataset = data::generate_random_notes(note_count, seed);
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
    ops::run_select_all(&mut stats, &dataset.notes, dataset.total_ticks, cycles);
    ops::run_marquee_select(&mut stats, &dataset.notes, dataset.total_ticks, cycles);
    ops::run_copy_paste(&mut stats, &dataset.notes, dataset.total_ticks, cycles);
    ops::run_delete(&mut stats, &dataset.notes, dataset.total_ticks, cycles);
    ops::run_undo_redo(&mut stats, &dataset.notes, dataset.total_ticks, cycles);
    export::run_export(
        &mut stats,
        &dataset.notes,
        dataset.total_ticks,
        export_cycles,
    );

    stats.report();
    println!("=== 完成 ===");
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
