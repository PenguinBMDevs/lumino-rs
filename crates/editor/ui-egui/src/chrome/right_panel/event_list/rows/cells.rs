//! 事件列表行内编辑：类型格单击改型选择器 + 详情格双击行内输入。
//!
//! - 类型格可点行单击弹出类型选择器（复用通用菜单模板文字模式，当前类型
//!   行高亮、指挥轨隐藏 Bend），选中回传 `EventListRowTypeChanged`；
//! - 详情格按类型分格对齐（等分 + 竖分隔线，数字右对齐），可编辑格双击
//!   变行内输入框（照轨名重命名模式：抢焦点、Enter/失焦提交钳制、
//!   Esc 取消、非数字回滚），提交回传 `EventListDetailCellEdited`；
//! - 编辑/选择器打开期间行背景点击/拖动/右键收集由 `rows` 侧抑制，
//!   避免一次点击同时触发跳转与提交。

use egui::{
    Align2, Color32, Context, CornerRadius, CursorIcon, FontId, Id, Pos2, Rect, Sense, Stroke,
    StrokeKind, Ui, Vec2,
};

use super::super::super::super::model::{
    EventListDetailField, EventListEditableKind, EventListPanelModel, EventListRowAnchorModel,
    EventListRowModel, EventListRowRef,
};
use super::super::super::{RightSidebarAction, push_action, record_rect};
use super::super::{left_text, right_text};
use super::{ColumnLayout, ROW_H};
use crate::context_menu::{MenuItemSpec, MenuMode, MenuOutcome, MenuRequest, OFFSET};
use crate::icons::IconCache;
use crate::theme;

/// 单行交互结果：由 `show_rows` 统一决定是否收集（编辑期间整行抑制）。
pub(super) struct RowHit {
    pub clicked: bool,
    pub drag_started: bool,
    pub secondary: bool,
}

/// 行绘制共享上下文（收束子绘制函数的参数个数）。
#[derive(Debug, Clone, Copy)]
pub(super) struct RowPaintCtx {
    pub(super) idx: usize,
    pub(super) menu_open: bool,
    pub(super) suppressed: bool,
    pub(super) view_key: u64,
}

const CELL_EDIT_STATE_ID: &str = "lumino.right-sidebar.event-list.cell-edit";
const TYPE_SELECTOR_STATE_ID: &str = "lumino.right-sidebar.event-list.type-selector";

/// 详情格行内编辑会话（同一时刻至多一格在编辑）。
#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct CellEditState {
    view_key: u64,
    row_index: usize,
    row_ref: EventListRowRef,
    field: EventListDetailField,
    buffer: String,
    /// 是否已抢过一次焦点（首帧抢占；点走后不再往回拽）。
    focus_once: bool,
    /// 失焦是否已上报（lost_focus 连帧为真，去重后只提交一次）。
    blur_reported: bool,
}

/// 类型选择器打开态（锚点为类型格左上角快照；目标行引用随选中回传）。
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct TypeSelectorState {
    view_key: u64,
    target: EventListRowRef,
    anchor: EventListRowAnchorModel,
    current: Option<EventListEditableKind>,
    allow_bend: bool,
    pos: Pos2,
    /// 打开帧时间（微秒）：打开帧不绘制（模板的外点关闭会把打开那次主键当外点同帧自关）。
    opened_time_us: i64,
}

/// 是否有详情格正在编辑（行收集抑制判据）。
pub(super) fn cell_edit_active(ctx: &Context, view_key: u64) -> bool {
    load_edit(ctx).is_some_and(|state| state.view_key == view_key)
}

/// 是否有类型选择器打开（行收集抑制判据）。
pub(super) fn type_selector_active(ctx: &Context, view_key: u64) -> bool {
    load_selector(ctx).is_some_and(|state| state.view_key == view_key)
}

fn load_edit(ctx: &Context) -> Option<CellEditState> {
    ctx.data(|data| data.get_temp::<CellEditState>(Id::unique(CELL_EDIT_STATE_ID)))
}

