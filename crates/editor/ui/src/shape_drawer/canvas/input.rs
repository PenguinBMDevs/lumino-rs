//! 抽屉画布的事件逻辑（与绘制后端无关）。
//!
//! egui 画布把输入事件归一化成「局部坐标 + 画布边界」后，调用这里的命中/草稿/拖动逻辑。坐标均为「画布局部坐标」（画布左上角为原点）。
//!
//! 文档与交互按 `&mut` 传入：调用方（`Root::apply_shape_canvas_action`）持有
//! 状态独占权，这里不再做 `Rc<RefCell<..>>` 的运行时借用。

use lumino_ui_core::geom::{Point, Rectangle};

use crate::shape_drawer::canvas::draw::{
    TOOLBAR_WIDTH, ToolbarAction, local_to_unit, toolbar_hit, unit_side, unit_to_local,
};
use crate::shape_drawer::doc::{
    AnchorDrag, AnchorPart, Draft, DrawerDoc, DrawerInteraction, DrawerTool,
};

use lumino_core::shape::{AnchorBend, StrokeKind};

/// 命中选中 stroke 的锚点 / 控制柄（屏幕像素容差）。
pub(crate) fn hit_anchor(
    doc: &DrawerDoc,
    local: Point,
    bounds: Rectangle,
    view: crate::shape_drawer::doc::DrawerView,
) -> Option<(usize, usize, AnchorPart)> {
    const TOLERANCE: f32 = 6.0;
    let mut best: Option<(f32, usize, usize, AnchorPart)> = None;
    for &stroke_index in &doc.selection {
        let Some(stroke) = doc.strokes.get(stroke_index) else {
            continue;
        };
        for (anchor_index, anchor) in stroke.anchors.iter().enumerate() {
            let pos = unit_to_local(anchor.pos, bounds, view);
            let distance = ((local.x - pos.x).powi(2) + (local.y - pos.y).powi(2)).sqrt();
            if distance <= TOLERANCE && best.is_none_or(|(current, ..)| distance < current) {
                best = Some((distance, stroke_index, anchor_index, AnchorPart::Pos));
            }
        }
    }
    if best.is_some() {
        return best.map(|(_, s, a, part)| (s, a, part));
    }
    for &stroke_index in &doc.selection {
        let Some(stroke) = doc.strokes.get(stroke_index) else {
            continue;
        };
        if stroke.kind != StrokeKind::Curve {
            continue;
        }
        for (anchor_index, anchor) in stroke.anchors.iter().enumerate() {
            if anchor.bend == AnchorBend::Corner {
                continue;
            }
            for part in [AnchorPart::In, AnchorPart::Out] {
                let handle = match part {
                    AnchorPart::In => anchor.in_handle_abs(),
                    AnchorPart::Out => anchor.out_handle_abs(),
                    AnchorPart::Pos => continue,
                };
                let pos = unit_to_local(handle, bounds, view);
                let distance = ((local.x - pos.x).powi(2) + (local.y - pos.y).powi(2)).sqrt();
                if distance <= TOLERANCE && best.is_none_or(|(current, ..)| distance < current) {
                    best = Some((distance, stroke_index, anchor_index, part));
                }
            }
        }
    }
    best.map(|(_, s, a, part)| (s, a, part))
}

/// 左键按下（`local` = 画布局部坐标；`bounds` = 画布矩形）。
pub(crate) fn press(
    doc: &mut DrawerDoc,
    interaction: &mut DrawerInteraction,
    bounds: Rectangle,
    local: Point,
) {
    if local.x < TOOLBAR_WIDTH {
        toolbar_press(doc, interaction, local);
        return;
    }
    let view = doc.view;
    let unit = local_to_unit(local, bounds, view);
    if doc.area_mode {
        let colour = doc.area_colour;
        doc.paint_area(unit.0, unit.1, colour);
        return;
    }
    let tool = doc.tool;
    if tool == DrawerTool::Select {
        let tolerance = 0.035 / view.zoom.max(0.25);
        let hit = hit_anchor(doc, local, bounds, view);
        if let Some((stroke, anchor, part)) = hit {
            doc.selected_anchor = Some((stroke, anchor));
            interaction.anchor_drag = Some(AnchorDrag {
                stroke,
                anchor,
                part,
                started: false,
            });
        } else {
            doc.select_at(unit, tolerance);
            interaction.anchor_drag = None;
        }
    } else if matches!(tool, DrawerTool::Curve | DrawerTool::Arc) {
        let committed = match interaction.draft.as_mut() {
            Some(draft) => draft.click(unit),
            None => {
                interaction.draft = Draft::begin(tool, unit);
                None
            }
        };
        if let Some(stroke) = committed {
            interaction.draft = None;
            doc.commit_draft(Some(stroke));
        }
    } else if let Some(draft) = Draft::begin(tool, unit) {
        interaction.draft = Some(draft);
    }
}

