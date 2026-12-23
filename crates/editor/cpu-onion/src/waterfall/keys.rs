//! 活跃键计算与键盘层绘制。
//!
//! - 活跃键判定按 PFA 半开区间：`start <= scroll/zoom < start + len`（终点熄灭），
//!   取值用同一 f32 表达式；
//! - 同键多音符按 Piano From Above 键色优先级：`(start_tick, 轨下标)` 最大者胜出
//!   （最近按下的音符点亮键；同起点由更大轨下标胜出），轨内同起点同色无需事件序；
//! - 键盘绘制顺序：白键全部先画、黑键后画（黑键覆盖白键），与 `KeyboardRenderer`
//!   的绘制顺序一致；底色白 255 / 黑 0，活跃键按 `blend_key_color` 混合。

use lumino_midi_model::{MidiDocument, NoteEvent};

use super::{
    geometry::KeyLayout,
    style::{WaterfallStyle, blend_active, opaque_argb},
};
use crate::{
    index::{LOOKBACK_TICKS, TrackIndex},
    simd::SimdLevel,
};

/// 无活跃轨哨兵（轨下标为 usize，取 u32 最大值；文档轨数远小于此）。
pub(crate) const NO_TRACK: u32 = u32::MAX;

/// 每键活跃轨（长度 256，覆盖 128/256 键模式；未命中为 [`NO_TRACK`]）。
pub(crate) type ActiveKeys = [u32; super::geometry::MAX_NOTE_KEYS];

/// 音符区间是否覆盖落点 tick（与 PFA 一致半开区间：起点含、终点不含）。
#[inline]
fn covers(note: &NoteEvent, tk: f32) -> bool {
    let start = note.start_tick as f32;
    let len = note.end_tick.saturating_sub(note.start_tick) as f32;
    tk >= start && tk < start + len
}

/// 并发扫描候选轨的最小候选数（小批量单线程更快，也避免小文档初始化 rayon 池）。
const PARALLEL_MIN_CANDIDATES: usize = 128;

/// 活跃键扫描的计数（诊断 plot）。
#[derive(Debug, Clone, Copy, Default)]
struct ActiveCounters {
    short_notes: usize,
    long_notes: usize,
}

/// 活跃键扫描的不变输入（串行/并行共用）。
struct ActiveScan<'a> {
    document: &'a MidiDocument,
    index: &'a TrackIndex,
    tk: f32,
    floor: u32,
    key_limit: usize,
}

impl ActiveScan<'_> {
    /// 候选音符与当前胜者比较并写入 `(out, starts)`：起点更大者胜，同起点轨下标更大者胜。
    fn consider(
        &self,
        note: &NoteEvent,
        track: u32,
        key: usize,
        out: &mut ActiveKeys,
        starts: &mut [u32; super::geometry::MAX_NOTE_KEYS],
        resolved: &mut usize,
    ) {
        if !covers(note, self.tk) {
            return;
        }
        let has = out[key] != NO_TRACK;
        let better = !has
            || note.start_tick > starts[key]
            || (note.start_tick == starts[key] && track > out[key]);
        if !better {
            return;
        }
        let was_floor = has && starts[key] == self.floor;
        out[key] = track;
        starts[key] = note.start_tick;
        if !was_floor && note.start_tick == self.floor {
            *resolved += 1;
        }
    }

    /// 检查单条轨在落点 tick 的活跃键，按 PFA 优先级合并进 `(out, starts)`。
    fn visit_track(
        &self,
        track: usize,
        out: &mut ActiveKeys,
        starts: &mut [u32; super::geometry::MAX_NOTE_KEYS],
        resolved: &mut usize,
        counters: &mut ActiveCounters,
    ) {
        let notes = self.document.track_notes(track);
        if notes.is_empty() {
            return;
        }
        let track_u32 = track as u32;
        let lookback = self
            .index
            .max_len
            .get(track)
            .copied()
            .unwrap_or(LOOKBACK_TICKS)
            .min(LOOKBACK_TICKS);
        let lo = notes.partition_point(self.floor.saturating_sub(lookback));
        for (_, note) in notes.iter_window(lo, notes.len()) {
            if note.start_tick > self.floor || *resolved >= self.key_limit {
                break;
            }
            counters.short_notes += 1;
            let key = usize::from(note.key);
            if key < self.key_limit {
                self.consider(note, track_u32, key, out, starts, resolved);
            }
        }
        if *resolved >= self.key_limit {
            return;
        }
        let long_notes = self.index.long_notes(track);
        let upper = long_notes.partition_point(|note| note.start_tick <= self.floor);
        for note in &long_notes[..upper] {
            counters.long_notes += 1;
            let key = usize::from(note.key);
            if key < self.key_limit {
                self.consider(note, track_u32, key, out, starts, resolved);
                if *resolved >= self.key_limit {
                    return;
                }
            }
        }
    }
}

