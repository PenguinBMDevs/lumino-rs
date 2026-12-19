//! 每帧 GPU 音符层渲染计划（卷帘洋葱皮 cull / 走带 cull + LOD）构建。
//!
//! 从 `runner/params.rs` 拆出（守住单文件 ≤600 行）：两套计划都依赖 UI 侧
//! `WgpuRenderThread` 的数据发送序号做版本栅栏，通道不干净 / ghost 拖动时
//! 返回默认禁用计划，渲染线程保守回退全量 cull / 精确渲染。

use crate::host::Host;
use crate::host::render::arrangement_cull_plan::{
    ArrangementCullView, build_arrangement_note_plan,
};
use crate::host::render::data::RenderData;
use crate::host::render::onion_skin::{
    OnionCullCamera, OnionCullVisibility, build_onion_cull_plan, onion_track_range,
};
use lumino_core::storage::config::OnionSkinBackend;
use lumino_gfx::{ArrangementNotePlan, OnionCullPlan};

use super::CanvasRect;

/// 构建本帧洋葱皮 cull 裁剪计划（`RenderParams.onion.cull_plan`）。
///
/// 仅在以下条件都满足时启用：
/// - 非走带模式、渲染线程存在且洋葱皮发送通道干净（无失败分叉）；
/// - 非 ghost 拖动（拖动期间主轨 GPU 位置是临时值，与文档索引不一致）；
/// - 相机可反解出有效 tick 窗口（由纯函数 `build_onion_cull_plan` 决定）。
///
/// `data_seq` 取 UI 侧成功发送计数快照；渲染线程只在已消费计数相等时采纳。
pub(super) fn build_onion_cull_plan_for_frame(
    root: &mut Host,
    data: &RenderData,
    view: &CanvasRect,
    vertical: bool,
    is_arrangement_mode: bool,
) -> OnionCullPlan {
    if is_arrangement_mode {
        return OnionCullPlan::default();
    }
    let Some(thread) = root.render_ctx.wgpu_render_thread.as_ref() else {
        return OnionCullPlan::default();
    };
    let data_seq = thread.onion_mutation_seq();
    if thread.onion_stream_unclean() {
        return OnionCullPlan::default();
    }
    if root.root.editor.has_active_ghost_delta_state() {
        return OnionCullPlan::default();
    }
    let onion_visible = root.onion_skin_visible();
    let onion_mode = root.onion_skin_mode();
    // CPU 单轨后端：GPU 洋葱皮缓冲只驻留当前轨（其余轨由 CPU 叠加层绘制），
    // 计划只列当前轨，避免为空缺轨做文档扫描/下发无效区间。
    let gpu_onion_visible = onion_visible && root.onion_skin_backend != OnionSkinBackend::Cpu;
    let data_ref = &root.root.editor.editor_state.data;
    let track_count = data_ref
        .document
        .as_ref()
        .map(|doc| doc.track_count())
        .unwrap_or(0);
    let current_track = data_ref.current_track;
    let onion_range = onion_track_range(onion_mode, current_track, track_count, onion_visible);
    let muted_tracks: Vec<usize> = root
        .root
        .sidebar
        .tracks
        .iter()
        .filter(|t| t.is_muted)
        .map(|t| t.id)
        .collect();
    let camera = OnionCullCamera {
        scroll: data.scroll,
        zoom: data.zoom,
        viewport_size: (data.viewport_size.width, data.viewport_size.height),
        canvas_offset: view.canvas_offset,
        canvas_size: view.canvas_size,
        keyboard_width: view.keyboard_width,
        vertical,
    };
    let visibility = OnionCullVisibility {
        current_track,
        muted_tracks: &muted_tracks,
        onion_visible: gpu_onion_visible,
        onion_range,
    };
    let document = root.root.editor.editor_state.data.document.as_ref();
    let state = &mut root.render_ctx.onion_skin_state;
    build_onion_cull_plan(state, document, &camera, &visibility, data_seq)
}

/// 构建本帧走带渲染计划（`RenderParams.arrangement.note_plan`：cull + 可选 LOD）。
///
/// 启用条件与卷帘同源：渲染线程存在、洋葱皮发送通道干净（版本栅栏有效）、
/// 非 ghost 拖动；否则返回默认禁用计划（渲染侧回退全量 cull / 精确渲染）。
///
/// 相机按走带公式构造（`keyboard_width = 0`，画布偏移取走带 canvas）；
/// 可见轨集合由 [`ArrangementCullView`] 按`可见泳道 y 范围 × 未静音`计算。
pub(super) fn build_arrangement_note_plan_for_frame(
    root: &mut Host,
    data: &RenderData,
    view: &CanvasRect,
    is_arrangement_mode: bool,
) -> ArrangementNotePlan {
    if !is_arrangement_mode {
        root.render_ctx
            .onion_skin_state
            .update_arrangement_lod_gate(false, false);
        return ArrangementNotePlan::default();
    }
    let Some((data_seq, unclean)) = root
        .render_ctx
        .wgpu_render_thread
        .as_ref()
        .map(|thread| (thread.onion_mutation_seq(), thread.onion_stream_unclean()))
    else {
        root.render_ctx
            .onion_skin_state
            .update_arrangement_lod_gate(false, false);
        return ArrangementNotePlan::default();
    };
    if unclean || root.root.editor.has_active_ghost_delta_state() {
        root.render_ctx
            .onion_skin_state
            .update_arrangement_lod_gate(false, false);
        return ArrangementNotePlan::default();
    }

    let (scroll_y, zoom_y, track_height) = {
        let av = &root.root.arrangement_view.viewport;
        (av.scroll_y, av.zoom_y, av.track_height)
    };
    let arr_view = ArrangementCullView {
        track_order: &data.arrangement_track_order,
        track_visible: &data.arrangement_track_visible,
        scroll_y,
        zoom_y,
        track_height,
        canvas_offset_y: view.canvas_offset.1,
        canvas_width: view.canvas_size.0,
        viewport_height: data.viewport_size.height,
        note_height: lumino_gfx::ARRANGEMENT_NOTE_HEIGHT,
    };
    let camera = OnionCullCamera {
        scroll: (data.scroll.0, data.scroll.1),
        zoom: (data.zoom.0, data.zoom.1),
        viewport_size: (data.viewport_size.width, data.viewport_size.height),
        canvas_offset: view.canvas_offset,
        canvas_size: view.canvas_size,
        keyboard_width: 0.0,
        vertical: false,
    };
    let document = root.root.editor.editor_state.data.document.as_ref();
    let state = &mut root.render_ctx.onion_skin_state;
    build_arrangement_note_plan(state, document, &camera, &arr_view, data_seq)
}
