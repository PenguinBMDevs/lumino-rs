//! 瀑布流 CPU 渲染的 LOD 数据与档位选择（与钢琴卷帘同版本）。
//!
//! 档位规则与 `lumino_cpu_onion::DensityPyramid` / `CpuOnionState` 完全一致：
//! 1. **彩色覆盖光栅**优先：存在可用层且 `bin_ticks × zoom_x ≤ 2px`；
//! 2. 覆盖不可用且**同屏可见小节数 ≥ 30**（`OVERVIEW_MIN_MEASURES`）→ 蓝色密度热力图；
//! 3. 其余 → Exact 逐音符光栅。
//!
//! 数据规划（覆盖层基础 bin / 层数 / 上限、热力计数基础 bin / 层数）直接复用
//! `density` 模块的共享实现；区别只在覆盖单元记录**最后绘制的轨道**（最大轨下标，
//! 与瀑布流「按轨升序依次覆盖」的画面一致），而不是洋葱皮的前两条最小轨。

use super::geometry::MAX_NOTE_KEYS;
use lumino_midi_model::MidiDocument;

use crate::{
    TrackIndex,
    density::coverage::{
        CoverageCellOps, CoverageLevelT, build_coverage_levels, coverage_level_for_zoom,
    },
    density::{
        DensityLevel, OVERVIEW_MIN_MEASURES, build_heat_levels, heat_argb, heat_level_for_zoom,
        visible_measure_count_for_range,
    },
};

/// 覆盖单元空格子哨兵（实际轨道数远小于 65535）。
const EMPTY_TRACK: u16 = u16::MAX;

/// 瀑布流覆盖单元：记录该 key × tick 单元中**最后绘制**（轨下标最大）的轨道。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TopTrackCell(u16);

impl CoverageCellOps for TopTrackCell {
    const EMPTY: Self = Self(EMPTY_TRACK);

    #[inline]
    fn add_track(&mut self, track: u16) {
        if track == EMPTY_TRACK {
            return;
        }
        if self.0 == EMPTY_TRACK || track > self.0 {
            self.0 = track;
        }
    }

    #[inline]
    fn merge_cell(self, other: Self) -> Self {
        match (self.0, other.0) {
            (EMPTY_TRACK, other) => Self(other),
            (this, EMPTY_TRACK) => Self(this),
            (this, other) => Self(this.max(other)),
        }
    }
}

impl TopTrackCell {
    /// 取出轨道下标；空格子返回 `None`。
    #[inline]
    pub(crate) fn track(self) -> Option<usize> {
        (self.0 != EMPTY_TRACK).then_some(usize::from(self.0))
    }
}

/// 瀑布流 LOD 金字塔（覆盖层 + 热力计数层）。
pub struct WaterfallLod {
    key_count: u16,
    total_ticks: u32,
    coverage: Vec<CoverageLevelT<TopTrackCell>>,
    heat: Vec<DensityLevel>,
    max_counts: Vec<u16>,
}

/// 一帧的 LOD 档位。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WaterfallLodMode {
    /// 逐音符精确光栅。
    Exact,
    /// 彩色覆盖光栅（优先于热力图；层为覆盖金字塔层号）。
    Coverage { level: usize },
    /// 蓝色密度热力图（覆盖不可用且可见小节数 ≥ 30）。
    Overview { level: usize },
}

