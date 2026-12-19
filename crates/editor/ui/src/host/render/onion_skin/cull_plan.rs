//! 洋葱皮 cull 范围裁剪计划（UI 侧，纯逻辑可单测）。
//!
//! 背景：GPU 全上传洋葱皮每帧对整份常驻缓冲做 compute cull（`cull*.wgsl`），
//! 放大编辑时可见音符占比极低却扫描全部实例。本模块按以下依据缩窄扫描范围：
//!
//! 1. 文档每轨按 `start_tick` 有序 + 视口 tick 窗口 + 每轨最长音长回看；
//! 2. 与 shader `track_visible` 同口径的可见音轨集合。
//!
//! 产出的每轨候选实例区间 `[lo, hi)` 随 `RenderParams` 下发；渲染线程只在
//! 数据版本严格一致时按区间分发 cull，其余情况保守回退全量 cull。

use lumino_gfx::{OnionCullPlan, OnionTrackCullRange};
use lumino_midi_model::{ChunkedList, MidiDocument, NoteEvent};

use super::OnionSkinState;

/// 视口相机输入（与 `CameraUniform` 同源公式；字段为逻辑像素/tick）。
pub(crate) struct OnionCullCamera {
    /// 滚动偏移 `[x, y]`
    pub scroll: (f32, f32),
    /// 缩放 `[x, y]`（tick/pixel 或 pixel/tick 语义与渲染相机一致）
    pub zoom: (f32, f32),
    /// 逻辑视口宽高（shader `camera.viewport_size`）
    pub viewport_size: (f32, f32),
    /// 画布偏移
    pub canvas_offset: (f32, f32),
    /// 画布尺寸（纵向头部对齐键盘顶部用）
    pub canvas_size: (f32, f32),
    /// 键盘区宽度
    pub keyboard_width: f32,
    /// 纵向卷帘（tick 轴为 y）
    pub vertical: bool,
}

/// 可见音轨集合输入（与 UI 下发 `SetViewState` 同源）。
pub(crate) struct OnionCullVisibility<'a> {
    /// 当前主音轨（0 基文档轨索引）
    pub current_track: usize,
    /// 静音音轨 id 集合
    pub muted_tracks: &'a [usize],
    /// 洋葱皮全局开关
    pub onion_visible: bool,
    /// 洋葱皮显示范围（`(first, last)` track_enc 闭区间）
    pub onion_range: (u32, u32),
}

/// 音符 f32 长度 → 文档 tick 上界（`Note` 与 `NoteEvent` 换算可能 ±1 tick 舍入）。
pub(crate) fn note_length_upper(length: f32) -> u32 {
    if !length.is_finite() || length <= 0.0 {
        return 2;
    }
    // ceil + 相对余量（吸收 f32 大数舍入）+ 固定 2 tick（起点/终点两次取整）。
    let ticks = length.ceil();
    let upper = ticks + (ticks * 1.0e-5).ceil() + 2.0;
    upper.min(u32::MAX as f32) as u32
}

/// 由相机反解「可能与视口相交」的 tick 区间 `(tick_lo, tick_hi)`。
///
/// 与 shader 判据同源（横向 `screen_min_x <= viewport.x && screen_max_x >= 0`；
/// 纵向 `screen_bottom >= 0 && screen_top <= viewport.y`）：
/// 可见音符必须满足 `start_tick <= tick_hi && start_tick + length >= tick_lo`。
/// 相机退化（zoom ≤ 0、视口非正、非有限）返回 `None`（调用方禁用裁剪）。
fn visible_tick_bounds(camera: &OnionCullCamera) -> Option<(f64, f64)> {
    let zoom_x = f64::from(camera.zoom.0);
    let viewport_w = f64::from(camera.viewport_size.0);
    let viewport_h = f64::from(camera.viewport_size.1);
    if !zoom_x.is_finite()
        || !viewport_w.is_finite()
        || !viewport_h.is_finite()
        || zoom_x <= 0.0
        || viewport_w <= 0.0
        || viewport_h <= 0.0
    {
        return None;
    }
    let scroll_x = f64::from(camera.scroll.0);
    let canvas_off_x = f64::from(camera.canvas_offset.0);
    let canvas_off_y = f64::from(camera.canvas_offset.1);
    let keyboard_w = f64::from(camera.keyboard_width);
    if !scroll_x.is_finite()
        || !canvas_off_x.is_finite()
        || !canvas_off_y.is_finite()
        || !keyboard_w.is_finite()
    {
        return None;
    }
    let (tick_lo, tick_hi) = if camera.vertical {
        let canvas_h = f64::from(camera.canvas_size.1);
        if !canvas_h.is_finite() {
            return None;
        }
        let grid_bottom = canvas_off_y + canvas_h - keyboard_w;
        let axis = grid_bottom + scroll_x;
        ((axis - viewport_h) / zoom_x, axis / zoom_x)
    } else {
        // screen_min_x = tick*zoom_x - scroll_x + keyboard_width + canvas_offset.x
        let origin = scroll_x - keyboard_w - canvas_off_x;
        (origin / zoom_x, (viewport_w + origin) / zoom_x)
    };
    if tick_lo.is_finite() && tick_hi.is_finite() {
        Some((tick_lo, tick_hi))
    } else {
        None
    }
}

