//! Exact 逐音符光栅：全部音轨按 Piano From Above 画家顺序覆盖（无边框/无抗锯齿/不透明）。
//!
//! PFA 画家顺序：
//! 1. 键层优先：白键层全部音符先画，黑键层后画（黑键列覆盖相邻白键列时黑键胜出）；
//! 2. 同层内按 `(start_tick, 轨下标)` 升序绘制：后起音符覆盖先起音符；同起点时
//!    更大轨下标后画胜出。Lumino 同轨同起点音符颜色一致，轨内事件序不影响像素。
//!
//! 每行像素只取决于该行的 tick / 键列与文档内容，因此「竖直升序平移 + 顶部窄条」
//! 与整帧重绘逐像素一致。

use lumino_midi_model::{ChunkedList, MidiDocument, NoteEvent};

use super::{
    geometry::{KeyLayout, is_black_key},
    style::WaterfallStyle,
};
use crate::{
    index::{LOOKBACK_TICKS, TrackIndex},
    simd::{SimdLevel, fill_row},
};

/// 一条待绘制音符及其 PFA 排序键。
struct PaintNote {
    /// 0 = 白键层，1 = 黑键层（黑键层后画）。
    layer: u8,
    start: u32,
    track: u32,
    note: NoteEvent,
}

/// Exact 行带渲染的输入（收敛参数表）。
pub(crate) struct ExactRenderCtx<'a> {
    pub(crate) frame: &'a mut [u32],
    pub(crate) layout: &'a KeyLayout,
    pub(crate) document: &'a MidiDocument,
    pub(crate) index: &'a TrackIndex,
    pub(crate) style: &'a WaterfallStyle,
    pub(crate) zoom_x: f32,
    pub(crate) scroll_x: f32,
    pub(crate) row_min: u32,
    pub(crate) row_max: u32,
    pub(crate) simd: SimdLevel,
}

/// 像素光栅所需的不变参数。
struct NoteRasterCtx<'a> {
    layout: &'a KeyLayout,
    style: &'a WaterfallStyle,
    zoom_x: f32,
    scroll_x: f32,
    row_min: u32,
    row_max: u32,
    simd: SimdLevel,
}

/// 绘制行带 `[row_min, row_max)` 的 Exact 音符（调用方负责先清空该行带）。
pub(crate) fn render_exact_rows(ctx: ExactRenderCtx<'_>) {
    crate::profiling::tracy_span!("cpu_onion.waterfall.render_exact");
    let ExactRenderCtx {
        frame,
        layout,
        document,
        index,
        style,
        zoom_x,
        scroll_x,
        row_min,
        row_max,
        simd,
    } = ctx;
    let width = layout.width() as usize;
    let height = layout.height() as usize;
    let row_min = row_min.min(height as u32);
    let row_max = row_max.min(height as u32);
    if width == 0 || row_max <= row_min || frame.len() != width.saturating_mul(height) {
        return;
    }
    let (tick_lo, tick_hi) = layout.tick_range_for_rows(row_min, row_max, zoom_x, scroll_x);
    if tick_hi <= tick_lo {
        return;
    }
    let raster = NoteRasterCtx {
        layout,
        style,
        zoom_x,
        scroll_x,
        row_min,
        row_max,
        simd,
    };
    let track_count = document.notes.len();
    let mut candidates = Vec::new();
    let occupancy = crate::profiling::tracy_zone!("cpu_onion.waterfall.exact_occupancy", {
        index.occupancy_candidates(tick_lo, tick_hi, &mut candidates)
    });
    let mut painted: Vec<PaintNote> = Vec::new();
    let mut drawn_tracks = 0usize;
    let mut draw_track = |track: usize| {
        if track >= track_count {
            return;
        }
        let notes = document.track_notes(track);
        if notes.is_empty() {
            return;
        }
        drawn_tracks += 1;
        draw_track_notes(
            index.long_notes(track),
            track,
            notes,
            tick_lo,
            tick_hi,
            &mut painted,
        );
    };
    if let Some(count) = occupancy {
        for &track in &candidates[..count.min(candidates.len())] {
            draw_track(track as usize);
        }
    } else {
        for track in 0..track_count {
            draw_track(track);
        }
    }
    // 画家序：白键层先、黑键层后；同层按 (起点, 轨下标) 升序（后画者在最上）。
    painted.sort_unstable_by_key(|item| (item.layer, item.start, item.track));
    for item in &painted {
        draw_note_pixels(frame, &raster, item.track as usize, &item.note);
    }
    crate::profiling::tracy_plot!(
        "cpu_onion.waterfall.exact_occupancy",
        if occupancy.is_some() { 1.0 } else { 0.0 }
    );
    crate::profiling::tracy_plot!("cpu_onion.waterfall.exact_tracks", drawn_tracks as f64);
    crate::profiling::tracy_plot!("cpu_onion.waterfall.exact_notes", painted.len() as f64);
}