/// 预判当前缩放/视口是否**可能**需要 LOD（用于后台是否构建 LOD 数据）。
///
/// 与钢琴卷帘 `CpuOnionState::coverage_zoom` 同口径（基础 bin 下限 8 tick，
/// `zoom_x ≤ 2/8` 时保守认为需要），再加上可见小节数 ≥ 30 的总览条件。
/// 宁可多建一次后台 LOD，也不能在需要时没有数据。
#[must_use]
pub fn lod_may_be_needed(
    zoom_x: f32,
    measure_ticks: u32,
    visible_range: (u32, u32),
    has_notes: bool,
) -> bool {
    if !zoom_x.is_finite() || zoom_x <= 0.0 {
        return false;
    }
    // 基础覆盖 bin 最小为 8 tick：bin_ticks × zoom > 2px 时任何层都不可能满足。
    if zoom_x <= 2.0 / 8.0 {
        return true;
    }
    if !has_notes {
        return false;
    }
    let measure_ticks = measure_ticks.max(1);
    let (start, end) = visible_range;
    if end <= start {
        return false;
    }
    let first = start / measure_ticks;
    let last = end.saturating_sub(1) / measure_ticks;
    last.saturating_sub(first).saturating_add(1) >= OVERVIEW_MIN_MEASURES
}

impl WaterfallLod {
    /// 便捷入口：内部先建一次 `TrackIndex`（测试/工具用）。生产请用
    /// [`Self::build_with_index`] 复用渲染侧索引。
    #[must_use]
    pub fn build(document: &MidiDocument, workers: usize, key_count: u16) -> Self {
        let index = TrackIndex::build(document);
        Self::build_with_index(document, &index, workers, key_count)
    }

    /// 构建 LOD 数据：复用共享的热力计数与覆盖金字塔实现。
    #[must_use]
    pub fn build_with_index(
        document: &MidiDocument,
        index: &TrackIndex,
        workers: usize,
        key_count: u16,
    ) -> Self {
        crate::profiling::tracy_span!("cpu_onion.waterfall.lod_build");
        let key_count = key_count.clamp(1, MAX_NOTE_KEYS as u16);
        let keys = key_count as usize;
        let (heat, max_counts, effective_ticks) =
            build_heat_levels(document, document.total_ticks(), keys, workers);
        let coverage = build_coverage_levels::<TopTrackCell>(
            document,
            index,
            effective_ticks,
            key_count,
            workers,
        );
        let lod = Self {
            key_count,
            total_ticks: effective_ticks,
            coverage,
            heat,
            max_counts,
        };
        crate::profiling::tracy_plot!(
            "cpu_onion.waterfall.lod_memory_bytes",
            lod.memory_bytes() as f64
        );
        lod
    }

    /// LOD 数据是否覆盖当前键数（256-key 切换后需要重建）。
    #[inline]
    pub fn matches_key_count(&self, key_count: u16) -> bool {
        self.key_count == key_count.clamp(1, MAX_NOTE_KEYS as u16)
    }

    /// 诊断：占用字节数（覆盖层 + 热力层）。
    #[must_use]
    pub fn memory_bytes(&self) -> usize {
        let coverage: usize = self
            .coverage
            .iter()
            .map(|level| level.cells.len() * std::mem::size_of::<TopTrackCell>())
            .sum();
        let heat: usize = self
            .heat
            .iter()
            .map(|level| level.cells.len() * std::mem::size_of::<u16>())
            .sum();
        coverage.saturating_add(heat)
    }

    /// 与钢琴卷帘相同的覆盖选层（`bin_ticks × zoom_x ≤ 2px`）。
    #[must_use]
    pub fn coverage_level_for_zoom(&self, zoom_x: f32) -> Option<usize> {
        coverage_level_for_zoom(&self.coverage, zoom_x)
    }

    /// 覆盖层某层某 bin 的整行单元（长度 = 键数；越界返回 `None`）。
    ///
    /// 覆盖光栅逐行采样热路径用：一次取整段切片，避免每个 key 重复做
    /// `bin * keys + key` 乘法与多层边界检查。
    #[inline]
    pub(crate) fn coverage_cells(&self, level: usize, bin: usize) -> Option<&[TopTrackCell]> {
        let data = self.coverage.get(level)?;
        let keys = self.key_count as usize;
        let start = bin.saturating_mul(keys);
        data.cells.get(start..start.saturating_add(keys))
    }