/// 合并两批活跃键结果：每个 key 取 `(start_tick, 轨下标)` 更大的胜者。
fn merge_active(
    left: &mut ActiveKeys,
    left_starts: &mut [u32; super::geometry::MAX_NOTE_KEYS],
    right: &ActiveKeys,
    right_starts: &[u32; super::geometry::MAX_NOTE_KEYS],
    key_limit: usize,
) {
    for key in 0..key_limit {
        let candidate = right[key];
        if candidate == NO_TRACK {
            continue;
        }
        let better = left[key] == NO_TRACK
            || right_starts[key] > left_starts[key]
            || (right_starts[key] == left_starts[key] && candidate > left[key]);
        if better {
            left[key] = candidate;
            left_starts[key] = right_starts[key];
        }
    }
}

fn merge_counters(left: &mut ActiveCounters, right: ActiveCounters) {
    left.short_notes = left.short_notes.saturating_add(right.short_notes);
    left.long_notes = left.long_notes.saturating_add(right.long_notes);
}

/// 单线程扫描：按调用方给定轨迹顺序（降序）逐轨检查，全部键已由 floor 起点写定后提前停止。
fn scan_tracks_serial(
    scan: &ActiveScan<'_>,
    tracks: impl Iterator<Item = usize>,
    out: &mut ActiveKeys,
    starts: &mut [u32; super::geometry::MAX_NOTE_KEYS],
) -> ActiveCounters {
    let mut resolved = 0usize;
    let mut counters = ActiveCounters::default();
    for track in tracks {
        if resolved >= scan.key_limit {
            break;
        }
        scan.visit_track(track, out, starts, &mut resolved, &mut counters);
    }
    counters
}

/// 多线程扫描候选轨：按 chunk 分摊到 rayon 线程池，每块独立求 `(start, 最高轨)` 后按 key 合并。
fn scan_tracks_parallel(
    scan: &ActiveScan<'_>,
    candidates: &[u32],
    track_count: usize,
) -> (ActiveKeys, ActiveCounters) {
    crate::profiling::tracy_zone!("cpu_onion.waterfall.active_parallel_scan", {
        use rayon::prelude::*;
        let threads = rayon::current_num_threads().max(1);
        let chunk_len = candidates.len().div_ceil(threads).max(1);
        let (tracks, _starts, counters) = candidates
            .par_chunks(chunk_len)
            .map(|chunk| {
                let mut out = [NO_TRACK; super::geometry::MAX_NOTE_KEYS];
                let mut starts = [0u32; super::geometry::MAX_NOTE_KEYS];
                let mut resolved = 0usize;
                let mut counters = ActiveCounters::default();
                for &track in chunk.iter().rev() {
                    if resolved >= scan.key_limit {
                        break;
                    }
                    let track = track as usize;
                    if track < track_count {
                        scan.visit_track(
                            track,
                            &mut out,
                            &mut starts,
                            &mut resolved,
                            &mut counters,
                        );
                    }
                }
                (out, starts, counters)
            })
            .reduce(
                || {
                    (
                        [NO_TRACK; super::geometry::MAX_NOTE_KEYS],
                        [0u32; super::geometry::MAX_NOTE_KEYS],
                        ActiveCounters::default(),
                    )
                },
                |mut left, right| {
                    merge_active(&mut left.0, &mut left.1, &right.0, &right.1, scan.key_limit);
                    merge_counters(&mut left.2, right.2);
                    left
                },
            );
        (tracks, counters)
    })
}

