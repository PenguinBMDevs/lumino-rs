//! 彩色覆盖光栅：key × tick 单元记录 PFA 画家序最高的两条**不同轨道**
//! 候选，直接按屏幕像素采样出图。
//!
//! PFA 画家序优先级为 `(start_tick, 轨下标)` 最大者（后起音符覆盖先起音符，
//! 同起点由更高轨下标胜出）。单元保存按优先级排序的两条不同轨道：第一条被
//! 当前轨/静音轨排除时，仍能回退到第二条可见轨，而不是留下空洞；第三条及
//! 以后在单元粒度上不再区分——这个分辨率下同一像素已有两条候选，视觉差异
//! 小于 1px。
//!
//! 基础 bin = 8 tick，逐层 2:1 合并；单层单元数上限见 [`MAX_COVERAGE_CELLS`]
//! 与 [`CoverageCell::MAX_CELLS`]（16B 单元按 4 单元折 1 旧 u32 单元控内存）。

use lumino_midi_model::{MidiDocument, NoteEvent};

use super::DensityPyramid;
use crate::index::TrackIndex;

mod render;

/// 旧 4B 单元口径的单层单元数上限（约 128 MiB）。实际单层内存上限按单元
/// 大小折算：洋葱皮 16B 单元取 1/4，瀑布流 8B 单元取 1/2。
pub(crate) const MAX_COVERAGE_CELLS: usize = 1 << 25;
/// 基础 bin（tick）。
const BASE_BIN_TICKS: u32 = 8;
/// 层数：基础 bin × `2^0..=2^10`。
const LEVELS: usize = 11;
/// 空轨道槽（仅测试构造回退值使用）。
const EMPTY_TRACK: u16 = u16::MAX;

/// 打包的 PFA 优先级键：`((start_tick << 16) | track) + 1`，0 表示空。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct PriorityKey(u64);

impl PriorityKey {
    const EMPTY: Self = Self(0);

    #[inline]
    fn new(track: u16, start_tick: u32) -> Self {
        Self(((u64::from(start_tick) << 16) | u64::from(track)) + 1)
    }

    #[inline]
    fn is_empty(self) -> bool {
        self.0 == 0
    }

    #[inline]
    fn track(self) -> Option<u16> {
        (self.0 != 0).then(|| ((self.0 - 1) & 0xFFFF) as u16)
    }
}

/// 打包的单元：按 PFA 优先级降序保存前两条不同轨道候选。
///
/// 每条候选为 48 位 `(start_tick, track)` 优先级键；16B 单元保证「当前轨/
/// 静音轨排除后回退下一条可见轨」与 PFA 排序同时成立。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CoverageCell {
    best: PriorityKey,
    second: PriorityKey,
}

impl CoverageCell {
    pub(crate) const EMPTY: Self = Self {
        best: PriorityKey::EMPTY,
        second: PriorityKey::EMPTY,
    };

    #[cfg(test)]
    #[inline]
    pub(crate) fn first(self) -> u16 {
        self.best.track().unwrap_or(EMPTY_TRACK)
    }

    #[cfg(test)]
    #[inline]
    pub(crate) fn second(self) -> u16 {
        self.second.track().unwrap_or(EMPTY_TRACK)
    }

    #[inline]
    pub(crate) fn is_empty(self) -> bool {
        self.best.is_empty()
    }

    /// 按 PFA 优先级列出候选轨道（best → second，已排除空槽）。
    #[inline]
    pub(crate) fn candidates(self) -> [Option<u16>; 2] {
        [self.best.track(), self.second.track()]
    }

    /// 加入一条轨道候选；同轨只保留优先级更高者，按优先级维护前两条不同轨。
    #[inline]
    pub(crate) fn add_note(&mut self, track: u16, start_tick: u32) {
        if track == EMPTY_TRACK {
            return;
        }
        let key = PriorityKey::new(track, start_tick);
        if key.is_empty() {
            return;
        }
        if self.best.track() == Some(track) {
            if key.0 > self.best.0 {
                self.best = key;
            }
            return;
        }
        if self.second.track() == Some(track) {
            if key.0 > self.second.0 {
                self.second = key;
            }
            if self.second.0 > self.best.0 {
                std::mem::swap(&mut self.best, &mut self.second);
            }
            return;
        }
        if key.0 > self.best.0 {
            self.second = self.best;
            self.best = key;
        } else if key.0 > self.second.0 {
            self.second = key;
        }
    }

