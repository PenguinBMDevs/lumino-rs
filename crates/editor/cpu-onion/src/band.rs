//! 单 band 光栅化：只画非当前轨、非静音轨（onion-only）。
//!
//! 与 GPU `onion_note.wgsl` 的 PFA 画家序语义对齐：
//! - 跳过当前音轨（主轨由 GPU 渲染，恒覆盖洋葱皮，本 crate 不画）；
//! - 跳过静音轨；`current_track` 越界或 `muted` 长度不足时按 false 处理；
//! - 除当前轨外的所有洋葱皮轨统一按 Piano From Above 画家序：音符优先级键
//!   为 `(start_tick, 轨下标, 轨内事件序)`，后起音符覆盖先起音符，同起点由更
//!   大轨下标胜出，同轨同起点由更晚事件序胜出；
//! - 实际绘制采用**降序优先级 + first-wins**（owner_limit=0）：最高优先级先画
//!   占住像素，低优先级不再覆盖。与「升序 + last-wins」逐像素等价，同时保留
//!   高密度谱面的覆盖提前退出优化；
//! - 长音符（> [`LOOKBACK_TICKS`]）与正常窗口音符按 `start_tick` 降序归并；
//!   两条流在同一 tick 相遇时回文档取该 tick 的音符组按源序逆序绘制，保证
//!   轨内事件序与文档顺序一致，不依赖「长音先 / 短音先」猜测。

use std::cmp::Ordering;
use std::collections::BinaryHeap;
use std::sync::Arc;

use lumino_midi_model::{ChunkedList, MidiDocument, NoteEvent};

use crate::{
    buffer::BandBuffer,
    camera::CanvasCamera,
    color::NoteStyle,
    index::{LOOKBACK_TICKS, TrackIndex},
    notes::draw_note,
    simd::SimdLevel,
};

/// 一条 band 的完整渲染输入。
#[derive(Clone)]
pub(crate) struct BandJob {
    /// band 在画布中的起始 x（含）。
    pub(crate) x0: u32,
    /// band 结束 x（排他）。
    pub(crate) x1: u32,
    /// 相机快照。
    pub(crate) camera: CanvasCamera,
    /// band 的 tick 区间（含端点）。
    pub(crate) tick_lo: u32,
    pub(crate) tick_hi: u32,
    /// 可见 key 区间。
    pub(crate) key_min: u16,
    pub(crate) key_max: u16,
    /// 当前音轨（该轨不画）。
    pub(crate) current_track: usize,
    /// 静音位图（长度不足时缺省 false）。
    pub(crate) muted: Arc<[bool]>,
    /// 每轨颜色。
    pub(crate) style: Arc<NoteStyle>,
    /// 聚合索引（只读）。
    pub(crate) index: Arc<TrackIndex>,
    /// 音符唯一权威源（与编辑层同一个 Arc）。
    pub(crate) document: Arc<MidiDocument>,
    /// SIMD 档位。
    pub(crate) simd: SimdLevel,
    /// 是否允许画布覆盖后提前退出（测试可关闭做逐像素对照）。
    pub(crate) early_coverage: bool,
}

/// band 渲染统计。
#[derive(Debug, Default)]
#[cfg_attr(not(test), derive(Clone, Copy))]
pub(crate) struct BandStats {
    /// 实际尝试绘制的音符数（通过 tick/key 过滤）。
    pub(crate) visible_notes: u64,
    /// 覆盖提前退出的像素目标。
    pub(crate) coverage_target: usize,
    /// 实际覆盖像素数。
    pub(crate) covered: usize,
    /// 测试专用：`draw_note` 的调用顺序（生产构建没有该字段，热路径零成本）。
    #[cfg(test)]
    pub(crate) draw_order: Vec<NoteEvent>,
}

/// 堆中的候选音符：按 PFA 优先级 `(start_tick, 轨下标)` 降序弹出。
struct HeapNote {
    start: u32,
    track: usize,
    cursor: usize,
    note: NoteEvent,
}