    /// 覆盖层某层某单元的轨道（`bin` / `key` 越界返回 `None`）。
    #[cfg(test)]
    #[inline]
    pub(crate) fn coverage_track(&self, level: usize, bin: usize, key: usize) -> Option<usize> {
        let data = self.coverage.get(level)?;
        let keys = self.key_count as usize;
        data.cells
            .get(bin.saturating_mul(keys).saturating_add(key))
            .copied()
            .and_then(TopTrackCell::track)
    }

    /// 覆盖层该层的 `(bin_ticks, bins)`。
    #[inline]
    pub(crate) fn coverage_shape(&self, level: usize) -> Option<(u32, usize)> {
        self.coverage
            .get(level)
            .map(|data| (data.bin_ticks.max(1), data.bins.max(1)))
    }

    /// 热力层选层（与 `DensityPyramid::level_for_zoom` 共用实现）。
    #[must_use]
    pub fn heat_level_for_zoom(&self, zoom_x: f32) -> usize {
        heat_level_for_zoom(&self.heat, zoom_x)
    }

    /// 热力层某层某单元的计数。
    #[inline]
    pub(crate) fn heat_count(&self, level: usize, bin: usize, key: usize) -> u16 {
        let Some(data) = self.heat.get(level) else {
            return 0;
        };
        let keys = self.key_count as usize;
        data.cells
            .get(bin.saturating_mul(keys).saturating_add(key))
            .copied()
            .unwrap_or(0)
    }

    /// 热力层该层的 `(bin_ticks, bins, max_count)`。
    #[inline]
    pub(crate) fn heat_shape(&self, level: usize) -> Option<(u32, usize, u16)> {
        let data = self.heat.get(level)?;
        let max_count = self.max_counts.get(level).copied().unwrap_or(1).max(1);
        Some((data.bin_ticks.max(1), data.bins.max(1), max_count))
    }

    /// 热力颜色（直接复用钢琴卷帘的蓝色色带）。
    #[inline]
    pub(crate) fn heat_argb(count: u16, max_count: u16) -> u32 {
        heat_argb(count, max_count)
    }

    /// 有效总 tick（文档总长与实际最大 end 的较大者）。
    #[inline]
    pub(crate) fn total_ticks(&self) -> u32 {
        self.total_ticks
    }

