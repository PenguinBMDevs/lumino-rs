//! 活跃键计算与键盘层绘制。
//!
//! - 活跃键判定与 `KEYCOLOR_SHADER` 一致：`start <= scroll/zoom <= start + len`
//!   （两端闭）；取值用同一 f32 表达式；
//! - 同键多轨按瀑布流绘制顺序（轨升序，后画覆盖）确定胜者：最高轨下标胜出；
//!   同轨内颜色一致，无需再比音符顺序；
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

/// 音符区间是否覆盖落点 tick（与 `KEYCOLOR_SHADER` 的 f32 判定同式）。
#[inline]
fn covers(note: &NoteEvent, tk: f32) -> bool {
    let start = note.start_tick as f32;
    let len = note.end_tick.saturating_sub(note.start_tick) as f32;
    tk >= start && tk <= start + len
}

/// 计算落点 tick 处的活跃键轨（`out` 长度固定 256）。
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
    if !tk.is_finite() || tk < 0.0 {
        return;
    }
    let floor = tk.floor().min(u32::MAX as f32) as u32;
    let key_limit = usize::from(key_count).min(super::geometry::MAX_NOTE_KEYS);
    let track_count = document.notes.len();

    let mut visit = |track: usize| {
        let notes = document.track_notes(track);
        if notes.is_empty() {
            return;
        }
        let (lo, hi) = notes.window_range(floor, floor.saturating_add(1), LOOKBACK_TICKS);
        for (_, note) in notes.iter_window(lo, hi) {
            if usize::from(note.key) < key_limit && covers(note, tk) {
                out[usize::from(note.key)] = track as u32;
            }
        }
        for note in index.long_notes(track) {
            if note.start_tick > floor {
                break;
            }
            if usize::from(note.key) < key_limit && covers(note, tk) {
                out[usize::from(note.key)] = track as u32;
            }
        }
    };

    match index.occupancy_candidates(floor, floor, scratch) {
        Some(count) => {
            for &track in &scratch[..count] {
                let track = track as usize;
                if track < track_count {
                    visit(track);
                }
            }
        }
        None => {
            for track in 0..track_count {
                visit(track);
            }
        }
    }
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
    fn active_key_condition_is_inclusive_both_ends() {
        let document = doc(&[(0, NoteEvent::new(100, 200, 60, 100, 0))]);
        let index = TrackIndex::build(&document);
        let mut out = [NO_TRACK; 256];
        let mut scratch = Vec::new();

        compute_active_tracks(&document, &index, 100.0, 128, &mut scratch, &mut out);
        assert_eq!(out[60], 0, "起点闭区间必须点亮");
        compute_active_tracks(&document, &index, 200.0, 128, &mut scratch, &mut out);
        assert_eq!(out[60], 0, "终点闭区间必须点亮");
        compute_active_tracks(&document, &index, 200.01, 128, &mut scratch, &mut out);
        assert_eq!(out[60], NO_TRACK, "超过终点必须熄灭");
        compute_active_tracks(&document, &index, 99.99, 128, &mut scratch, &mut out);
        assert_eq!(out[60], NO_TRACK);
    }

    #[test]
    fn active_key_highest_track_wins() {
        let document = doc(&[
            (0, NoteEvent::new(0, 100, 60, 100, 0)),
            (4, NoteEvent::new(10, 100, 60, 100, 0)),
            (2, NoteEvent::new(20, 100, 64, 100, 0)),
        ]);
        let index = TrackIndex::build(&document);
        let mut out = [NO_TRACK; 256];
        let mut scratch = Vec::new();
        compute_active_tracks(&document, &index, 50.0, 128, &mut scratch, &mut out);
        assert_eq!(out[60], 4, "同键必须由后画的更高轨胜出");
        assert_eq!(out[64], 2);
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
}