impl PartialEq for HeapNote {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl Eq for HeapNote {}

impl Ord for HeapNote {
    fn cmp(&self, other: &Self) -> Ordering {
        self.start
            .cmp(&other.start)
            .then(self.track.cmp(&other.track))
            .then(self.cursor.cmp(&other.cursor))
    }
}

impl PartialOrd for HeapNote {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// 单轨降序游标：按 `(start_tick, 轨内事件序)` 降序产出候选音符。
struct TrackCursor<'a> {
    notes: &'a ChunkedList<NoteEvent>,
    long_notes: &'a [NoteEvent],
    tick_lo: u32,
    key_min: u16,
    key_max: u16,
    /// 窗口流下一个待考察索引（排他上界，向后递减）。
    window_next: usize,
    window_lo: usize,
    /// 长音符流下一个待考察索引（排他上界，向后递减）。
    long_next: usize,
    window_pending: Option<(u32, usize, NoteEvent)>,
    long_pending: Option<(u32, usize, NoteEvent)>,
    /// 同 tick 长/短流相遇时的文档源序组：`(tick, next, lo)`，反向遍历。
    group: Option<(u32, usize, usize)>,
}

impl<'a> TrackCursor<'a> {
    fn new(
        job: &BandJob,
        track: usize,
        notes: &'a ChunkedList<NoteEvent>,
        long_notes: &'a [NoteEvent],
    ) -> Self {
        let lookback = job.index.lookback(track);
        let (window_lo, window_hi) = if job.tick_hi == u32::MAX {
            // `tick_hi + 1` 溢出：右界直接取道末尾（含 start_tick == u32::MAX）。
            (
                notes.window_range(job.tick_lo, u32::MAX, lookback).0,
                notes.len(),
            )
        } else {
            notes.window_range(job.tick_lo, job.tick_hi + 1, lookback)
        };
        let long_hi = long_notes.partition_point(|note| note.start_tick <= job.tick_hi);
        Self {
            notes,
            long_notes,
            tick_lo: job.tick_lo,
            key_min: job.key_min,
            key_max: job.key_max,
            window_next: window_hi,
            window_lo,
            long_next: long_hi,
            window_pending: None,
            long_pending: None,
            group: None,
        }
    }

    #[inline]
    fn valid(&self, note: &NoteEvent) -> bool {
        let key = u16::from(note.key);
        note.end_tick >= self.tick_lo && key >= self.key_min && key <= self.key_max
    }

    fn fill_window(&mut self) {
        if self.window_pending.is_some() {
            return;
        }
        while self.window_next > self.window_lo {
            let index = self.window_next - 1;
            let Some(note) = self.notes.get(index) else {
                self.window_next = index;
                continue;
            };
            if note.length() <= LOOKBACK_TICKS && self.valid(note) {
                self.window_pending = Some((note.start_tick, index, *note));
                return;
            }
            self.window_next = index;
        }
    }

    fn fill_long(&mut self) {
        if self.long_pending.is_some() {
            return;
        }
        while self.long_next > 0 {
            let index = self.long_next - 1;
            let note = self.long_notes[index];
            if self.valid(&note) {
                self.long_pending = Some((note.start_tick, index, note));
                return;
            }
            self.long_next = index;
        }
    }

    /// 取同 tick 组的下一音符（按文档源序逆序，后插入/后事件序先画）。
    fn next_in_group(&mut self) -> Option<NoteEvent> {
        loop {
            let (tick, next, lo) = self.group?;
            if next <= lo {
                self.group = None;
                continue;
            }
            let index = next - 1;
            self.group = Some((tick, index, lo));
            let Some(note) = self.notes.get(index) else {
                continue;
            };
            if note.start_tick == tick && self.valid(note) {
                return Some(*note);
            }
        }
    }

