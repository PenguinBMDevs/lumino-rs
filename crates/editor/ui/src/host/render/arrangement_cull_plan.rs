//! 走带 cull 范围裁剪计划（UI 侧，纯逻辑可单测）。
//!
//! 与卷帘洋葱皮共用 `build_cull_plan_with_visible` 内核：文档每轨按 `start_tick`
//! 有序 + 视口 tick 窗口 + 每轨最长音长回看（+ 走带 1px 最小宽度的额外回看），
//! 产出每轨候选实例区间 `[lo, hi)` 随 `RenderParams` 下发，渲染线程按段表映射为
//! 全局区间并只在版本严格一致时启用（否则回退全量 cull）。
//!
//! 与洋葱皮唯一的区别是**可见轨集合**：走带按侧栏泳道顺序 `track_order` 与
//! 当前可见泳道 y 范围（含未静音）选取文档轨，而不是洋葱皮开关/范围语义。

use lumino_gfx::{ArrangementLodPlan, ArrangementNotePlan, OnionCullPlan};
use lumino_midi_model::MidiDocument;

use super::onion_skin::{OnionCullCamera, OnionSkinState, build_cull_plan_with_visible};

/// 走带概览 LOD 屏幕列宽（逻辑像素）。
pub(crate) const LOD_CELL_PX: f32 = 1.0;
/// LOD 进入门控：候选音符数下限（命中区间内的实例总数）。
///
/// 基准实测：8M 轨道量级（~56 万候选）时 LOD 整帧 0.77ms vs 精确 1.64ms（2.1×），
/// 2M 档（14 万候选）只有 1.08× 且模式切换无意义，故进入阈值取 50 万。
pub(crate) const LOD_ENTER_CANDIDATES: u64 = 500_000;
/// LOD 退出门控：候选音符数下限（迟滞）。
pub(crate) const LOD_STAY_CANDIDATES: u64 = 300_000;
/// LOD 进入门控：候选数相对 cell 网格的覆盖倍数（`candidate_count / cells`）。
///
/// LOD 固定成本包含绘制 `lane_count × columns` 个 dense cell；候选数不足以
/// 覆盖 cell 网格时精确逐音符绘制更便宜（基准：16M zoomed2% 候选 32 万、
/// cells 4 万，LOD 0.94× 略慢；8M overview 候选 56 万 / cells 4 万 = 14×，
/// LOD 1.64×）。进入倍数取 8。
pub(crate) const LOD_ENTER_OVER_CELLS: u64 = 8;
/// LOD 退出门控：候选数相对 cell 网格的覆盖倍数（迟滞）。
pub(crate) const LOD_STAY_OVER_CELLS: u64 = 5;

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
    /// 画布宽度（逻辑像素；LOD 列网格宽度）
    pub canvas_width: f32,
    /// 逻辑视口高度（= `ArrangementNoteUniform::viewport_size.y`）
    pub viewport_height: f32,
    /// 音符条高度（= `ARRANGEMENT_NOTE_HEIGHT`）
    pub note_height: f32,
}

/// 泳道可见性几何（与 shader 同源的 y 公式）。
struct LaneGeometry {
    lane_height: f32,
    key_h: f32,
    half_h: f32,
    scroll_y: f32,
    canvas_offset_y: f32,
    viewport_height: f32,
}

impl LaneGeometry {
    fn from_view(view: &ArrangementCullView<'_>) -> Option<Self> {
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
        Some(Self {
            lane_height,
            key_h: lane_height / 128.0,
            half_h: (view.note_height * 0.5).max(0.5),
            scroll_y: view.scroll_y,
            canvas_offset_y: view.canvas_offset_y,
            viewport_height: view.viewport_height,
        })
    }

