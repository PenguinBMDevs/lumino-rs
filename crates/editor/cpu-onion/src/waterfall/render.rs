//! Exact 逐音符光栅：全部音轨按绘制顺序覆盖（无边框/无抗锯齿/不透明）。
//!
//! 绘制顺序与 `build_track_note_instances` 的实例缓冲一致：轨下标升序；轨内按
//! `start_tick` 升序（同 tick 按文档源顺序，长音符与窗口音符合并时用源索引裁决）。
//! 每行像素只取决于该行的 tick / 键列与文档内容，因此「竖直升序平移 + 顶部窄条」
//! 与整帧重绘逐像素一致。

use lumino_midi_model::{ChunkedList, MidiDocument, NoteEvent};

use super::{geometry::KeyLayout, style::WaterfallStyle};
use crate::{
    index::{LOOKBACK_TICKS, TrackIndex},
    simd::{SimdLevel, fill_row},
};

/// 一条候选音符及其轨内绘制顺序（start_tick + 源索引）。
struct OrderedNote {
    start: u32,
    order: usize,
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

/// 单轨绘制上下文（像素参数 + 音符查询范围）。
struct TrackDrawCtx<'a> {
    raster: NoteRasterCtx<'a>,
    index: &'a TrackIndex,
    tick_lo: u32,
    tick_hi: u32,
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
    let track_ctx = TrackDrawCtx {
        raster: NoteRasterCtx {
            layout,
            style,
            zoom_x,
            scroll_x,
            row_min,
            row_max,
            simd,
        },
        index,
        tick_lo,
        tick_hi,
    };
    let track_count = document.notes.len();
    let mut candidates = Vec::new();
    let occupancy = crate::profiling::tracy_zone!("cpu_onion.waterfall.exact_occupancy", {
        index.occupancy_candidates(tick_lo, tick_hi, &mut candidates)
    });
    let mut ordered: Vec<OrderedNote> = Vec::new();
    let mut drawn_tracks = 0usize;
    let mut drawn_notes = 0usize;
    let mut draw_track = |track: usize| {
        if track >= track_count {
            return;
        }
        let notes = document.track_notes(track);
        if notes.is_empty() {
            return;
        }
        drawn_tracks += 1;
        drawn_notes += draw_track_notes(frame, &track_ctx, track, notes, &mut ordered);
    };
    if occupancy.is_some() {
        for &track in &candidates {
            draw_track(track as usize);
        }
    } else {
        for track in 0..track_count {
            draw_track(track);
        }
    }
    crate::profiling::tracy_plot!(
        "cpu_onion.waterfall.exact_occupancy",
        if occupancy.is_some() { 1.0 } else { 0.0 }
    );
    crate::profiling::tracy_plot!("cpu_onion.waterfall.exact_tracks", drawn_tracks as f64);
    crate::profiling::tracy_plot!("cpu_onion.waterfall.exact_notes", drawn_notes as f64);
}

/// 绘制单条候选轨在当前行带内的音符；返回处理（绘制调用）的音符数。
fn draw_track_notes(
    frame: &mut [u32],
    ctx: &TrackDrawCtx<'_>,
    track: usize,
    notes: &ChunkedList<NoteEvent>,
    ordered: &mut Vec<OrderedNote>,
) -> usize {
    crate::profiling::tracy_span!("cpu_onion.waterfall.track");
    let (lo, hi) = notes.window_range(ctx.tick_lo, ctx.tick_hi.saturating_add(1), LOOKBACK_TICKS);
    let long_notes = ctx.index.long_notes(track);
    let mut drawn_notes = 0usize;
    if long_notes.is_empty() {
        // 常见路径：无长音符时窗口迭代本身即按 (start_tick, 源顺序) 有序，无需排序。
        for (_, note) in notes.iter_window(lo, hi) {
            if note.end_tick < ctx.tick_lo {
                continue;
            }
            draw_note_pixels(frame, &ctx.raster, track, note);
            drawn_notes += 1;
        }
        return drawn_notes;
    }

    ordered.clear();
    for (source_idx, note) in notes.iter_window(lo, hi) {
        if note.end_tick < ctx.tick_lo {
            continue;
        }
        ordered.push(OrderedNote {
            start: note.start_tick,
            order: source_idx,
            note: *note,
        });
    }
    drawn_notes += ordered.len();
    for note in long_notes {
        if note.start_tick > ctx.tick_hi {
            break;
        }
        if note.end_tick < ctx.tick_lo {
            continue;
        }
        ordered.push(OrderedNote {
            start: note.start_tick,
            order: source_index_of(notes, note),
            note: *note,
        });
        drawn_notes += 1;
    }
    ordered.sort_unstable_by_key(|item| (item.start, item.order));
    for item in ordered.iter() {
        draw_note_pixels(frame, &ctx.raster, track, &item.note);
    }
    drawn_notes
}

/// 长音符在轨道 `ChunkedList` 中的源顺序（同 tick 组内按字段匹配；重复同值取首个，
/// 绘制像素相同，顺序无影响）。
fn source_index_of(notes: &ChunkedList<NoteEvent>, note: &NoteEvent) -> usize {
    let first = notes.partition_point(note.start_tick);
    let end = notes.partition_point(note.start_tick.saturating_add(1));
    for (idx, candidate) in notes.iter_window(first, end) {
        if candidate == note {
            return idx;
        }
    }
    first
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