fn save_edit(ctx: &Context, state: &CellEditState) {
    ctx.data_mut(|data| data.insert_temp(Id::unique(CELL_EDIT_STATE_ID), state.clone()));
}

fn clear_edit(ctx: &Context) {
    ctx.data_mut(|data| data.remove_temp::<CellEditState>(Id::unique(CELL_EDIT_STATE_ID)));
}

fn load_selector(ctx: &Context) -> Option<TypeSelectorState> {
    ctx.data(|data| data.get_temp::<TypeSelectorState>(Id::unique(TYPE_SELECTOR_STATE_ID)))
}

fn save_selector(ctx: &Context, state: &TypeSelectorState) {
    ctx.data_mut(|data| {
        data.insert_temp(Id::unique(TYPE_SELECTOR_STATE_ID), *state);
    });
}

fn clear_selector(ctx: &Context) {
    ctx.data_mut(|data| data.remove_temp::<TypeSelectorState>(Id::unique(TYPE_SELECTOR_STATE_ID)));
}

/// 绘制一行（背景选中态 + 位置 + 类型格 + 详情分格 + 编辑命中）。
/// `ctx.suppressed` = 编辑/选择器打开期间背景交互全抑制（提交本身在格内处理）。
pub(super) fn show_row(
    ui: &mut Ui,
    rect: Rect,
    row: &EventListRowModel,
    cols: ColumnLayout,
    selected: bool,
    ctx: RowPaintCtx,
) -> RowHit {
    let response = paint_row_background(ui, rect, ctx.idx, row, cols, selected);
    let (kind_rect, kind_clickable) = paint_kind_cell(ui, rect, row, cols, ctx);
    let editable_rects = paint_detail_cells(ui, rect, row, cols, ctx);
    // 编辑区（类型格/可编辑详情格）内的主键不触发行跳转，拖动也不从此起框选；
    // 只读详情格与位置区保持既有单击跳转/拖动语义。
    let pointer = ui.input(|input| input.pointer.interact_pos());
    let press_origin = ui.input(|input| input.pointer.press_origin());
    let in_kind_zone = kind_clickable && pointer.is_some_and(|pos| kind_rect.contains(pos));
    let in_detail_zone =
        pointer.is_some_and(|pos| editable_rects.iter().any(|rect| rect.contains(pos)));
    let press_in_edit_zone = press_origin.is_some_and(|pos| {
        (kind_clickable && kind_rect.contains(pos))
            || editable_rects.iter().any(|rect| rect.contains(pos))
    });
    let clicked = response.clicked();
    if clicked && !ctx.menu_open && !ctx.suppressed && !in_kind_zone && !in_detail_zone {
        let (tick, track, note) = (row.tick, row.track, row.note);
        push_action(
            ui.ctx(),
            RightSidebarAction::EventListRowClicked { tick, track, note },
        );
    }
    RowHit {
        clicked: clicked && !in_kind_zone && !in_detail_zone && !ctx.suppressed,
        drag_started: response.drag_started_by(egui::PointerButton::Primary) && !press_in_edit_zone,
        // 右键开菜单认按下帧（与既有行语义一致，见 rows 主文件注释）。
        secondary: ui
            .ctx()
            .input(|i| i.pointer.button_pressed(egui::PointerButton::Secondary))
            && pointer.is_some_and(|pos| rect.contains(pos)),
    }
}

/// 行背景（条纹/选中描边/位置列）与整行主键/拖动响应。
fn paint_row_background(
    ui: &mut Ui,
    rect: Rect,
    idx: usize,
    row: &EventListRowModel,
    cols: ColumnLayout,
    selected: bool,
) -> egui::Response {
    record_rect(ui.ctx(), format!("event-list:row:{idx}"), rect);
    let id = Id::unique(("lumino.event-list.row", idx));
    let response = ui
        .interact(rect, id, Sense::click_and_drag())
        .on_hover_cursor(CursorIcon::PointingHand);
    let stripe = if idx.is_multiple_of(2) {
        theme::panel_bg()
    } else {
        theme::toolbar_bg()
    };
    let fill = if selected {
        theme::selected_bg()
    } else if response.hovered() {
        theme::hover_bg()
    } else {
        stripe
    };
    ui.painter().rect_filled(rect, 0, fill);
    if selected {
        let stroke = Stroke::new(1.0, theme::accent());
        ui.painter()
            .rect_stroke(rect, CornerRadius::ZERO, stroke, StrokeKind::Inside);
    }
    let cy = rect.center().y;
    right_text(
        ui,
        cols.pos_right,
        cy,
        &row.position,
        theme::text_muted(),
        cols.pos_w.max(1.0),
    );
    response
}