    fn lane_visible(&self, lane: usize) -> bool {
        // 1px 容差吸收 f32 边界舍入（保守多含泳道，绝不漏音）
        const EDGE_MARGIN: f32 = 1.0;
        let lane_top = lane as f32 * self.lane_height - self.scroll_y + self.canvas_offset_y;
        // 泳道内 note_y 范围：key=127 最小中心 = lane_top + 0.5*key_h；
        // key=0 最大中心 = lane_top + lane_height - 0.5*key_h。
        let top_min = lane_top + 0.5 * self.key_h - self.half_h;
        let bottom_max = lane_top + self.lane_height - 0.5 * self.key_h + self.half_h;
        bottom_max >= -EDGE_MARGIN && top_min <= self.viewport_height + EDGE_MARGIN
    }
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
    let geo = LaneGeometry::from_view(view)?;
    let max_doc = view.track_order.iter().copied().max().unwrap_or(0);
    let len = doc_track_count.max(max_doc.saturating_add(1)).max(1);
    // 渲染侧 `lane_index` 以 0.0 初始化：未列出的文档轨默认泳道 0。
    let lane0_visible = geo.lane_visible(0);
    let mut visible = vec![lane0_visible; len];
    for (lane, &doc) in view.track_order.iter().enumerate() {
        if doc >= len {
            continue;
        }
        let lane_ok =
            view.track_visible.get(lane).copied().unwrap_or(true) && geo.lane_visible(lane);
        visible[doc] = lane_ok;
    }
    Some(visible)
}