    /// 剥离两流该 tick 的剩余项并建立文档源序反向组。
    fn start_group(&mut self, tick: u32) {
        let window_idx = self
            .window_pending
            .take()
            .map_or(self.window_next, |(_, index, _)| index);
        let long_idx = self
            .long_pending
            .take()
            .map_or(self.long_next, |(_, index, _)| index);
        self.window_next = window_idx;
        while self.window_next > self.window_lo {
            let Some(note) = self.notes.get(self.window_next - 1) else {
                break;
            };
            if note.start_tick != tick {
                break;
            }
            self.window_next -= 1;
        }
        self.long_next = long_idx;
        while self.long_next > 0 && self.long_notes[self.long_next - 1].start_tick == tick {
            self.long_next -= 1;
        }
        let (lo, mut hi) = self.notes.window_range(tick, tick.saturating_add(1), 0);
        if tick == u32::MAX {
            hi = self.notes.len();
        }
        self.group = Some((tick, hi, lo));
    }

    fn consume_pending(&mut self, from_window: bool) {
        if from_window {
            if let Some((_, index, _)) = self.window_pending.take() {
                self.window_next = index;
            }
        } else {
            if let Some((_, index, _)) = self.long_pending.take() {
                self.long_next = index;
            }
        }
    }

    /// 产出本轨下一个音符（PFA 优先级降序：起点大者先，事件序后插入者先）。
    fn next_note(&mut self) -> Option<NoteEvent> {
        loop {
            if let Some(note) = self.next_in_group() {
                return Some(note);
            }
            self.fill_window();
            self.fill_long();
            let window_pending = self.window_pending;
            let long_pending = self.long_pending;
            match (window_pending, long_pending) {
                (Some((window_start, _, window_note)), Some((long_start, _, long_note))) => {
                    if window_start == long_start {
                        self.start_group(window_start);
                        continue;
                    }
                    if window_start > long_start {
                        self.consume_pending(true);
                        return Some(window_note);
                    }
                    self.consume_pending(false);
                    return Some(long_note);
                }
                (Some((_, _, note)), None) => {
                    self.consume_pending(true);
                    return Some(note);
                }
                (None, Some((_, _, note))) => {
                    self.consume_pending(false);
                    return Some(note);
                }
                (None, None) => return None,
            }
        }
    }
}

/// 计算本 band 的覆盖目标像素数（提前退出用；`0` 表示无需绘制）。
fn coverage_target(job: &BandJob, width: usize, height: usize) -> usize {
    let key_lo = u32::from(job.key_min.min(127));
    let key_hi = u32::from(job.key_max.min(127));
    let visible_key_mask = if key_hi >= key_lo {
        let span = key_hi - key_lo + 1;
        if span >= 128 {
            u128::MAX
        } else {
            ((1u128 << span) - 1) << key_lo
        }
    } else {
        0
    };
    let active_keys = crate::profiling::tracy_zone!("cpu_onion.band.active_keys", {
        job.index
            .active_keys(job.tick_lo, job.tick_hi, job.current_track, &job.muted)
            & visible_key_mask
    });
    let active_rows = if job.index.key_masks.is_empty() {
        height
    } else {
        (active_keys.count_ones() as usize)
            .saturating_mul(job.camera.zoom_y.ceil().max(1.0) as usize)
            .min(height)
    };
    if job.early_coverage {
        width.saturating_mul(active_rows)
    } else {
        usize::MAX
    }
}

/// 为候选轨建立降序游标并把各轨首个音符压入最大堆。
///
/// 返回 `(游标表, 堆, 扫描轨数, 有候选的轨数)`；候选轨只做减集，实际像素顺序由
/// 堆按 PFA `(start_tick, 轨下标)` 降序弹出决定。
fn build_cursor_heap<'a>(
    job: &'a BandJob,
    track_count: usize,
    candidates: Option<usize>,
    candidate_tracks: &[u32],
) -> (Vec<TrackCursor<'a>>, BinaryHeap<HeapNote>, u64, u64) {
    let mut cursors: Vec<TrackCursor<'a>> = Vec::new();
    let mut heap: BinaryHeap<HeapNote> = BinaryHeap::new();
    let mut tracks_scanned = 0u64;
    let mut tracks_drawn = 0u64;
    let mut push_track = |track: usize| {
        if track >= track_count || track == job.current_track {
            return;
        }
        if job.muted.get(track).copied().unwrap_or(false) {
            return;
        }
        let notes = job.document.track_notes(track);
        if notes.is_empty() {
            return;
        }
        tracks_scanned = tracks_scanned.saturating_add(1);
        let cursor_index = cursors.len();
        let mut cursor = TrackCursor::new(job, track, notes, job.index.long_notes(track));
        if let Some(note) = cursor.next_note() {
            tracks_drawn = tracks_drawn.saturating_add(1);
            heap.push(HeapNote {
                start: note.start_tick,
                track,
                cursor: cursor_index,
                note,
            });
        }
        cursors.push(cursor);
    };
    if let Some(count) = candidates {
        for &track in &candidate_tracks[..count.min(candidate_tracks.len())] {
            push_track(track as usize);
        }
    } else {
        for track in 0..track_count {
            push_track(track);
        }
    }
    (cursors, heap, tracks_scanned, tracks_drawn)
}

