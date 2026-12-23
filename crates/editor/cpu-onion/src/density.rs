//! 高缩放简化层：彩色覆盖光栅（主路径）+ 密度热力图（兜底）。
//!
//! # 彩色覆盖光栅
//!
//! [`coverage`] 把音符矩形压成 `key × tick` 单元，单元内按 PFA 优先级
//! `(start_tick, 轨下标)` 保留最高优先级的两条不同轨道候选；渲染时按屏幕像素
//! 采样，**保留真实轨道色和音符宽度**。只在 `bin_ticks × zoom_x ≤ 2px` 时启用；
//! 更高缩放仍走 Exact。它不依赖 30 小节阈值——<30 小节但已密集到扫不动的区间，
//! 也用同一张覆盖图代替逐音符扫描。
//!
//! # 密度热力图
//!
//! 同屏可见小节数 **≥ 30** 时，若覆盖层因基础 bin 过粗不可用，退回蓝色密度
//! 热力图（[`render`]）。30 小节仍是热力图的唯一判定，不使用短音符宽度/数量
//! 等间接阈值。
//!
//! # 共同约定
//!
//! - 透明叠加层：只有非空格子写不透明色，网格/键盘/标尺仍由 UI 绘制；
//! - 物理像素输出：相机 `zoom/scroll` 已含 DPI；
//! - [`overview_note_estimate`] 只做诊断，不参与档位判定。
//!
//! # 内存
//!
//! 热力计数层 `bins × keys × u16`；覆盖层基础 bin = 8 tick，洋葱皮单元 `16B`
//! （两条 PFA 候选轨），单层最多 8M 单元，逐层 2:1 合并。

use lumino_midi_model::MidiDocument;

use crate::{camera::CanvasCamera, index::TrackIndex};

mod build;
pub(crate) mod coverage;
mod grow;
mod heat;
mod rebuild;
mod render;

use build::{base_plan, count_base};
use coverage::{CoverageLevel, build_coverage};

pub use heat::heat_argb;

/// 基础 bin 的 tick 数下限（与原示例一致）。
const BASE_BIN_TICKS: u32 = 64;
/// 层数：基础桶宽 × `2^0..=2^6`。
const LEVELS: usize = 7;
/// 基础层 bin 数上限：控制内存（`bins × keys × 2B`）。
const MAX_BASE_BINS: usize = 32_768;
/// 同屏可见小节数达到该值时，**热力图兜底**允许启用。
///
/// 彩色覆盖光栅是主路径；只有覆盖层不可用（例如 PPQ 极低导致基础 bin 已
/// 超过 2px）时才看这个阈值。未达 30 小节不得显示蓝色热力图。
pub const OVERVIEW_MIN_MEASURES: u32 = 30;

/// 总览渲染的可复用临时缓冲（避免每帧分配 245k u32 的 key_rows）。
#[derive(Debug, Default)]
pub struct OverviewScratch {
    pub(crate) bin_for_x: Vec<usize>,
    pub(crate) key_rows: Vec<u32>,
}

/// 一层密度数据。
#[derive(Debug)]
pub(crate) struct DensityLevel {
    /// 本层每个 bin 覆盖的 tick 数。
    pub(crate) bin_ticks: u32,
    /// bin 数（≥ 1）。
    pub(crate) bins: usize,
    /// 行优先 `bin × key_count` 的 onset 计数。
    pub(crate) cells: Vec<u16>,
}

/// 密度金字塔（派生聚合数据，不复制音符）。
pub struct DensityPyramid {
    /// 层 0 最细，逐层 2:1 合并。
    levels: Vec<DensityLevel>,
    /// 每层最大计数（颜色归一化用）。
    max_counts: Vec<u16>,
    /// 统计的 key 数（与相机 `key_count` 一致）。
    key_count: u16,
    /// 有效总 tick（文档值或实际最大 end_tick，取大）。
    total_ticks: u32,
    /// 彩色覆盖光栅的 key × tick 单元（按 2:1 分层，保留前两条轨道）。
    coverage: Vec<CoverageLevel>,
    /// 覆盖单元是否仍与文档一致；编辑后置 false，局部重建后恢复。
    coverage_valid: bool,
    /// 待局部重建的 tick 区间 `[lo, hi)`；`None` = 没有脏区。
    coverage_dirty: Option<(u32, u32)>,
}

impl std::fmt::Debug for DensityPyramid {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("DensityPyramid")
            .field("levels", &self.levels.len())
            .field("key_count", &self.key_count)
            .field("total_ticks", &self.total_ticks)
            .finish()
    }
}