    /// 选择本帧 LOD 档位：与钢琴卷帘同一优先级与阈值。
    ///
    /// 调用方需保证 `self.matches_key_count(params.key_count)`；不匹配时本函数
    /// 返回 `Exact`（不拿旧键数的覆盖层出图）。
    #[must_use]
    pub(crate) fn select_mode(
        &self,
        index: &TrackIndex,
        zoom_x: f32,
        visible_range: (u32, u32),
        key_count: u16,
    ) -> WaterfallLodMode {
        if !self.matches_key_count(key_count) {
            return WaterfallLodMode::Exact;
        }
        if let Some(level) = self.coverage_level_for_zoom(zoom_x) {
            return WaterfallLodMode::Coverage { level };
        }
        let zoom_ok = zoom_x.is_finite() && zoom_x > 0.0;
        if zoom_ok
            && index.total_notes > 0
            && visible_measure_count_for_range(index, visible_range) >= OVERVIEW_MIN_MEASURES
        {
            return WaterfallLodMode::Overview {
                level: self.heat_level_for_zoom(zoom_x),
            };
        }
        WaterfallLodMode::Exact
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lumino_midi_model::NoteEvent;

    fn doc_with_notes(
        notes: &[(usize, NoteEvent)],
        division: u16,
        total_ticks: u32,
    ) -> MidiDocument {
        let tracks = notes.iter().map(|(track, _)| *track).max().unwrap_or(0) + 1;
        let mut document = MidiDocument::empty_with_tracks(tracks.max(2) as u16, division);
        for (track, note) in notes {
            document.insert_note(*track, *note);
        }
        document.total_ticks = total_ticks;
        document
    }

    #[test]
    fn top_track_cell_keeps_largest_track() {
        let mut cell = TopTrackCell::EMPTY;
        assert_eq!(cell.track(), None);
        cell.add_track(3);
        cell.add_track(1);
        assert_eq!(cell.track(), Some(3), "后画的更大轨下标必须胜出");
        assert_eq!(cell.merge_cell(TopTrackCell(7)).track(), Some(7));
        assert_eq!(
            TopTrackCell::EMPTY.merge_cell(TopTrackCell(2)).track(),
            Some(2)
        );
    }

    #[test]
    fn coverage_levels_and_threshold_match_piano_roll() {
        let mut notes = Vec::new();
        for track in [0usize, 2usize, 5usize] {
            notes.push((track, NoteEvent::new(0, 40, 60, 100, 0)));
        }
        let document = doc_with_notes(&notes, 480, 10_000);
        let index = TrackIndex::build(&document);
        let lod = WaterfallLod::build_with_index(&document, &index, 2, 128);
        assert!(lod.matches_key_count(128));
        assert!(!lod.matches_key_count(256));
        assert_eq!(
            lod.coverage_level_for_zoom(0.1),
            Some(1),
            "选最粗且 bin_ticks×zoom≤2px 的层（16 tick × 0.1 = 1.6px）"
        );
        assert_eq!(lod.coverage_level_for_zoom(0.5), None);
        assert_eq!(lod.coverage_level_for_zoom(f32::NAN), None);
        // 上半句的选层必须与钢琴卷帘 DensityPyramid 逐函数一致（同一共享实现）。
        let pyramid = crate::DensityPyramid::build_with_index(&document, &index, 2, 128);
        let camera = crate::CanvasCamera {
            width: 100,
            height: 100,
            scroll_x: 0.0,
            scroll_y: 0.0,
            zoom_x: 0.1,
            zoom_y: 20.0,
            key_count: 128,
        };
        assert!(pyramid.can_render_coverage(&camera));
        let track = lod.coverage_track(0, 0, 60).expect("单元应有覆盖轨道");
        assert_eq!(track, 5, "覆盖层配色取最后绘制的最大轨");
    }

    #[test]
    fn mode_priority_matches_piano_roll_coverage_then_overview() {
        let mut notes = Vec::new();
        for i in 0..64u32 {
            notes.push((0, NoteEvent::new(i * 16, i * 16 + 8, 60, 100, 0)));
        }
        // division=4 → 1 小节 = 16 tick；文档 16 tick × 60 小节
        let document = doc_with_notes(&notes, 4, 960);
        let index = TrackIndex::build(&document);
        let lod = WaterfallLod::build_with_index(&document, &index, 2, 128);
        let overview_zoom = 0.5; // 基础 bin 8 × 0.5 = 4px > 2px → 覆盖不可用
        assert_eq!(lod.coverage_level_for_zoom(overview_zoom), None);
        let mode = lod.select_mode(&index, overview_zoom, (0, 960), 128);
        assert!(
            matches!(mode, WaterfallLodMode::Overview { .. }),
            "覆盖不可用且可见 ≥30 小节必须切热力图，实际 {mode:?}"
        );
        let exact = lod.select_mode(&index, overview_zoom, (0, 16), 128);
        assert_eq!(exact, WaterfallLodMode::Exact, "<30 小节不得切热力图");
        let coverage = lod.select_mode(&index, 0.1, (0, 960), 128);
        assert!(
            matches!(coverage, WaterfallLodMode::Coverage { .. }),
            "覆盖可用时优先于热力图，实际 {coverage:?}"
        );
    }

    #[test]
    fn precheck_matches_piano_roll_conservative_zoom_and_overview() {
        assert!(lod_may_be_needed(0.125, 1920, (0, 100), true));
        assert!(!lod_may_be_needed(0.5, 1920, (0, 100), true));
        assert!(lod_may_be_needed(0.5, 16, (0, 16 * 30), true));
        assert!(!lod_may_be_needed(0.5, 16, (0, 16 * 29), true));
        assert!(!lod_may_be_needed(f32::NAN, 16, (0, 1000), true));
    }
}