    /// 合并两个单元：按轨道去重后取优先级最高的两条（与单线程写入顺序无关）。
    #[inline]
    pub(crate) fn merge(self, other: Self) -> Self {
        let mut merged = Self::EMPTY;
        for cell in [self, other] {
            for key in [cell.best, cell.second] {
                if let Some(track) = key.track() {
                    let start_tick = ((key.0 - 1) >> 16) as u32;
                    merged.add_note(track, start_tick);
                }
            }
        }
        merged
    }
}

/// 单层覆盖单元。
#[derive(Debug)]
pub(crate) struct CoverageLevelT<C> {
    /// 本层每个 bin 覆盖的 tick 数。
    pub(crate) bin_ticks: u32,
    /// bin 数。
    pub(crate) bins: usize,
    /// 行优先 `bin × key_count` 的单元。
    pub(crate) cells: Vec<C>,
}

/// 单层单元类型（按单元引用数泛化：洋葱皮保留 PFA 最高优先级的两条候选轨，
/// 瀑布流保留 PFA 最高优先级音符）。
pub(crate) trait CoverageCellOps: Copy + Send {
    /// 空格子值。
    const EMPTY: Self;
    /// 本类型单层单元数上限（决定覆盖层最大内存占用）。
    const MAX_CELLS: usize = MAX_COVERAGE_CELLS;
    /// 把一条音符写入单元（`track` 为全局轨下标，`start_tick` 为音符起点）。
    fn add_note(&mut self, track: u16, start_tick: u32);
    /// 2:1 合并两个子 bin 的单元。
    fn merge_cell(self, other: Self) -> Self;
}

impl CoverageCellOps for CoverageCell {
    const EMPTY: Self = CoverageCell::EMPTY;
    const MAX_CELLS: usize = MAX_COVERAGE_CELLS / 4;

    #[inline]
    fn add_note(&mut self, track: u16, start_tick: u32) {
        CoverageCell::add_note(self, track, start_tick);
    }

    #[inline]
    fn merge_cell(self, other: Self) -> Self {
        self.merge(other)
    }
}

impl<C: CoverageCellOps> CoverageLevelT<C> {
    #[inline]
    pub(crate) fn get(&self, bin: usize, key: usize, keys: usize) -> C {
        self.cells
            .get(bin.saturating_mul(keys).saturating_add(key))
            .copied()
            .unwrap_or(C::EMPTY)
    }
}

/// 洋葱皮彩色覆盖层（单元保留 PFA 最高优先级的两条不同轨道候选）。
pub(crate) type CoverageLevel = CoverageLevelT<CoverageCell>;

/// 单个屏幕像素允许的最大覆盖单元尺寸（`bin_ticks × zoom_x ≤ 2px`）。
pub(crate) const MAX_COVERAGE_CELL_PX: f32 = 2.0;

/// 覆盖层选层：最粗、且 `bin_ticks × zoom_x ≤ 2px` 的层；不存在返回 `None`。
///
/// 洋葱皮与瀑布流共用同一份口径，避免两处阈值漂移。
pub(crate) fn coverage_level_for_zoom<C: CoverageCellOps>(
    levels: &[CoverageLevelT<C>],
    zoom_x: f32,
) -> Option<usize> {
    if !zoom_x.is_finite() || zoom_x <= 0.0 || levels.is_empty() {
        return None;
    }
    let mut level = 0usize;
    for (next, item) in levels.iter().enumerate().skip(1) {
        if item.bin_ticks as f32 * zoom_x <= MAX_COVERAGE_CELL_PX {
            level = next;
        } else {
            break;
        }
    }
    let selected = levels.get(level)?;
    (selected.bin_ticks as f32 * zoom_x <= MAX_COVERAGE_CELL_PX).then_some(level)
}

/// 构建彩色覆盖金字塔（洋葱皮：单元保留 PFA 最高优先级的两条不同轨，按 tick 区间并行）。
pub(crate) fn build_coverage(
    document: &MidiDocument,
    index: &TrackIndex,
    total_ticks: u32,
    key_count: u16,
    workers: usize,
) -> Vec<CoverageLevel> {
    build_coverage_levels::<CoverageCell>(document, index, total_ticks, key_count, workers)
}