/// 类型格绘制与单击打开选择器；回传类型格矩形与是否可点。
fn paint_kind_cell(
    ui: &mut Ui,
    rect: Rect,
    row: &EventListRowModel,
    cols: ColumnLayout,
    ctx: RowPaintCtx,
) -> (Rect, bool) {
    let cy = rect.center().y;
    // --- 类型格（单击弹选择器） ---
    let kind_rect = Rect::from_min_size(
        Pos2::new(cols.kind_left, rect.top()),
        Vec2::new(cols.kind_w, ROW_H),
    );
    let kind_clickable =
        row.editable_kind.is_some() || matches!(row.row_ref, EventListRowRef::Shell(_));
    record_rect(
        ui.ctx(),
        format!("event-list:row:{}:kind", ctx.idx),
        kind_rect,
    );
    let text_color = theme::text();
    left_text(
        ui,
        cols.kind_left,
        cy,
        &row.kind,
        text_color,
        cols.kind_w.max(1.0),
    );
    if kind_clickable {
        let kind_resp = ui
            .interact(
                kind_rect,
                Id::unique(("lumino.event-list.kind", ctx.idx)),
                Sense::click(),
            )
            .on_hover_cursor(CursorIcon::PointingHand);
        if kind_resp.clicked() && !ctx.menu_open && !ctx.suppressed {
            save_selector(
                ui.ctx(),
                &TypeSelectorState {
                    view_key: ctx.view_key,
                    target: row.row_ref,
                    anchor: row.anchor,
                    current: row.editable_kind,
                    allow_bend: row.allow_bend,
                    pos: kind_rect.min,
                    opened_time_us: (ui.ctx().input(|input| input.time) * 1_000_000.0) as i64,
                },
            );
            ui.ctx().request_repaint();
        }
    }
    (kind_rect, kind_clickable)
}

/// 详情分格绘制（等宽 + 竖分隔线 + 双击编辑）；回传可编辑格矩形集。
fn paint_detail_cells(
    ui: &mut Ui,
    rect: Rect,
    row: &EventListRowModel,
    cols: ColumnLayout,
    ctx: RowPaintCtx,
) -> Vec<Rect> {
    // --- 详情分格（等分对齐 + 双击编辑） ---
    let detail_w = (rect.right() - cols.detail_left).max(0.0);
    let cell_count = row.cells.len().max(1);
    let cell_w = detail_w / cell_count as f32;
    let mut editable_rects: Vec<Rect> = Vec::new();
    let active_edit = load_edit(ui.ctx()).filter(|state| {
        state.view_key == ctx.view_key && state.row_index == ctx.idx && state.row_ref == row.row_ref
    });
    for (cell_index, cell) in row.cells.iter().enumerate() {
        let cell_rect = Rect::from_min_size(
            Pos2::new(cols.detail_left + cell_w * cell_index as f32, rect.top()),
            Vec2::new(cell_w, ROW_H),
        );
        record_rect(
            ui.ctx(),
            format!("event-list:row:{}:cell:{cell_index}", ctx.idx),
            cell_rect,
        );
        if cell_index > 0 && cell_w > 0.0 {
            let x = cell_rect.left();
            ui.painter().line_segment(
                [Pos2::new(x, rect.top()), Pos2::new(x, rect.bottom())],
                Stroke::new(1.0, theme::border()),
            );
        }
        let Some(field) = cell.field else {
            paint_cell_text(ui, cell_rect, &cell.label, &cell.text, theme::text(), 4.0);
            continue;
        };
        editable_rects.push(cell_rect);
        if let Some(edit) = active_edit.as_ref().filter(|edit| edit.field == field) {
            paint_cell_editor(ui, cell_rect, edit, cell.min, cell.max);
            continue;
        }
        let right_inset = if field == EventListDetailField::CcNumber {
            CC_TRI_W + 6.0
        } else {
            4.0
        };
        paint_cell_text(
            ui,
            cell_rect,
            &cell.label,
            &cell.text,
            theme::text(),
            right_inset,
        );
        if active_edit.is_none() && !ctx.menu_open && !ctx.suppressed {
            let cell_resp = ui.interact(
                cell_rect,
                Id::unique(("lumino.event-list.cell", ctx.idx, cell_index)),
                Sense::click(),
            );
            if cell_resp.double_clicked() {
                save_edit(
                    ui.ctx(),
                    &CellEditState {
                        view_key: ctx.view_key,
                        row_index: ctx.idx,
                        row_ref: row.row_ref,
                        field,
                        buffer: cell.text.clone(),
                        focus_once: false,
                        blur_reported: false,
                    },
                );
                ui.ctx().request_repaint();
            }
        }
        // CC 号格右侧下拉三角（后注册压住格双击）：点击展开 CC 选择菜单。
        if field == EventListDetailField::CcNumber {
            super::cc_menu::paint_cc_triangle(ui, cell_rect, ctx, cell_index, row, &cell.text);
        }
    }
    editable_rects
}

