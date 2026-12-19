//! 走带 cull 范围裁剪计划（UI 侧，纯逻辑可单测）。
//!
//! 与卷帘洋葱皮共用 `build_cull_plan_with_visible` 内核：文档每轨按 `start_tick`
//! 有序 + 视口 tick 窗口 + 每轨最长音长回看（+ 走带 1px 最小宽度的额外回看），
//! 产出每轨候选实例区间 `[lo, hi)` 随 `RenderParams` 下发，渲染线程按段表映射为
//! 全局区间并只在版本严格一致时启用（否则回退全量 cull）。
//!
//! 与洋葱皮唯一的区别是**可见轨集合**：走带按侧栏泳道顺序 `track_order` 与
//! 当前可见泳道 y 范围（含未静音）选取文档轨，而不是洋葱皮开关/范围语义。

use lumino_gfx::OnionCullPlan;
use lumino_midi_model::MidiDocument;

use super::onion_skin::{OnionCullCamera, OnionSkinState, build_cull_plan_with_visible};

/// 走带可见轨计算输入（全部为逻辑像素，与 `ArrangementNoteUniform` 同口径）。
pub(crate) struct ArrangementCullView<'a> {
    /// 侧栏音轨顺序（元素 = 文档音轨 id，索引 = 泳道序号）
    pub track_order: &'a [usize],
    /// 各泳道可见性（与 `track_order` 对齐，`false` = 静音不绘制）
    pub track_visible: &'a [bool],
    /// 垂直滚动（像素）
    pub scroll_y: f32,
    /// 垂直缩放倍率
    pub zoom_y: f32,
    /// 每轨基准高度（像素）
    pub track_height: f32,
    /// 画布 y 偏移（像素）
    pub canvas_offset_y: f32,
    /// 逻辑视口高度（= `ArrangementNoteUniform::viewport_size.y`）
    pub viewport_height: f32,
    /// 音符条高度（= `ARRANGEMENT_NOTE_HEIGHT`）
    pub note_height: f32,
}

/// 计算走带当前可见的文档轨集合（`Vec<bool>` 按文档轨 id 索引）。
///
/// 逐泳道用与 `arrangement_cull.wgsl` / `arrangement_note.wgsl` 逐字同源的 y 公式
/// 判定是否与视口相交；越界/退化输入返回 `None`（调用方禁用裁剪，保守回退全量）。
///
/// 未出现在 `track_order` 的文档轨与渲染侧 `lane_index` 初始化一致（默认泳道 0）。
pub(crate) fn arrangement_visible_doc_tracks(
    view: &ArrangementCullView<'_>,
    doc_track_count: usize,
) -> Option<Vec<bool>> {
    let lane_height = view.track_height * view.zoom_y;
    if !lane_height.is_finite()
        || lane_height <= 0.0
        || !view.scroll_y.is_finite()
        || !view.canvas_offset_y.is_finite()
        || !view.viewport_height.is_finite()
        || view.viewport_height <= 0.0
        || !view.note_height.is_finite()
        || view.note_height <= 0.0
    {
        return None;
    }

    let key_h = lane_height / 128.0;
    let half_h = (view.note_height * 0.5).max(0.5);
    // 1px 容差吸收 f32 边界舍入（保守多含泳道，绝不漏音）
    const EDGE_MARGIN: f32 = 1.0;
    let lane_visible = |lane: usize| -> bool {
        let lane_top = lane as f32 * lane_height - view.scroll_y + view.canvas_offset_y;
        // 泳道内 note_y 范围：key=127 最小中心 = lane_top + 0.5*key_h；
        // key=0 最大中心 = lane_top + lane_height - 0.5*key_h。
        let top_min = lane_top + 0.5 * key_h - half_h;
        let bottom_max = lane_top + lane_height - 0.5 * key_h + half_h;
        bottom_max >= -EDGE_MARGIN && top_min <= view.viewport_height + EDGE_MARGIN
    };

    let max_doc = view.track_order.iter().copied().max().unwrap_or(0);
    let len = doc_track_count.max(max_doc.saturating_add(1)).max(1);
    // 渲染侧 `lane_index` 以 0.0 初始化：未列出的文档轨默认泳道 0。
    let lane0_visible = lane_visible(0);
    let mut visible = vec![lane0_visible; len];
    for (lane, &doc) in view.track_order.iter().enumerate() {
        if doc >= len {
            continue;
        }
        let lane_ok = view.track_visible.get(lane).copied().unwrap_or(true) && lane_visible(lane);
        visible[doc] = lane_ok;
    }
    Some(visible)
}

/// 计算本帧走带 cull 裁剪计划；返回默认禁用计划表示保守回退全量 cull。
pub(crate) fn build_arrangement_cull_plan(
    state: &mut OnionSkinState,
    document: Option<&MidiDocument>,
    camera: &OnionCullCamera,
    view: &ArrangementCullView<'_>,
    data_seq: u64,
) -> OnionCullPlan {
    let Some(doc) = document else {
        return OnionCullPlan::default();
    };
    let Some(visible) = arrangement_visible_doc_tracks(view, doc.track_count()) else {
        return OnionCullPlan::default();
    };
    // 走带 shader 宽度取 `max(length * zoom_x, 1px)`：视口左界外侧 1px 内的
    // 短音符仍可能可见，回看量多给 1px 对应的 tick 数。
    let extra_lookback = if camera.zoom.0.is_finite() && camera.zoom.0 > 0.0 {
        1.0 / f64::from(camera.zoom.0)
    } else {
        0.0
    };
    build_cull_plan_with_visible(
        state,
        Some(doc),
        camera,
        data_seq,
        extra_lookback,
        |track| visible.get(track).copied().unwrap_or(false),
    )
}

#[cfg(test)]
#[path = "arrangement_cull_plan/tests.rs"]
mod tests;