/// 泛型覆盖金字塔构建：规划/并行扫描/2:1 合并只有这一份实现。
pub(crate) fn build_coverage_levels<C: CoverageCellOps>(
    document: &MidiDocument,
    index: &TrackIndex,
    total_ticks: u32,
    key_count: u16,
    workers: usize,
) -> Vec<CoverageLevelT<C>> {
    crate::profiling::tracy_span!("cpu_onion.density.build_coverage");
    let keys = key_count.max(1) as usize;
    let mut bin_ticks = BASE_BIN_TICKS;
    while (u64::from(total_ticks) / u64::from(bin_ticks))
        .saturating_add(2)
        .saturating_mul(keys as u64)
        > C::MAX_CELLS as u64
    {
        bin_ticks = bin_ticks.saturating_mul(2);
        if bin_ticks == u32::MAX {
            break;
        }
    }
    let bins = ((u64::from(total_ticks) / u64::from(bin_ticks)) as usize).saturating_add(2);
    crate::profiling::tracy_plot!("cpu_onion.density.coverage_bins", bins);
    crate::profiling::tracy_plot!("cpu_onion.density.coverage_bin_ticks", bin_ticks);
    crate::profiling::tracy_plot!("cpu_onion.density.coverage_keys", keys);
    let mut cells = vec![C::EMPTY; bins.saturating_mul(keys)];

    crate::profiling::tracy_zone!("cpu_onion.density.coverage_scan", {
        scan_coverage_parallel(document, index, &mut cells, bin_ticks, bins, keys, workers);
    });

    build_levels_from_base(
        CoverageLevelT {
            bin_ticks,
            bins,
            cells,
        },
        keys,
    )
}

/// 按 bin 区间把覆盖层扫描分给多个线程（各写互不重叠的 `cells` 切片）。
///
/// 正确性：每个区间内部仍按「轨下标升序 → 轨内 start_tick 升序」写入，
/// `CoverageCell::add_note` 按 `(start_tick, 轨下标)` 取最高优先级并保留前两条
/// 不同轨道，因此与单线程逐 bin 扫描结果逐位一致；区间之间写不同 bin，无数据竞争。
fn scan_coverage_parallel<C: CoverageCellOps>(
    document: &MidiDocument,
    index: &TrackIndex,
    cells: &mut [C],
    bin_ticks: u32,
    bins: usize,
    keys: usize,
    workers: usize,
) {
    let workers = workers.max(1).min(bins.max(1));
    if workers <= 1 || bins <= 1 {
        scan_bins(document, index, cells, 0, bins, bin_ticks, keys);
        return;
    }
    // 黑乐谱各 tick 区间的音符密度差异极大：固定 workers 等分时最慢分片
    // 可达均值 2.5×（实测 12 分片 461ms 均值 / 1167ms 最大）。大文档切成
    // workers×4 个小区间，让操作系统调度自然负载均衡（仍是安全切片、无锁）。
    let chunks = if bins >= 1024 {
        workers.saturating_mul(4).min(bins)
    } else {
        workers.min(bins)
    };
    let bins_per_chunk = bins.div_ceil(chunks).max(1);
    std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(chunks);
        let mut rest = cells;
        let mut first_bin = 0usize;
        while first_bin < bins && !rest.is_empty() {
            let end_bin = (first_bin + bins_per_chunk).min(bins);
            let count = (end_bin - first_bin).saturating_mul(keys).min(rest.len());
            let (chunk, tail) = rest.split_at_mut(count);
            rest = tail;
            let start_bin = first_bin;
            handles.push(scope.spawn(move || {
                crate::profiling::tracy_span!("cpu_onion.density.coverage_scan_worker");
                scan_bins(document, index, chunk, start_bin, end_bin, bin_ticks, keys);
            }));
            first_bin = end_bin;
        }
        for handle in handles {
            let _ = handle.join();
        }
    });
}