/// 计算落点 tick 处的活跃键轨（`out` 长度固定 256）。
///
/// PFA 键色优先级：同键取 `(start_tick, 轨下标)` 最大者（最近按下的音符）；
/// 轨道仍按**降序**扫描：一旦某键已由 `start_tick == floor` 的高轨写定，后续
/// 更低轨既不能靠同起点更高轨胜出，也不能靠更晚起点胜出，可提前跳过。
/// 候选轨较多（≥128）且 rayon 线程数 >1 时分块并行，各块求局部胜者后按 key 合并。
pub(crate) fn compute_active_tracks(
    document: &MidiDocument,
    index: &TrackIndex,
    tk: f32,
    key_count: u16,
    scratch: &mut Vec<u32>,
    out: &mut ActiveKeys,
) {
    crate::profiling::tracy_span!("cpu_onion.waterfall.active_keys");
    out.fill(NO_TRACK);
    let mut starts = [0u32; super::geometry::MAX_NOTE_KEYS];
    if !tk.is_finite() || tk < 0.0 {
        return;
    }
    let floor = tk.floor().min(u32::MAX as f32) as u32;
    let key_limit = usize::from(key_count).min(super::geometry::MAX_NOTE_KEYS);
    if key_limit == 0 {
        return;
    }
    let track_count = document.notes.len();
    let occupancy = crate::profiling::tracy_zone!("cpu_onion.waterfall.active_occupancy", {
        index.occupancy_candidates(floor, floor, scratch)
    });
    crate::profiling::tracy_plot!(
        "cpu_onion.waterfall.active_candidates",
        occupancy.unwrap_or(0) as f64
    );
    let scan = ActiveScan {
        document,
        index,
        tk,
        floor,
        key_limit,
    };
    let counters = crate::profiling::tracy_zone!("cpu_onion.waterfall.active_scan", {
        match occupancy {
            Some(count) if count >= PARALLEL_MIN_CANDIDATES && rayon::current_num_threads() > 1 => {
                crate::profiling::tracy_plot!("cpu_onion.waterfall.active_parallel", 1.0);
                let (parallel_out, counters) =
                    scan_tracks_parallel(&scan, &scratch[..count], track_count);
                *out = parallel_out;
                counters
            }
            Some(count) => {
                crate::profiling::tracy_plot!("cpu_onion.waterfall.active_parallel", 0.0);
                let tracks = scratch[..count]
                    .iter()
                    .rev()
                    .map(|&track| track as usize)
                    .filter(|&track| track < track_count);
                scan_tracks_serial(&scan, tracks, out, &mut starts)
            }
            None => {
                crate::profiling::tracy_plot!("cpu_onion.waterfall.active_parallel", 0.0);
                scan_tracks_serial(&scan, (0..track_count).rev(), out, &mut starts)
            }
        }
    });
    crate::profiling::tracy_plot!(
        "cpu_onion.waterfall.active_short_notes",
        counters.short_notes as f64
    );
    crate::profiling::tracy_plot!(
        "cpu_onion.waterfall.active_long_notes",
        counters.long_notes as f64
    );
    let active_count = out.iter().filter(|&&track| track != NO_TRACK).count();
    crate::profiling::tracy_plot!("cpu_onion.waterfall.active_key_count", active_count as f64);
}