/// CC 号格右侧下拉三角宽度（方框入口，数字右界须让出此宽 + 间隙）。
pub(super) const CC_TRI_W: f32 = 16.0;

/// 格内文本：左侧小类别标签（弱化小字）+ 数值右对齐（跨行同列对齐）；
/// 空壳未填格只画标签（text 为空跳过数值），只读整文本无标签整段右对齐。
fn paint_cell_text(
    ui: &mut Ui,
    cell_rect: Rect,
    label: &str,
    text: &str,
    color: Color32,
    right_inset: f32,
) {
    if !label.is_empty() {
        ui.painter().text(
            Pos2::new(cell_rect.left() + 4.0, cell_rect.center().y),
            Align2::LEFT_CENTER,
            label,
            FontId::proportional(theme::font::SMALL),
            theme::text_muted(),
        );
    }
    if text.is_empty() {
        return;
    }
    right_text(
        ui,
        cell_rect.right() - right_inset,
        cell_rect.center().y,
        text,
        color,
        (cell_rect.width() - right_inset - 8.0).max(1.0),
    );
}

/// 行内编辑器（照轨名重命名模式）：首帧抢焦点；Enter/失焦提交（解析失败
/// 或 Esc 则取消）；提交值按格 min/max 钳制后回传。
fn paint_cell_editor(ui: &mut Ui, cell_rect: Rect, edit: &CellEditState, min: i32, max: i32) {
    let mut state = edit.clone();
    let mut buffer = state.buffer.clone();
    let input_id = Id::unique(("lumino.event-list.cell-edit", edit.row_index, edit.field));
    if !state.focus_once {
        state.focus_once = true;
        ui.ctx().memory_mut(|memory| memory.request_focus(input_id));
    }
    let font_id = FontId::proportional(theme::font::LABEL);
    let line_h = ui.fonts_mut(|fonts| fonts.row_height(&font_id));
    let input_h = ui.spacing().interact_size.y.max(line_h);
    let input_rect = Rect::from_center_size(
        Pos2::new(cell_rect.center().x, cell_rect.center().y),
        Vec2::new(cell_rect.width().max(24.0), input_h),
    );
    record_rect(
        ui.ctx(),
        format!("event-list:row:{}:cell-edit", edit.row_index),
        input_rect,
    );
    let response = ui.put(
        input_rect,
        egui::TextEdit::singleline(&mut buffer)
            .id(input_id)
            .font(font_id)
            .margin(Vec2::new(2.0, 0.0))
            .align(Align2::RIGHT_CENTER)
            .min_size(Vec2::new(0.0, input_h))
            .desired_width(input_rect.width()),
    );
    if response.changed() {
        state.buffer = buffer.clone();
    }
    if response.gained_focus() {
        state.blur_reported = false;
    }
    save_edit(ui.ctx(), &state);
    if response.lost_focus() && !state.blur_reported {
        let cancelled = ui.input(|input| input.key_pressed(egui::Key::Escape));
        clear_edit(ui.ctx());
        if !cancelled && let Some(value) = parse_cell_value(&buffer, edit.field) {
            let value = value.clamp(min, max);
            push_action(
                ui.ctx(),
                RightSidebarAction::EventListDetailCellEdited {
                    target: edit.row_ref,
                    field: edit.field,
                    value,
                },
            );
            ui.ctx().request_repaint();
        }
    }
}