/// 扫描一个 bin 区间 `[start_bin, end_bin)` 内的音符，写入 `chunk`（局部起点 start_bin）。
///
/// 短音符用 `window_range(tick_lo, tick_hi, lookback)` 前扩窗口，保证从区间左侧
/// 跨入的长于 lookback 但 ≤ [`LOOKBACK_TICKS`] 的音符被计入；更长的音符来自
/// `index.long_notes(track)`（按 start_tick 升序，越过右界即 break）。
fn scan_bins<C: CoverageCellOps>(
    document: &MidiDocument,
    index: &TrackIndex,
    chunk: &mut [C],
    start_bin: usize,
    end_bin: usize,
    bin_ticks: u32,
    keys: usize,
) {
    if start_bin >= end_bin {
        return;
    }
    let tick_lo_u64 = u64::from(bin_ticks) * start_bin as u64;
    if tick_lo_u64 > u64::from(u32::MAX) {
        return;
    }
    let tick_lo = tick_lo_u64 as u32;
    let tick_hi_u64 = u64::from(bin_ticks) * end_bin as u64;
    let hi_u32 = u32::try_from(tick_hi_u64).ok();
    for track in 0..document.notes.len() {
        let Ok(track_id) = u16::try_from(track) else {
            continue;
        };
        let notes = document.track_notes(track);
        let (lo, hi) = match hi_u32 {
            Some(tick_hi) => notes.window_range(tick_lo, tick_hi, index.lookback(track)),
            // 右界超出 u32（文档接近 u32::MAX tick）：直接取到末尾，由
            // `add_note_cells_range` 按 bin 区间裁剪。
            None => (notes.partition_point(tick_lo), notes.len()),
        };
        for (_, note) in notes.iter_window(lo, hi) {
            add_note_cells_range(chunk, track_id, note, bin_ticks, keys, start_bin, end_bin);
        }
        for note in index.long_notes(track) {
            if u64::from(note.start_tick) >= tick_hi_u64 {
                break;
            }
            if note.end_tick <= tick_lo {
                continue;
            }
            add_note_cells_range(chunk, track_id, note, bin_ticks, keys, start_bin, end_bin);
        }
    }
}

/// 把一条音符写入 `[start_bin, end_bin)` 内的覆盖单元（局部切片 `chunk`）。
fn add_note_cells_range<C: CoverageCellOps>(
    chunk: &mut [C],
    track: u16,
    note: &NoteEvent,
    bin_ticks: u32,
    keys: usize,
    start_bin: usize,
    end_bin: usize,
) {
    if note.end_tick <= note.start_tick {
        return;
    }
    let key = note.key as usize;
    if key >= keys {
        return;
    }
    let first = (note.start_tick / bin_ticks) as usize;
    let last = (note.end_tick.saturating_sub(1) / bin_ticks) as usize;
    let first = first.max(start_bin);
    let last = last.min(end_bin.saturating_sub(1));
    if first > last {
        return;
    }
    for bin in first..=last {
        let index = (bin - start_bin).saturating_mul(keys).saturating_add(key);
        if let Some(cell) = chunk.get_mut(index) {
            cell.add_note(track, note.start_tick);
        }
    }
}

/// 从基础层重建 2:1 金字塔（构建与脏区局部重建共用）。
fn build_levels_from_base<C: CoverageCellOps>(
    base: CoverageLevelT<C>,
    keys: usize,
) -> Vec<CoverageLevelT<C>> {
    crate::profiling::tracy_span!("cpu_onion.density.coverage_levels");
    let mut levels = Vec::with_capacity(LEVELS);
    levels.push(base);
    while levels.len() < LEVELS {
        let Some(previous) = levels.last() else {
            break;
        };
        if previous.bins <= 1 {
            break;
        }
        let next_bins = previous.bins.div_ceil(2);
        let mut next_cells = vec![C::EMPTY; next_bins.saturating_mul(keys)];
        for bin in 0..next_bins {
            for key in 0..keys {
                let cell = previous.get(bin * 2, key, keys).merge_cell(previous.get(
                    bin * 2 + 1,
                    key,
                    keys,
                ));
                if let Some(slot) = next_cells.get_mut(bin.saturating_mul(keys).saturating_add(key))
                {
                    *slot = cell;
                }
            }
        }
        levels.push(CoverageLevelT {
            bin_ticks: previous.bin_ticks.saturating_mul(2),
            bins: next_bins,
            cells: next_cells,
        });
    }
    levels
}