/// 把键盘层（含活跃键）重画进内部 `0xAARRGGBB` 帧的底部区域。
pub(crate) fn draw_keyboard(
    frame: &mut [u32],
    layout: &KeyLayout,
    style: &WaterfallStyle,
    active: &ActiveKeys,
    simd: SimdLevel,
) {
    crate::profiling::tracy_span!("cpu_onion.waterfall.keyboard");
    let width = layout.width() as usize;
    let height = layout.height() as usize;
    if width == 0 || height == 0 || frame.len() != width.saturating_mul(height) {
        return;
    }
    let columns = layout.columns();
    let keys = usize::from(layout.key_count()).min(columns.len());
    // 先白后黑：黑键覆盖白键（与 key_layout / GPU 绘制顺序一致）。
    for black_pass in [false, true] {
        for (column, &active_track) in columns.iter().take(keys).zip(active.iter()) {
            if column.is_black != black_pass {
                continue;
            }
            let x0 = column.px0.clamp(0, width as i32);
            let x1 = column.px1.clamp(0, width as i32);
            let y0 = column.kb_y0.clamp(0, height as i32);
            let y1 = column.kb_y1.clamp(0, height as i32);
            if x1 <= x0 || y1 <= y0 {
                continue;
            }
            let base = if column.is_black { 0u8 } else { 255u8 };
            let color = if active_track == NO_TRACK {
                if column.is_black {
                    0xFF00_0000
                } else {
                    0xFFFF_FFFF
                }
            } else {
                let overlay = style.overlay_rgb(active_track as usize);
                opaque_argb(blend_active(base, overlay))
            };
            for y in y0 as usize..y1 as usize {
                if let Some(row) = frame.get_mut(y * width..(y + 1) * width) {
                    crate::simd::fill_row(row, x0, x1, color, simd);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lumino_midi_model::NoteEvent;

    fn doc(notes: &[(usize, NoteEvent)]) -> MidiDocument {
        let tracks = notes.iter().map(|(track, _)| *track).max().unwrap_or(0) + 1;
        let mut document = MidiDocument::empty_with_tracks(tracks.max(1) as u16, 480);
        for (track, note) in notes {
            document.insert_note(*track, *note);
        }
        document
    }

    #[test]
    fn active_key_condition_is_half_open_at_end() {
        let document = doc(&[(0, NoteEvent::new(100, 200, 60, 100, 0))]);
        let index = TrackIndex::build(&document);
        let mut out = [NO_TRACK; 256];
        let mut scratch = Vec::new();

        compute_active_tracks(&document, &index, 100.0, 128, &mut scratch, &mut out);
        assert_eq!(out[60], 0, "起点闭区间必须点亮");
        compute_active_tracks(&document, &index, 199.5, 128, &mut scratch, &mut out);
        assert_eq!(out[60], 0, "终点前仍须点亮");
        compute_active_tracks(&document, &index, 200.0, 128, &mut scratch, &mut out);
        assert_eq!(
            out[60], NO_TRACK,
            "终点不含（PFA 半开区间），终点 tick 熄灭"
        );
        compute_active_tracks(&document, &index, 99.99, 128, &mut scratch, &mut out);
        assert_eq!(out[60], NO_TRACK);
    }

    #[test]
    fn active_key_latest_start_wins_then_higher_track() {
        let document = doc(&[
            (4, NoteEvent::new(0, 100, 60, 100, 0)),
            (1, NoteEvent::new(10, 100, 60, 100, 0)),
            (0, NoteEvent::new(20, 100, 64, 100, 0)),
            (3, NoteEvent::new(20, 100, 64, 100, 0)),
        ]);
        let index = TrackIndex::build(&document);
        let mut out = [NO_TRACK; 256];
        let mut scratch = Vec::new();
        compute_active_tracks(&document, &index, 50.0, 128, &mut scratch, &mut out);
        assert_eq!(out[60], 1, "同键必须由后起音符胜出，即使它轨下标更小");
        assert_eq!(out[64], 3, "同起点音符由更大轨下标胜出");
    }

    #[test]
    fn active_keys_skip_keys_outside_key_count() {
        let document = doc(&[(0, NoteEvent::new(0, 100, 200, 100, 0))]);
        let index = TrackIndex::build(&document);
        let mut out = [NO_TRACK; 256];
        let mut scratch = Vec::new();
        compute_active_tracks(&document, &index, 50.0, 128, &mut scratch, &mut out);
        assert_eq!(out[200], NO_TRACK, "key >= key_count 不参与键盘绘制");
    }

    #[test]
    fn active_keys_stop_after_all_keys_resolved() {
        // 128 轨覆盖 128 个键同一 tick：降序扫描在点亮全部键后提前收敛，
        // 低轨（0..127）即使有更早的音符也不得覆盖高轨结果。
        let mut notes = Vec::new();
        for key in 0..128u8 {
            notes.push((
                127usize - usize::from(key),
                NoteEvent::new(0, 100, key, 100, 0),
            ));
        }
        notes.push((0, NoteEvent::new(0, 100, 0, 100, 0)));
        let document = doc(&notes);
        let index = TrackIndex::build(&document);
        let mut out = [NO_TRACK; 256];
        let mut scratch = Vec::new();
        compute_active_tracks(&document, &index, 50.0, 128, &mut scratch, &mut out);
        for key in 0..128u8 {
            assert_eq!(
                out[usize::from(key)],
                (127 - usize::from(key)) as u32,
                "key {key} 必须保留最高轨胜者"
            );
        }
    }

    #[test]
    fn active_keys_use_narrowed_lookback_and_exclude_boundary_end() {
        // 音符长 300（< LOOKBACK_TICKS）：max_len 收缩窗口后，起点命中、
        // 终点（半开区间，同 PFA）熄灭。
        let document = doc(&[(2, NoteEvent::new(1000, 1300, 60, 100, 0))]);
        let index = TrackIndex::build(&document);
        let mut out = [NO_TRACK; 256];
        let mut scratch = Vec::new();
        compute_active_tracks(&document, &index, 1000.0, 128, &mut scratch, &mut out);
        assert_eq!(out[60], 2, "起点闭区间必须命中");
        compute_active_tracks(&document, &index, 1299.5, 128, &mut scratch, &mut out);
        assert_eq!(out[60], 2, "终点前必须命中（收缩窗口不能漏边界）");
        compute_active_tracks(&document, &index, 1300.0, 128, &mut scratch, &mut out);
        assert_eq!(out[60], NO_TRACK, "终点不含，必须熄灭");
    }

    #[test]
    fn parallel_active_keys_match_brute_force() {
        // >128 条候选轨触发 rayon 并行路径；结果必须与逐轨暴力判定逐项一致。
        let mut notes = Vec::new();
        for track in 0..300usize {
            let key = (track % 128) as u8;
            let start = (track % 7) as u32 * 10;
            notes.push((track, NoteEvent::new(start, start + 100, key, 100, 0)));
        }
        notes.push((5, NoteEvent::new(0, 500, 60, 100, 0)));
        let document = doc(&notes);
        let index = TrackIndex::build(&document);
        let mut out = [NO_TRACK; 256];
        let mut scratch = Vec::new();
        compute_active_tracks(&document, &index, 50.0, 128, &mut scratch, &mut out);
        let mut expected = [NO_TRACK; 256];
        let mut expected_start = [0u32; 256];
        for track in 0..=299usize {
            for note in document.track_notes(track).iter() {
                if covers(note, 50.0) {
                    let key = usize::from(note.key);
                    let track_u32 = track as u32;
                    if expected[key] == NO_TRACK
                        || note.start_tick > expected_start[key]
                        || (note.start_tick == expected_start[key] && track_u32 > expected[key])
                    {
                        expected[key] = track_u32;
                        expected_start[key] = note.start_tick;
                    }
                }
            }
        }
        assert_eq!(
            out[..128],
            expected[..128],
            "并行分块归并必须与暴力结果一致"
        );
    }
}