/// 构建密度计数金字塔（基础层计数 + 逐层 2:1 合并 + 每层最大计数）。
///
/// 洋葱皮与瀑布流共用同一份规划/统计实现（`BASE_BIN_TICKS`、`LEVELS`、超界时
/// 按实际最大 tick 重新规划），保证两边 LOD 阈值与数据形状一致。
/// 返回 `(levels, max_counts, effective_ticks)`。
pub(crate) fn build_heat_levels(
    document: &MidiDocument,
    total_ticks: u32,
    keys: usize,
    workers: usize,
) -> (Vec<DensityLevel>, Vec<u16>, u32) {
    let mut total_ticks = total_ticks;
    let (mut bin_ticks, mut bins) = base_plan(total_ticks);
    let (mut base, max_start, mut max_end) = count_base(document, bin_ticks, bins, keys, workers);

    let capacity = u64::from(bin_ticks) * bins as u64;
    if u64::from(max_start) >= capacity || u64::from(max_end) > capacity {
        total_ticks = total_ticks.max(max_start).max(max_end);
        let (next_ticks, next_bins) = base_plan(total_ticks);
        if next_bins > bins || next_ticks != bin_ticks {
            bin_ticks = next_ticks;
            bins = next_bins;
            let (rebuilt, _, rebuilt_end) = count_base(document, bin_ticks, bins, keys, workers);
            base = rebuilt;
            max_end = max_end.max(rebuilt_end);
        }
    }

    let mut levels = Vec::with_capacity(LEVELS);
    levels.push(DensityLevel {
        bin_ticks,
        bins,
        cells: base,
    });
    for _ in 1..LEVELS {
        let Some(previous) = levels.last() else {
            break;
        };
        let next_bins = previous.bins.div_ceil(2).max(1);
        let next_ticks = previous.bin_ticks.saturating_mul(2);
        let mut cells = vec![0u16; next_bins.saturating_mul(keys)];
        for bin in 0..next_bins {
            for key in 0..keys {
                let first = previous
                    .cells
                    .get((bin * 2) * keys + key)
                    .copied()
                    .unwrap_or(0);
                let second = previous
                    .cells
                    .get((bin * 2 + 1) * keys + key)
                    .copied()
                    .unwrap_or(0);
                if let Some(slot) = cells.get_mut(bin * keys + key) {
                    *slot = first.saturating_add(second);
                }
            }
        }
        levels.push(DensityLevel {
            bin_ticks: next_ticks,
            bins: next_bins,
            cells,
        });
    }

    let max_counts = levels
        .iter()
        .map(|level| level.cells.iter().copied().max().unwrap_or(0).max(1))
        .collect();
    let effective_ticks = total_ticks.max(max_end);
    (levels, max_counts, effective_ticks)
}

/// 热力图层选层：保证 `bin_ticks × zoom_x ≥ 1px` 的最细层。
pub(crate) fn heat_level_for_zoom(levels: &[DensityLevel], zoom_x: f32) -> usize {
    if levels.is_empty() {
        return 0;
    }
    if !zoom_x.is_finite() || zoom_x <= 0.0 {
        return levels.len() - 1;
    }
    let mut level = 0usize;
    while level + 1 < levels.len() && (levels[level].bin_ticks as f32 * zoom_x) < 1.0 {
        level += 1;
    }
    level
}

impl DensityPyramid {
    /// 构建密度计数 + 彩色覆盖金字塔（只读遍历，不复制音符）。
    ///
    /// 便捷入口：内部先建一次 `TrackIndex` 再调用 [`Self::build_with_index`]；
    /// 生产路径已有索引时请直接调用后者，避免重复扫描全曲音符。
    /// `key_count` 必须与相机一致；越界 key 不参与统计。基础桶宽按
    /// `document.total_ticks` 自适应；若实际音符超出容量（例如新建工程
    /// `total_ticks == 0` 后插入音符），按实际最大 tick 重新规划计数层。
    #[must_use]
    pub fn build(document: &MidiDocument, workers: usize, key_count: u16) -> Self {
        let index = TrackIndex::build(document);
        Self::build_with_index(document, &index, workers, key_count)
    }

    /// 同 [`Self::build`]，复用调用方已有的派生索引。
    ///
    /// 覆盖层按 tick 区间并行扫描（每个线程写自己的 bin 区间，单元按 PFA
    /// 优先级合并，与单线程逐字一致），区间前扩 lookback 与长音符候选
    /// 都依赖索引，因此生产路径（已有 `Arc<TrackIndex>`）不再重复扫描。
    #[must_use]
    pub fn build_with_index(
        document: &MidiDocument,
        index: &TrackIndex,
        workers: usize,
        key_count: u16,
    ) -> Self {
        crate::profiling::tracy_span!("cpu_onion.density.build");
        let key_count = key_count.max(1);
        let keys = key_count as usize;
        let (levels, max_counts, effective_ticks) =
            build_heat_levels(document, document.total_ticks, keys, workers);
        let coverage = build_coverage(document, index, effective_ticks, key_count, workers);
        let pyramid = Self {
            levels,
            max_counts,
            key_count,
            total_ticks: effective_ticks,
            coverage,
            coverage_valid: true,
            coverage_dirty: None,
        };
        crate::profiling::tracy_plot!("cpu_onion.density.total_ticks", effective_ticks);
        crate::profiling::tracy_plot!("cpu_onion.density.key_count", key_count);
        crate::profiling::tracy_plot!("cpu_onion.density.memory_bytes", pyramid.memory_bytes());
        pyramid
    }