/// 收集单条轨道在当前行带内的候选音符（含跨入的长音符）。
fn draw_track_notes(
    long_notes: &[NoteEvent],
    track: usize,
    notes: &ChunkedList<NoteEvent>,
    tick_lo: u32,
    tick_hi: u32,
    painted: &mut Vec<PaintNote>,
) {
    crate::profiling::tracy_span!("cpu_onion.waterfall.track");
    let (lo, hi) = notes.window_range(tick_lo, tick_hi.saturating_add(1), LOOKBACK_TICKS);
    let mut push_note = |note: &NoteEvent| {
        if note.end_tick < tick_lo {
            return;
        }
        let layer = u8::from(is_black_key(i32::from(note.key)));
        painted.push(PaintNote {
            layer,
            start: note.start_tick,
            track: track as u32,
            note: *note,
        });
    };
    if long_notes.is_empty() {
        for (_, note) in notes.iter_window(lo, hi) {
            push_note(note);
        }
        return;
    }
    for (_, note) in notes.iter_window(lo, hi) {
        // 超过 lookback 的长音符由 `long_notes` 单独补齐，窗口内跳过避免重复绘制。
        if note.length() <= LOOKBACK_TICKS {
            push_note(note);
        }
    }
    for note in long_notes {
        if note.start_tick > tick_hi {
            break;
        }
        push_note(note);
    }
}

/// 把一个音符的矩形（裁剪到行带 `[row_min, row_max)` 与画布宽度）覆盖写入内部帧。
fn draw_note_pixels(frame: &mut [u32], ctx: &NoteRasterCtx<'_>, track: usize, note: &NoteEvent) {
    let Some((x0, x1, y0, y1)) = ctx.layout.note_rect(
        note.key,
        note.start_tick,
        note.end_tick,
        ctx.zoom_x,
        ctx.scroll_x,
    ) else {
        return;
    };
    let width = ctx.layout.width() as i32;
    let x0 = x0.clamp(0, width);
    let x1 = x1.clamp(0, width);
    let y0 = y0.max(ctx.row_min as i32);
    let y1 = y1.min(ctx.row_max as i32);
    if x1 <= x0 || y1 <= y0 {
        return;
    }
    let color = ctx.style.color_argb(track);
    let width = ctx.layout.width() as usize;
    for y in y0..y1 {
        if let Some(row) = frame.get_mut(y as usize * width..(y as usize + 1) * width) {
            fill_row(row, x0, x1, color, ctx.simd);
        }
    }
}

/// 清空行带（内部帧）。
pub(crate) fn clear_rows(frame: &mut [u32], layout: &KeyLayout, row_min: u32, row_max: u32) {
    let width = layout.width() as usize;
    let height = layout.height() as usize;
    let row_min = (row_min as usize).min(height);
    let row_max = (row_max as usize).min(height);
    if width == 0 || row_max <= row_min || frame.len() != width.saturating_mul(height) {
        return;
    }
    let start = row_min * width;
    let end = row_max * width;
    if let Some(slice) = frame.get_mut(start..end) {
        slice.fill(0);
    }
}

/// 可见音符区整体向下平移 `dy` 像素（新内容从顶部进入），键盘行不动。
///
/// 仅处理 `0 < dy < note_rows`；其余情况由调用方走整帧重绘。
/// 只做内存移动，不清空顶部行：Exact 由调用方 `clear_rows` 清空，覆盖/热力
/// 两档会把顶部行整行重写（无效 tick 行由各自路径清零）。
pub(crate) fn shift_note_rows(frame: &mut [u32], layout: &KeyLayout, dy: u32) {
    let width = layout.width() as usize;
    let note_rows = (layout.note_rows() as usize).min(layout.height() as usize);
    let dy = dy as usize;
    if width == 0 || note_rows == 0 || dy == 0 || dy >= note_rows {
        return;
    }
    if frame.len() < width.saturating_mul(layout.height() as usize) {
        return;
    }
    let keep_rows = note_rows - dy;
    let move_px = keep_rows * width;
    let dst_start = dy * width;
    frame.copy_within(0..move_px, dst_start);
}