/// f32 边界向外扩展量（tick）：覆盖 shader/相机 f32 运算舍入（相对 1e-5 足够宽松）。
fn tick_margin(tick_lo: f64, tick_hi: f64) -> f64 {
    let span = tick_lo.abs().max(tick_hi.abs());
    span * 1.0e-5 + 8.0
}

/// 计算本帧洋葱皮 cull 裁剪计划。
///
/// 返回 `OnionCullPlan { enabled: false, .. }` 表示不裁剪（旧全量 cull）：
/// 无文档、相机退化、轨道区间映射异常、或数据版本不允许时都保守回退。
pub(crate) fn build_onion_cull_plan(
    state: &mut OnionSkinState,
    document: Option<&MidiDocument>,
    camera: &OnionCullCamera,
    view: &OnionCullVisibility<'_>,
    data_seq: u64,
) -> OnionCullPlan {
    let Some(doc) = document else {
        return OnionCullPlan::default();
    };
    // 可见音轨集合（与 cull shader `track_visible` 同口径）：
    // 主轨恒可见（静音也显示）；洋葱皮轨需开关+范围命中且未静音。
    let current_enc = u32::try_from(view.current_track)
        .ok()
        .and_then(|v| v.checked_add(1));
    let muted: std::collections::HashSet<usize> = view.muted_tracks.iter().copied().collect();

    build_cull_plan_with_visible(state, Some(doc), camera, data_seq, 0.0, |track| {
        let enc = track as u32 + 1;
        let is_main = current_enc == Some(enc);
        let in_onion = view.onion_visible
            && enc >= view.onion_range.0
            && enc <= view.onion_range.1
            && !muted.contains(&track);
        is_main || in_onion
    })
}

/// 按调用方给定的可见音轨谓词计算 cull 裁剪计划（洋葱皮 / 走带共用内核）。
///
/// `extra_lookback_ticks` 为视口左侧额外回看量（走带 shader 有 1px 最小宽度，
/// 需回看 `1 / zoom_x` tick；洋葱皮传 0.0）。无文档 / 相机退化 / 轨道数或索引
/// 溢出时返回默认禁用计划（保守回退全量 cull）。
pub(crate) fn build_cull_plan_with_visible(
    state: &mut OnionSkinState,
    document: Option<&MidiDocument>,
    camera: &OnionCullCamera,
    data_seq: u64,
    extra_lookback_ticks: f64,
    is_visible_track: impl Fn(usize) -> bool,
) -> OnionCullPlan {
    let Some(doc) = document else {
        return OnionCullPlan::default();
    };
    // track_id 编码为 track+1（u32）：轨道数超过上限时整帧回退全量。
    if doc.track_count() > (u32::MAX as usize).saturating_sub(1) {
        return OnionCullPlan::default();
    }
    let Some((tick_lo, tick_hi)) = visible_tick_bounds(camera) else {
        return OnionCullPlan::default();
    };
    let margin = tick_margin(tick_lo, tick_hi);

    let mut tracks: Vec<OnionTrackCullRange> = Vec::new();
    for track in 0..doc.track_count() {
        if !is_visible_track(track) {
            continue;
        }
        let notes = doc.track_notes(track);
        let len = notes.len();
        if len == 0 {
            continue;
        }
        // 最长音长回看：音符按 start_tick 排序，早于视口左界的跨入音符起点
        // 最远是 tick_lo - max_len；只增上界（保守）保证不漏长音。
        let max_len = state.track_max_len(track, notes);
        let lookback = f64::from(max_len) + 2.0 + margin + extra_lookback_ticks.max(0.0);
        let hi_limit = tick_hi + margin;
        if hi_limit < 0.0 {
            // 视口整体位于 tick 0 左侧：没有任何 start_tick ≥ 0 的候选。
            continue;
        }
        let lo_idx = lower_index(notes, tick_lo - lookback);
        let hi_idx = upper_index(notes, hi_limit, len);
        if hi_idx <= lo_idx {
            continue;
        }
        let (Ok(lo), Ok(hi)) = (u32::try_from(lo_idx), u32::try_from(hi_idx)) else {
            return OnionCullPlan::default();
        };
        tracks.push(OnionTrackCullRange {
            track_id: track as u32,
            lo,
            hi,
        });
    }

    OnionCullPlan {
        data_seq,
        enabled: true,
        tracks,
    }
}

/// 首个 `start_tick >= threshold` 的音符索引（threshold 过低/过高收敛到端点）。
fn lower_index(notes: &ChunkedList<NoteEvent>, threshold: f64) -> usize {
    if threshold <= 0.0 {
        return 0;
    }
    if threshold >= f64::from(u32::MAX) {
        return notes.len();
    }
    notes.partition_point(threshold.floor() as u32)
}

/// 首个 `start_tick > hi_limit` 的音符索引（即 `start_tick <= hi_limit` 的右界）。
fn upper_index(notes: &ChunkedList<NoteEvent>, hi_limit: f64, len: usize) -> usize {
    if hi_limit >= f64::from(u32::MAX) - 1.0 {
        return len;
    }
    let exclusive = (hi_limit.floor() as u64).saturating_add(1);
    if exclusive > u64::from(u32::MAX) {
        return len;
    }
    notes.partition_point(exclusive as u32).min(len)
}

#[cfg(test)]
#[path = "cull_plan/tests.rs"]
mod tests;