/// 渲染一条 band 到透明 band 缓冲。
pub(crate) fn render_band(job: &BandJob, buffer: &mut BandBuffer) -> BandStats {
    crate::profiling::tracy_span!("cpu_onion.band.render");
    let width = (job.x1 - job.x0) as usize;
    let height = job.camera.height as usize;
    crate::profiling::tracy_zone!("cpu_onion.band.buffer", {
        buffer.ensure(width, height);
        buffer.clear();
    });

    let mut stats = BandStats::default();
    crate::profiling::tracy_plot!("cpu_onion.band.width", width);
    crate::profiling::tracy_plot!("cpu_onion.band.height", height);
    if width == 0 || height == 0 {
        crate::profiling::tracy_plot!("cpu_onion.band.visible_notes", 0);
        return stats;
    }

    let target = coverage_target(job, width, height);
    stats.coverage_target = target;
    crate::profiling::tracy_plot!("cpu_onion.band.coverage_target", target as f64);
    if target == 0 {
        crate::profiling::tracy_plot!("cpu_onion.band.visible_notes", 0);
        return stats;
    }

    let track_count = job.document.notes.len();
    let mut candidate_tracks: Vec<u32> = Vec::new();
    let candidates = crate::profiling::tracy_zone!("cpu_onion.band.occupancy", {
        job.index
            .occupancy_candidates(job.tick_lo, job.tick_hi, &mut candidate_tracks)
    });
    crate::profiling::tracy_plot!(
        "cpu_onion.band.tracks_candidates",
        candidates.unwrap_or(track_count) as f64
    );

    let (mut cursors, mut heap, tracks_scanned, tracks_drawn) =
        crate::profiling::tracy_zone!("cpu_onion.band.tracks", {
            build_cursor_heap(job, track_count, candidates, &candidate_tracks)
        });
    let mut covered = 0usize;
    while let Some(entry) = heap.pop() {
        let covered_now = draw_one(job, buffer, entry.track, &entry.note, &mut stats);
        covered = covered.saturating_add(covered_now);
        if let Some(next) = cursors[entry.cursor].next_note() {
            heap.push(HeapNote {
                start: next.start_tick,
                track: entry.track,
                cursor: entry.cursor,
                note: next,
            });
        }
        if covered >= target {
            break;
        }
    }
    stats.covered = covered;
    crate::profiling::tracy_plot!("cpu_onion.band.tracks_scanned", tracks_scanned);
    crate::profiling::tracy_plot!("cpu_onion.band.tracks_drawn", tracks_drawn);
    crate::profiling::tracy_plot!("cpu_onion.band.visible_notes", stats.visible_notes);
    crate::profiling::tracy_plot!("cpu_onion.band.covered", stats.covered);
    stats
}

/// 单个音符：过滤 + 光栅化 + 统计（堆弹出路径与测试共用）。
fn draw_one(
    job: &BandJob,
    buffer: &mut BandBuffer,
    track: usize,
    note: &NoteEvent,
    stats: &mut BandStats,
) -> usize {
    if (note.key as u16) < job.key_min || (note.key as u16) > job.key_max {
        return 0;
    }
    #[cfg(test)]
    stats.draw_order.push(*note);
    if let Some(covered) = draw_note(job, buffer, track, note) {
        stats.visible_notes = stats.visible_notes.saturating_add(1);
        covered
    } else {
        0
    }
}

#[cfg(test)]
mod tests;