    /// 某层 bin 覆盖的 tick 数。
    #[inline]
    #[must_use]
    pub fn bin_ticks(&self, level: usize) -> u32 {
        self.levels
            .get(level)
            .map_or(BASE_BIN_TICKS, |level| level.bin_ticks)
    }

    /// 某层最大计数（≥ 1）。
    #[inline]
    #[must_use]
    pub fn max_count(&self, level: usize) -> u16 {
        self.max_counts.get(level).copied().unwrap_or(1).max(1)
    }

    /// 统计的 key 数。
    #[inline]
    #[must_use]
    pub fn key_count(&self) -> u16 {
        self.key_count
    }

    /// 彩色覆盖位图是否仍与文档一致（编辑后失效，需整建）。
    #[inline]
    #[must_use]
    pub fn coverage_valid(&self) -> bool {
        self.coverage_valid
    }

    /// 计数层 + 覆盖层占用的字节数（诊断/内存预算用）。
    #[must_use]
    pub fn memory_bytes(&self) -> usize {
        let counts: usize = self
            .levels
            .iter()
            .map(|level| level.cells.len() * std::mem::size_of::<u16>())
            .sum();
        let coverage: usize = self
            .coverage
            .iter()
            .map(|level| level.cells.len() * std::mem::size_of::<u32>())
            .sum();
        counts.saturating_add(coverage)
    }

    /// 有效总 tick。
    #[inline]
    #[must_use]
    pub fn total_ticks(&self) -> u32 {
        self.total_ticks
    }

    /// 全曲缩放的层选择：保证 bin 覆盖至少约 1 个屏幕像素。
    #[must_use]
    pub fn level_for_zoom(&self, zoom_x: f32) -> usize {
        heat_level_for_zoom(&self.levels, zoom_x)
    }

    /// 编辑后增量更新：`delta = +1` 插入，`-1` 删除。
    ///
    /// 返回 `false` 表示扩容会超过覆盖层安全内存上限，调用方必须整建
    /// （整建会选更粗的 bin）——绝不把音符塞进错误的桶。
    ///
    /// 覆盖层只记录脏 tick 区间，不在这里扫文档；缓存持有者下一次 ensure 时
    /// 调用 [`Self::rebuild_dirty_coverage`] 做局部重建。
    pub fn apply_note(&mut self, start_tick: u32, key: u16, delta: i32) -> bool {
        self.apply_note_range(start_tick, start_tick.saturating_add(1), key, delta)
    }

    /// 带 end_tick 的增量更新；覆盖脏区按 `[start_tick, end_tick)` 标记。
    pub fn apply_note_range(
        &mut self,
        start_tick: u32,
        end_tick: u32,
        key: u16,
        delta: i32,
    ) -> bool {
        crate::profiling::tracy_span!("cpu_onion.density.apply_note_range");
        if delta == 0 || u32::from(key) >= u32::from(self.key_count) {
            return true;
        }
        let end_tick = end_tick.max(start_tick.saturating_add(1));
        if !grow::ensure_layout(self, start_tick, end_tick) {
            // 增长超过安全内存上限：交回整建（整建会选更粗的 bin）。
            return false;
        }
        self.mark_coverage_dirty(start_tick, end_tick);
        let key = key as usize;
        let keys = self.key_count as usize;
        let magnitude = delta.unsigned_abs().min(u32::from(u16::MAX)) as u16;
        for (index, level) in self.levels.iter_mut().enumerate() {
            let bin = (start_tick / level.bin_ticks.max(1)) as usize;
            let offset = bin.saturating_mul(keys).saturating_add(key);
            let Some(slot) = level.cells.get_mut(offset) else {
                continue;
            };
            if delta > 0 {
                *slot = slot.saturating_add(magnitude);
                if let Some(max) = self.max_counts.get_mut(index) {
                    *max = (*max).max(*slot);
                }
            } else {
                *slot = slot.saturating_sub(magnitude);
            }
        }
        if delta > 0 {
            // 只影响「渲染右界」：长度变化不 rebin，避免一次改尾音就丢增量缓存。
            self.total_ticks = self.total_ticks.max(end_tick);
        }
        true
    }