/// 指针移动。
pub(crate) fn moved(
    doc: &mut DrawerDoc,
    interaction: &mut DrawerInteraction,
    bounds: Rectangle,
    local: Point,
    shift: bool,
) {
    if let Some(mut drag) = interaction.anchor_drag {
        let view = doc.view;
        let unit = local_to_unit(local, bounds, view);
        let changed = doc.drag_anchor(&mut drag, unit, shift);
        interaction.anchor_drag = Some(drag);
        if changed {
            return;
        }
    }
    if let Some(draft) = interaction.draft.as_mut() {
        let view = doc.view;
        let unit = local_to_unit(local, bounds, view);
        draft.update_with_shift(unit, shift);
        return;
    }
    if let Some(start) = interaction.pan_start {
        let side = unit_side(bounds, doc.view);
        doc.view.pan.0 += (local.x - start.0) / side;
        doc.view.pan.1 += (local.y - start.1) / side;
        interaction.pan_start = Some((local.x, local.y));
    }
}

/// 中键按下（开始平移）。
pub(crate) fn middle_press(interaction: &mut DrawerInteraction, local: Point) {
    interaction.pan_start = Some((local.x, local.y));
}

/// 中键松开（结束平移）。
pub(crate) fn middle_release(interaction: &mut DrawerInteraction) {
    interaction.pan_start = None;
}

/// 左键松开（提交草稿）。
pub(crate) fn release(doc: &mut DrawerDoc, interaction: &mut DrawerInteraction) {
    if interaction.anchor_drag.take().is_some() {
        return;
    }
    if interaction
        .draft
        .as_ref()
        .is_some_and(Draft::is_multi_stage)
    {
        return;
    }
    if let Some(draft) = interaction.draft.take() {
        doc.commit_draft(draft.to_stroke());
    }
}

/// 滚轮缩放（`lines` = 行模式滚轮）。
pub(crate) fn scroll(doc: &mut DrawerDoc, lines: bool, up: bool) {
    let factor = if lines {
        if up { 1.1 } else { 1.0 / 1.1 }
    } else if up {
        1.05
    } else {
        1.0 / 1.05
    };
    doc.view.zoom_by(factor);
}

/// 工具栏点击（按命中结果分发）。
fn toolbar_press(doc: &mut DrawerDoc, interaction: &mut DrawerInteraction, local: Point) {
    let Some(action) = toolbar_hit(local) else {
        return;
    };
    if matches!(action, ToolbarAction::Tool(_)) {
        interaction.draft = None;
    }
    match action {
        ToolbarAction::Tool(tool) => doc.set_tool(tool),
        ToolbarAction::Undo => {
            doc.undo();
        }
        ToolbarAction::Redo => {
            doc.redo();
        }
        ToolbarAction::Delete => {
            doc.delete_selected();
        }
    }
}

/// 工具栏按「条目下标」触发（egui 侧直接点名，无需模拟命中盒）。
pub(crate) fn toolbar_index(
    doc: &mut DrawerDoc,
    interaction: &mut DrawerInteraction,
    index: usize,
) {
    let tools = DrawerTool::ALL.len();
    if index < tools {
        interaction.draft = None;
        doc.set_tool(DrawerTool::ALL[index]);
        return;
    }
    match index - tools {
        0 => {
            doc.undo();
        }
        1 => {
            doc.redo();
        }
        _ => {
            doc.delete_selected();
        }
    }
}

/// 删除选中（Delete 键）。
pub(crate) fn delete(doc: &mut DrawerDoc) {
    doc.delete_selected();
}

/// 撤销 / 重做（Ctrl+Z / Ctrl+Y）。
pub(crate) fn undo(doc: &mut DrawerDoc) {
    doc.undo();
}

/// 重做。
pub(crate) fn redo(doc: &mut DrawerDoc) {
    doc.redo();
}