/// 格文本解析：去空白；CC 号格容忍 `CC`/`cc` 前缀；其余须纯整数。
pub(super) fn parse_cell_value(text: &str, field: EventListDetailField) -> Option<i32> {
    let trimmed = text.trim();
    let digits = if field == EventListDetailField::CcNumber {
        trimmed
            .strip_prefix("CC")
            .or_else(|| trimmed.strip_prefix("cc"))
            .unwrap_or(trimmed)
    } else {
        trimmed
    };
    digits.trim().parse::<i32>().ok()
}

/// 绘制类型选择器（通用模板文字模式）；打开态由 egui 临时内存持有，
/// 与行编辑同属视图瞬态。选定回传后清态；背板/Esc 关闭清态。
pub(super) fn draw_type_selector(
    ui: &mut Ui,
    available: Rect,
    model: &EventListPanelModel,
    icons: &mut IconCache,
) {
    let Some(selector) = load_selector(ui.ctx()).filter(|state| state.view_key == model.view_key)
    else {
        return;
    };
    // 打开帧跳过绘制：模板按本帧主键判外点关闭，打开选择器的那次点击
    // 会在同帧被判为外点（右键菜单无此问题，因其关闭只认主键）。
    let now_us = (ui.ctx().input(|input| input.time) * 1_000_000.0) as i64;
    if now_us == selector.opened_time_us {
        return;
    }
    let mut options: Vec<(EventListEditableKind, MenuItemSpec)> = vec![
        (
            EventListEditableKind::Note,
            MenuItemSpec::new(model.type_note_label.clone(), None, true, String::new())
                .with_record_key("event-list:type-select:item:note"),
        ),
        (
            EventListEditableKind::Cc,
            MenuItemSpec::new(model.type_cc_label.clone(), None, true, String::new())
                .with_record_key("event-list:type-select:item:cc"),
        ),
    ];
    if selector.allow_bend {
        options.push((
            EventListEditableKind::Bend,
            MenuItemSpec::new(model.type_bend_label.clone(), None, true, String::new())
                .with_record_key("event-list:type-select:item:bend"),
        ));
    }
    for (kind, spec) in options.iter_mut() {
        spec.selected = selector.current == Some(*kind);
    }
    let groups: Vec<Vec<MenuItemSpec>> =
        vec![options.iter().map(|(_, spec)| spec.clone()).collect()];
    let req = MenuRequest {
        position: selector.pos,
        available,
        groups: &groups,
        mode: MenuMode::Text,
        salt: "lumino.event-list.type-select",
        offset: OFFSET,
        panel_record_key: Some("event-list:type-select:panel"),
        backdrop_record_key: None,
    };
    match crate::context_menu::show(ui, icons, &req) {
        Some(MenuOutcome::Clicked(index)) => {
            clear_selector(ui.ctx());
            if let Some((kind, _)) = options.get(index) {
                push_action(
                    ui.ctx(),
                    RightSidebarAction::EventListRowTypeChanged {
                        target: selector.target,
                        anchor: selector.anchor,
                        to: *kind,
                    },
                );
            }
        }
        Some(MenuOutcome::Closed) => clear_selector(ui.ctx()),
        _ => {}
    }
}