    /// 只重建编辑脏区覆盖的单元；没有脏区时返回 `false`（调用方应整建）。
    ///
    /// 成本 = 该 tick 区间内的候选音符 + 基础层 2:1 合并，不再扫全文档。
    pub fn rebuild_dirty_coverage(&mut self, document: &MidiDocument, index: &TrackIndex) -> bool {
        crate::profiling::tracy_span!("cpu_onion.density.rebuild_dirty_coverage");
        coverage::rebuild_dirty_coverage(self, document, index)
    }

    /// 按脏 tick 区间重建计数层与覆盖层（历史回放/大变更）。
    pub fn rebuild_dirty_ranges(
        &mut self,
        document: &MidiDocument,
        index: &TrackIndex,
        ranges: &[(u32, u32)],
    ) -> bool {
        crate::profiling::tracy_span!("cpu_onion.density.rebuild_dirty_ranges");
        rebuild::rebuild_dirty_ranges(self, document, index, ranges)
    }

    /// 256-key 切换：只扩 key 列并扫描含高 key 的轨，不重建金字塔。
    pub fn grow_keys(
        &mut self,
        document: &MidiDocument,
        index: &TrackIndex,
        new_key_count: u16,
    ) -> bool {
        crate::profiling::tracy_span!("cpu_onion.density.grow_keys");
        grow::grow_keys(self, document, index, new_key_count)
    }

    fn mark_coverage_dirty(&mut self, start_tick: u32, end_tick: u32) {
        if self.coverage.is_empty() || end_tick <= start_tick {
            return;
        }
        self.coverage_valid = false;
        self.coverage_dirty = Some(match self.coverage_dirty {
            Some((lo, hi)) => (lo.min(start_tick), hi.max(end_tick)),
            None => (start_tick, end_tick),
        });
    }
}

/// 估算可见音符数（按可见 key 比例缩放小节聚合计数）。
///
/// **仅用于诊断/基准**，不参与总览档位判定。
#[must_use]
pub fn overview_note_estimate(index: &TrackIndex, camera: &CanvasCamera) -> u64 {
    crate::profiling::tracy_span!("cpu_onion.overview_note_estimate");
    let (tick_start, tick_end) = camera.visible_tick_range();
    let estimate = index.estimate_visible(tick_start, tick_end);
    let (key_low, key_high) = camera.visible_key_range();
    let visible_keys = u64::from(key_high.saturating_sub(key_low).saturating_add(1));
    let total_keys = u64::from(camera.key_count.max(1));
    estimate.saturating_mul(visible_keys) / total_keys
}

/// 屏幕横向覆盖的可见小节数：给定 tick 区间，**不做文档裁剪**（裁剪由视图层负责）。
///
/// 用 tick 区间与小节边界相交的整数小节数：`[start, end)` 覆盖
/// `start / measure_ticks ..= (end - 1) / measure_ticks`。
///
/// 生产用 [`CanvasCamera`]，示例用自带 `total_ticks` 的相机；两边共用这份
/// 除法口径，避免 LOD 阈值各写一份后悄悄漂移。
#[must_use]
pub fn visible_measure_count_for_range(index: &TrackIndex, (start, end): (u32, u32)) -> u32 {
    let measure_ticks = index.measure_ticks.max(1);
    if end <= start {
        return 0;
    }
    let first = start / measure_ticks;
    let last = end.saturating_sub(1) / measure_ticks;
    last.saturating_sub(first).saturating_add(1)
}

/// 屏幕横向覆盖的可见小节数（画布相机，区间不含键盘栏）。
#[must_use]
pub fn visible_measure_count(index: &TrackIndex, camera: &CanvasCamera) -> u32 {
    visible_measure_count_for_range(index, camera.visible_tick_range())
}

/// 是否应切到总览密度 LOD：**同屏可见小节数 ≥ 30**。
///
/// `zoom_x` / `zoom_y` 只用于拒绝非法缩放（0 / 负 / NaN / Inf 会让可见小节数
/// 的除法溢出成巨大值）；滚动与裁剪已在 `range` 里完成。
#[must_use]
pub fn uses_overview_for_range(
    index: &TrackIndex,
    zoom_x: f32,
    zoom_y: f32,
    range: (u32, u32),
) -> bool {
    if index.total_notes == 0 {
        return false;
    }
    if !zoom_x.is_finite() || !zoom_y.is_finite() || zoom_x <= 0.0 || zoom_y <= 0.0 {
        return false;
    }
    visible_measure_count_for_range(index, range) >= OVERVIEW_MIN_MEASURES
}

/// 是否应切到总览密度 LOD：**同屏可见小节数 ≥ 30**。
#[must_use]
pub fn uses_overview(index: &TrackIndex, camera: &CanvasCamera) -> bool {
    uses_overview_for_range(
        index,
        camera.zoom_x,
        camera.zoom_y,
        camera.visible_tick_range(),
    )
}

#[cfg(test)]
mod tests;