/// 只重建脏 tick 区间覆盖的单元：清空这些 bin，再按轨道序扫描该区间的
/// 音符（含从左侧跨入的普通音符与 `long_notes`）。
///
/// 返回 `false` 表示没有可用的脏区信息，调用方应退回整建。
pub(crate) fn rebuild_dirty_coverage(
    pyramid: &mut DensityPyramid,
    document: &MidiDocument,
    index: &TrackIndex,
) -> bool {
    crate::profiling::tracy_span!("cpu_onion.density.rebuild_coverage");
    let Some((lo, hi)) = pyramid.coverage_dirty else {
        return false;
    };
    let keys = pyramid.key_count as usize;
    if pyramid.coverage.is_empty() {
        return false;
    }
    let bin_ticks = pyramid.coverage[0].bin_ticks.max(1);
    let bins = pyramid.coverage[0].bins.max(1);
    let first_bin = ((lo / bin_ticks) as usize).min(bins.saturating_sub(1));
    let last_bin = ((hi.saturating_sub(1) / bin_ticks) as usize).min(bins.saturating_sub(1));

    // 只清空基础层脏 bin，然后扫描这些 tick 的候选音符。
    {
        crate::profiling::tracy_span!("cpu_onion.density.rebuild_coverage_scan");
        let base = &mut pyramid.coverage[0];
        for bin in first_bin..=last_bin {
            let start = bin.saturating_mul(keys);
            let end = start.saturating_add(keys).min(base.cells.len());
            if let Some(cells) = base.cells.get_mut(start..end) {
                cells.fill(CoverageCell::EMPTY);
            }
        }
        for track in 0..document.notes.len() {
            let Ok(track_id) = u16::try_from(track) else {
                continue;
            };
            let notes = document.track_notes(track);
            let (window_lo, window_hi) =
                notes.window_range(lo, hi.saturating_add(1), index.lookback(track));
            for (_, note) in notes.iter_window(window_lo, window_hi) {
                add_note_cells(base, track_id, note, bin_ticks, keys, first_bin, last_bin);
            }
            for note in index.long_notes(track) {
                if note.start_tick > hi {
                    break;
                }
                if note.end_tick <= lo {
                    continue;
                }
                add_note_cells(base, track_id, note, bin_ticks, keys, first_bin, last_bin);
            }
        }
    }

    // 只重算受脏 bin 影响的上一层 cell，再逐层向上；不再重建整张基础层。
    crate::profiling::tracy_zone!("cpu_onion.density.rebuild_coverage_merge", {
        for level in 1..pyramid.coverage.len() {
            let first = first_bin >> level;
            let last = last_bin >> level;
            let (before, after) = pyramid.coverage.split_at_mut(level);
            let previous = &before[level - 1];
            let current = &mut after[0];
            let last = last.min(current.bins.saturating_sub(1));
            for bin in first.min(last)..=last {
                for key in 0..keys {
                    let cell = previous.get(bin * 2, key, keys).merge(previous.get(
                        bin * 2 + 1,
                        key,
                        keys,
                    ));
                    if let Some(slot) = current
                        .cells
                        .get_mut(bin.saturating_mul(keys).saturating_add(key))
                    {
                        *slot = cell;
                    }
                }
            }
        }
    });

    pyramid.coverage_valid = true;
    pyramid.coverage_dirty = None;
    true
}

fn add_note_cells(
    base: &mut CoverageLevel,
    track: u16,
    note: &NoteEvent,
    bin_ticks: u32,
    keys: usize,
    first_bin: usize,
    last_bin: usize,
) {
    if note.end_tick <= note.start_tick {
        return;
    }
    let key = note.key as usize;
    if key >= keys {
        return;
    }
    let first = ((note.start_tick / bin_ticks) as usize).max(first_bin);
    let last = ((note.end_tick.saturating_sub(1) / bin_ticks) as usize).min(last_bin);
    if first > last {
        return;
    }
    for bin in first..=last {
        let index = bin.saturating_mul(keys).saturating_add(key);
        if let Some(cell) = base.cells.get_mut(index) {
            cell.add_note(track, note.start_tick);
        }
    }
}