/// 计算可见泳道段 `(first_lane, lane_count)`（连续）；无可见泳道时返回 `(0, 0)`，
/// 几何退化返回 `None`。泳道数 = `track_order.len()`（侧栏泳道总数）。
pub(crate) fn arrangement_visible_lane_span(
    view: &ArrangementCullView<'_>,
    lane_total: usize,
) -> Option<(u32, u32)> {
    let geo = LaneGeometry::from_view(view)?;
    let mut first: Option<usize> = None;
    let mut last = 0usize;
    for lane in 0..lane_total {
        if geo.lane_visible(lane) {
            if first.is_none() {
                first = Some(lane);
            }
            last = lane;
        }
    }
    match first {
        Some(f) => Some((f as u32, (last - f + 1) as u32)),
        None => Some((0, 0)),
    }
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

/// LOD 门控阈值（进入 / 保持成对，迟滞防止阈值附近抖动）。
#[derive(Clone, Copy, Debug)]
pub(crate) struct LodGateThresholds {
    pub enter_candidates: u64,
    pub stay_candidates: u64,
    pub enter_over_cells: u64,
    pub stay_over_cells: u64,
}

impl Default for LodGateThresholds {
    fn default() -> Self {
        Self {
            enter_candidates: LOD_ENTER_CANDIDATES,
            stay_candidates: LOD_STAY_CANDIDATES,
            enter_over_cells: LOD_ENTER_OVER_CELLS,
            stay_over_cells: LOD_STAY_OVER_CELLS,
        }
    }
}

/// LOD 门控原始条件：返回 `(enter, stay)`（迟滞由 `OnionSkinState` 维护）。
///
/// 只看候选音符量相对两个成本项：
/// - 绝对候选数（精确逐音符绘制成本，阈值 50 万/30 万）；
/// - 相对 cell 网格覆盖倍数（LOD dense cell 绘制固定成本，8×/5×）。
///
/// 不使用 16 分音符屏宽代理：黑乐谱 PPQ 常为 960/1920/3840，音符远短于 16 分，
/// 且走带最小 zoom_x=0.01 时 `zoom_x*ppq/4` 恒大于 2px，会把真实全景全部挡掉。
#[cfg(test)]
pub(crate) fn lod_gate_conditions(
    candidate_count: u64,
    cells: u64,
    eligible: bool,
) -> (bool, bool) {
    lod_gate_conditions_with(
        candidate_count,
        cells,
        eligible,
        &LodGateThresholds::default(),
    )
}

fn lod_gate_conditions_with(
    candidate_count: u64,
    cells: u64,
    eligible: bool,
    gate: &LodGateThresholds,
) -> (bool, bool) {
    if !eligible || candidate_count == 0 || cells == 0 {
        return (false, false);
    }
    let enter = candidate_count >= gate.enter_candidates
        && candidate_count >= cells.saturating_mul(gate.enter_over_cells);
    let stay = candidate_count >= gate.stay_candidates
        && candidate_count >= cells.saturating_mul(gate.stay_over_cells);
    (enter, stay)
}

/// 文档轨调色板色（打包为 `r<<16 | g<<8 | b`，与 `NoteInstance.key_color` 高 24 位同编码）。
fn pack_track_color_rgb(doc_track: usize) -> u32 {
    let c = lumino_extras::palette::current_track_color_f32(doc_track);
    let r = (c[0].clamp(0.0, 1.0) * 255.0) as u32;
    let g = (c[1].clamp(0.0, 1.0) * 255.0) as u32;
    let b = (c[2].clamp(0.0, 1.0) * 255.0) as u32;
    (r << 16) | (g << 8) | b
}

/// 计算本帧走带渲染计划（cull 区间裁剪 + 概览 LOD 门控/数据）。
///
/// 门控按候选音符量（绝对量 + 相对 cell 网格覆盖倍数）；不再用 16 分音符屏宽
/// 代理（高 PPQ 黑乐谱在走带最小缩放下恒超过 2px，会把真实全景全部挡掉）。
/// 任何不确定条件（无文档 / 计划禁用 / 轨道色映射不全 / 无可见泳道 / 退化几何）
/// 均关闭 LOD 并走精确渲染路径（cull 计划仍按原逻辑工作）。
pub(crate) fn build_arrangement_note_plan(
    state: &mut OnionSkinState,
    document: Option<&MidiDocument>,
    camera: &OnionCullCamera,
    view: &ArrangementCullView<'_>,
    data_seq: u64,
) -> ArrangementNotePlan {
    build_arrangement_note_plan_with_gate(
        state,
        document,
        camera,
        view,
        data_seq,
        &LodGateThresholds::default(),
    )
}

fn build_arrangement_note_plan_with_gate(
    state: &mut OnionSkinState,
    document: Option<&MidiDocument>,
    camera: &OnionCullCamera,
    view: &ArrangementCullView<'_>,
    data_seq: u64,
    gate: &LodGateThresholds,
) -> ArrangementNotePlan {
    let cull = build_arrangement_cull_plan(state, document, camera, view, data_seq);
    let Some(doc) = document else {
        state.update_arrangement_lod_gate(false, false);
        return ArrangementNotePlan { cull, lod: None };
    };
    let candidate_count: u64 = cull
        .tracks
        .iter()
        .map(|r| u64::from(r.hi.saturating_sub(r.lo)))
        .sum();
    let lane_span = arrangement_visible_lane_span(view, view.track_order.len());
    let columns = if view.canvas_width.is_finite() && view.canvas_width > 0.0 {
        (view.canvas_width / LOD_CELL_PX).ceil() as u32
    } else {
        0
    };
    let lane_count = lane_span.map_or(0, |(_, count)| count);
    let cells = u64::from(lane_count) * u64::from(columns);
    // 轨道色按 track_order 泳道取色：文档轨必须全部出现在 track_order 中，
    // 否则缺失轨默认泳道 0 但颜色会用错 —— 关闭 LOD 走精确逐音符固色路径。
    let mut present = vec![false; doc.track_count()];
    for &doc_id in view.track_order {
        if let Some(slot) = present.get_mut(doc_id) {
            *slot = true;
        }
    }
    let colors_ok = present.iter().all(|p| *p);
    let lanes_ok = lane_count > 0;
    let eligible = cull.enabled && columns > 0 && lanes_ok && colors_ok;
    let (enter, stay) = lod_gate_conditions_with(candidate_count, cells, eligible, gate);
    let active = state.update_arrangement_lod_gate(enter, stay);
    tracing::debug!(
        target: "lumino_ui::perf",
        candidate_count,
        cells,
        columns,
        lane_count,
        cull_enabled = cull.enabled,
        colors_ok,
        gate_enter = enter,
        gate_stay = stay,
        lod_active = active,
        zoom_x = camera.zoom.0,
        zoom_y = view.zoom_y,
        scroll_x = camera.scroll.0,
        data_seq,
        "arrangement_lod_gate"
    );
    let lod = if active {
        lane_span
            .filter(|(_, count)| *count > 0)
            .map(|(first_lane, lane_count)| {
                let lane_colors = (first_lane..first_lane + lane_count)
                    .map(|lane| {
                        view.track_order
                            .get(lane as usize)
                            .copied()
                            .map(pack_track_color_rgb)
                            .unwrap_or(0)
                    })
                    .collect();
                ArrangementLodPlan {
                    first_lane,
                    lane_count,
                    columns,
                    cell_px: LOD_CELL_PX,
                    lane_colors,
                }
            })
    } else {
        None
    };
    ArrangementNotePlan { cull, lod }
}

#[cfg(test)]
#[path = "arrangement_cull_plan/tests.rs"]
mod tests;
