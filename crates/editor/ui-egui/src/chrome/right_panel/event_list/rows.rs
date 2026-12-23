//! 事件列表表格区：三列表头、虚拟化行绘制与行选中（单击 / 拉动框选）。
//!
//! 行选中属于列表视图瞬态状态，保存在 egui 临时内存中；`view_key` 变化（翻页、
//! 作用域 / 筛选 / 语言 / 数据版本变化）时自动清空。单击行仍回传跳转动作，
//! 拖拽更新选中范围、保持实时描边并回传选中音符同步卷帘多选，不触发逐行跳转。

use std::ops::RangeInclusive;

use egui::{
    Context, CornerRadius, CursorIcon, Id, Layout, PointerButton, Pos2, Rect, Sense, Stroke,
    StrokeKind, Ui, UiBuilder, Vec2,
};

use super::super::super::model::{EventListPanelModel, EventListRowModel, EventListSelectionNote};
use super::super::{RightSidebarAction, push_action, record_rect};
use super::{left_text, right_text};
use crate::theme;

const HEADER_H: f32 = 20.0;
const ROW_H: f32 = 22.0;
const POS_COL_W: f32 = 52.0;
const KIND_COL_W: f32 = 56.0;
const COL_GAP: f32 = 4.0;
const SELECTION_STATE_ID: &str = "lumino.right-sidebar.event-list.selection";

/// 三列表格的横向布局。
#[derive(Debug, Clone, Copy)]
struct ColumnLayout {
    pos_right: f32,
    pos_w: f32,
    kind_left: f32,
    kind_w: f32,
    detail_left: f32,
    detail_w: f32,
}

/// 行选中范围：锚点为按下行，焦点为拖拽当前位置（支持向上 / 向下）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct RowSelection {
    anchor: usize,
    focus: usize,
}

impl RowSelection {
    fn new(index: usize) -> Self {
        Self {
            anchor: index,
            focus: index,
        }
    }

    /// 归一化为升序闭区间，选中态绘制与范围查询共用。
    fn range(self) -> RangeInclusive<usize> {
        if self.anchor <= self.focus {
            self.anchor..=self.focus
        } else {
            self.focus..=self.anchor
        }
    }
}

/// 选中态持久化载体（仅 egui 临时内存）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct SelectionState {
    view_key: Option<u64>,
    selection: Option<RowSelection>,
    dragging: bool,
}

/// 单行交互结果：由 `show_rows` 统一并入选中状态。
#[derive(Debug, Default)]
struct RowInteractions {
    clicked: Option<usize>,
    drag_started: Option<usize>,
}

/// 本次指针交互产生的选区变化来源。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SelectionOrigin {
    /// 无选区来源（仅拖拽松手等状态收尾）。
    None,
    /// 单击选中单行。
    Click,
    /// 拖动框选开始（重置生产侧回缩基线）。
    DragStart,
    /// 拖动框选继续（焦点行变化）。
    DragContinue,
}

/// 便于测试：当前选中的行下标（升序）。
pub(super) fn selected_rows(ctx: &Context) -> Vec<usize> {
    ctx.data(|data| data.get_temp::<SelectionState>(Id::unique(SELECTION_STATE_ID)))
        .and_then(|state| state.selection.map(RowSelection::range))
        .map(|range| range.collect())
        .unwrap_or_default()
}

pub(super) fn show_table(ui: &mut Ui, body: Rect, model: &EventListPanelModel) {
    if body.width() <= 0.0 || body.height() <= 0.0 {
        return;
    }
    if model.rows.is_empty() {
        let (state, dirty) = load_selection(ui.ctx(), model.view_key, 0);
        if dirty {
            save_selection(ui.ctx(), &state);
        }
        if let Some(hint) = &model.empty_hint {
            let max_w = (body.width() - 16.0).max(1.0);
            let (font_size, hint_color) = (theme::font::SMALL, theme::text_dim());
            let center = body.center();
            crate::text::paint_wrapped_centered_at(ui, center, hint, font_size, hint_color, max_w);
        }
        return;
    }
    let columns = column_layout(body.left(), body.right());
    let cy = body.top() + HEADER_H / 2.0;
    let muted = theme::text_muted();
    right_text(
        ui,
        columns.pos_right,
        cy,
        &model.column_position,
        muted,
        columns.pos_w.max(1.0),
    );
    left_text(
        ui,
        columns.kind_left,
        cy,
        &model.column_kind,
        muted,
        columns.kind_w.max(1.0),
    );
    left_text(
        ui,
        columns.detail_left,
        cy,
        &model.column_detail,
        muted,
        columns.detail_w.max(1.0),
    );
    let rows_top = (body.top() + HEADER_H).min(body.bottom());
    let line = [
        Pos2::new(body.left(), rows_top),
        Pos2::new(body.right(), rows_top),
    ];
    ui.painter()
        .line_segment(line, Stroke::new(1.0, theme::border()));
    let rows_rect = Rect::from_min_max(Pos2::new(body.left(), rows_top), body.max);
    if rows_rect.height() > 0.0 {
        show_rows(ui, rows_rect, model, columns);
    }
}

fn column_layout(left: f32, right: f32) -> ColumnLayout {
    let width = (right - left).max(0.0);
    let pos_w = POS_COL_W.min(width);
    let kind_left = left + pos_w + COL_GAP;
    let kind_w = KIND_COL_W.min((right - kind_left).max(0.0));
    let detail_left = kind_left + kind_w + COL_GAP;
    let detail_w = (right - detail_left).max(0.0);
    ColumnLayout {
        pos_right: left + pos_w,
        pos_w,
        kind_left,
        kind_w,
        detail_left,
        detail_w,
    }
}

fn show_rows(ui: &mut Ui, rows_rect: Rect, model: &EventListPanelModel, cols: ColumnLayout) {
    let rows = &model.rows;
    let count = rows.len();
    let content_height = count as f32 * ROW_H;
    let (mut selection_state, dirty) = load_selection(ui.ctx(), model.view_key, count);
    let before = selection_state.clone();
    let selected_range = selection_state.selection.map(RowSelection::range);
    let mut interactions = RowInteractions::default();
    let builder = UiBuilder::new()
        .max_rect(rows_rect)
        .layout(Layout::top_down(egui::Align::Min));
    let mut list_ui = ui.new_child(builder);
    list_ui.spacing_mut().item_spacing = Vec2::ZERO;
    let output = egui::ScrollArea::vertical()
        .id_salt("lumino.right-sidebar.event-list.rows")
        .auto_shrink([false, false])
        .show_viewport(&mut list_ui, |ui, viewport| {
            ui.set_height(content_height);
            let top = ui.max_rect().top();
            let first = ((viewport.min.y / ROW_H).floor().max(0.0) as usize).saturating_sub(1);
            let first = first.min(count);
            let last = (((viewport.max.y / ROW_H).ceil() as usize) + 1).min(count);
            for index in first..last {
                let Some(row) = rows.get(index) else {
                    continue;
                };
                let row_y = top + index as f32 * ROW_H;
                let size = Vec2::new(rows_rect.width(), ROW_H);
                let rect = Rect::from_min_size(Pos2::new(rows_rect.left(), row_y), size);
                let selected = selected_range
                    .as_ref()
                    .is_some_and(|range| range.contains(&index));
                let hit = show_row(ui, rect, index, row, cols, selected);
                if hit.clicked {
                    interactions.clicked = Some(index);
                }
                if hit.drag_started {
                    interactions.drag_started = Some(index);
                }
            }
        });
    let scroll_offset = output.state.unclamped_offset().y;
    let origin = update_selection_from_pointer(
        ui,
        &mut selection_state,
        interactions,
        rows_rect,
        count,
        scroll_offset,
    );
    let state_changed = selection_state != before;
    let selection_changed = selection_state.selection != before.selection;
    if dirty || state_changed {
        save_selection(ui.ctx(), &selection_state);
    }
    let drag_started = origin == SelectionOrigin::DragStart;
    if selection_changed || drag_started {
        ui.ctx().request_repaint();
        if let Some(selection) = selection_state.selection {
            let notes = selection_notes(rows, selection);
            let from_drag = matches!(
                origin,
                SelectionOrigin::DragStart | SelectionOrigin::DragContinue
            );
            push_action(
                ui.ctx(),
                RightSidebarAction::EventListSelectionChanged {
                    notes,
                    from_drag,
                    drag_started,
                },
            );
        }
    }
}

/// 提取选中范围中的音符目标（跳过非音符行，按锚点 → 焦点顺序，供跨轨时优先锚点轨）。
fn selection_notes(
    rows: &[EventListRowModel],
    selection: RowSelection,
) -> Vec<EventListSelectionNote> {
    let mut notes = Vec::new();
    let mut push_index = |index: usize| {
        if let Some(row) = rows.get(index)
            && let Some(note) = row.note
        {
            notes.push(EventListSelectionNote {
                track: row.track,
                note,
            });
        }
    };
    if selection.anchor <= selection.focus {
        for index in selection.anchor..=selection.focus {
            push_index(index);
        }
    } else {
        for index in (selection.focus..=selection.anchor).rev() {
            push_index(index);
        }
    }
    notes
}

/// 读取选中态；内容版本或行数变化时清空。
fn load_selection(ctx: &Context, view_key: u64, count: usize) -> (SelectionState, bool) {
    let mut state = ctx
        .data(|data| data.get_temp::<SelectionState>(Id::unique(SELECTION_STATE_ID)))
        .unwrap_or_default();
    let mut dirty = false;
    if state.view_key != Some(view_key) {
        state = SelectionState {
            view_key: Some(view_key),
            selection: None,
            dragging: false,
        };
        dirty = true;
    }
    if let Some(selection) = state.selection
        && (selection.anchor >= count || selection.focus >= count)
    {
        state.selection = None;
        state.dragging = false;
        dirty = true;
    }
    (state, dirty)
}

fn save_selection(ctx: &Context, state: &SelectionState) {
    ctx.data_mut(|data| data.insert_temp(Id::unique(SELECTION_STATE_ID), state.clone()));
}

/// 合并本帧行交互与拖拽指针位置：单击选中单行；拖拽按按下行到当前行连续框选。
///
/// 返回本次选区更新来源：拖动开始与继续都标记为拖动，拖动开始额外用于重置回缩基线。
fn update_selection_from_pointer(
    ui: &Ui,
    state: &mut SelectionState,
    interactions: RowInteractions,
    rows_rect: Rect,
    count: usize,
    scroll_offset: f32,
) -> SelectionOrigin {
    let mut origin = SelectionOrigin::None;
    if let Some(index) = interactions.drag_started {
        let anchor = ui
            .input(|input| input.pointer.press_origin())
            .and_then(|pos| row_index_at(pos, rows_rect, count, scroll_offset))
            .unwrap_or(index);
        state.selection = Some(RowSelection::new(anchor));
        state.dragging = true;
        origin = SelectionOrigin::DragStart;
    } else if let Some(index) = interactions.clicked {
        state.selection = Some(RowSelection::new(index));
        state.dragging = false;
        origin = SelectionOrigin::Click;
    }
    if state.dragging {
        if let Some(pos) = ui.input(|input| input.pointer.interact_pos())
            && let Some(index) = row_index_at(pos, rows_rect, count, scroll_offset)
            && let Some(selection) = state.selection.as_mut()
            && selection.focus != index
        {
            selection.focus = index;
            if origin != SelectionOrigin::DragStart {
                origin = SelectionOrigin::DragContinue;
            }
        }
        if !ui.input(|input| input.pointer.primary_down()) {
            state.dragging = false;
        }
    }
    origin
}

/// 指针位置 → 当前页行下标：纵坐标钳制在可见行区域，避免拖出列表后选中未显示行。
fn row_index_at(pos: Pos2, rows_rect: Rect, count: usize, scroll_offset: f32) -> Option<usize> {
    if count == 0 || rows_rect.height() <= 0.0 {
        return None;
    }
    let y = pos
        .y
        .clamp(rows_rect.top(), rows_rect.bottom() - f32::EPSILON);
    let content_y = (y - rows_rect.top() + scroll_offset).max(0.0);
    let index = (content_y / ROW_H).floor() as usize;
    Some(index.min(count - 1))
}

struct RowHit {
    clicked: bool,
    drag_started: bool,
}

fn show_row(
    ui: &mut Ui,
    rect: Rect,
    idx: usize,
    row: &EventListRowModel,
    cols: ColumnLayout,
    selected: bool,
) -> RowHit {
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
    let text = theme::text();
    left_text(
        ui,
        cols.kind_left,
        cy,
        &row.kind,
        text,
        cols.kind_w.max(1.0),
    );
    left_text(
        ui,
        cols.detail_left,
        cy,
        &row.detail,
        text,
        cols.detail_w.max(1.0),
    );
    let clicked = response.clicked();
    if clicked {
        let (tick, track, note) = (row.tick, row.track, row.note);
        push_action(
            ui.ctx(),
            RightSidebarAction::EventListRowClicked { tick, track, note },
        );
    }
    RowHit {
        clicked,
        drag_started: response.drag_started_by(PointerButton::Primary),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_row_selection_range_normalizes_direction() {
        let down = RowSelection {
            anchor: 1,
            focus: 4,
        };
        assert_eq!(down.range().collect::<Vec<_>>(), vec![1, 2, 3, 4]);
        let up = RowSelection {
            anchor: 4,
            focus: 1,
        };
        assert_eq!(up.range().collect::<Vec<_>>(), vec![1, 2, 3, 4]);
        assert_eq!(RowSelection::new(2).range().collect::<Vec<_>>(), vec![2]);
    }

    #[test]
    fn test_row_index_at_uses_scroll_offset_and_clamps() {
        let rect = Rect::from_min_size(Pos2::new(10.0, 100.0), Vec2::new(200.0, 100.0));
        // 视口滚动 22px 后，视口顶部对应第 1 行。
        let top_row = row_index_at(Pos2::new(20.0, 100.0), rect, 8, 22.0);
        assert_eq!(top_row, Some(1));
        let middle = row_index_at(Pos2::new(20.0, 134.0), rect, 8, 22.0);
        assert_eq!(middle, Some(2));
        // 拖出上下边界时钳制到首 / 末可见行，不选中未显示行。
        assert_eq!(row_index_at(Pos2::new(20.0, 50.0), rect, 8, 22.0), Some(1));
        assert_eq!(row_index_at(Pos2::new(20.0, 300.0), rect, 8, 22.0), Some(5));
        assert_eq!(row_index_at(Pos2::new(20.0, 100.0), rect, 0, 0.0), None);
    }

    #[test]
    fn test_selection_notes_skips_non_note_rows_and_orders_from_anchor() {
        use crate::chrome::model::EventListNoteRef;

        let row = |tick: u32, key: u8, has_note: bool| EventListRowModel {
            position: String::new(),
            kind: String::new(),
            detail: String::new(),
            tick,
            track: Some(1),
            note: has_note.then_some(EventListNoteRef {
                start_tick: tick,
                end_tick: tick + 10,
                key,
                velocity: 100,
                release_velocity: 0,
                channel: 0,
            }),
        };
        let rows = vec![row(0, 60, true), row(10, 61, false), row(20, 62, true)];
        let selection = RowSelection {
            anchor: 2,
            focus: 0,
        };
        let notes = selection_notes(&rows, selection);
        assert_eq!(
            notes.iter().map(|note| note.note.key).collect::<Vec<_>>(),
            vec![62, 60],
            "向上拖拽应按锚点到焦点顺序收集，并跳过非音符行"
        );
        assert!(notes.iter().all(|note| note.track == Some(1)));
    }

    #[test]
    fn test_selection_state_clears_when_view_key_changes() {
        let ctx = Context::default();
        let (state, dirty) = load_selection(&ctx, 7, 3);
        assert!(dirty, "首次写入应标记脏");
        assert!(state.selection.is_none());
        let mut state = state;
        state.selection = Some(RowSelection {
            anchor: 0,
            focus: 1,
        });
        state.dragging = true;
        save_selection(&ctx, &state);
        assert_eq!(selected_rows(&ctx), vec![0, 1]);
        let (reset, dirty) = load_selection(&ctx, 8, 3);
        assert!(dirty, "内容版本变化应清空选中");
        assert!(reset.selection.is_none());
        assert!(!reset.dragging);
        save_selection(&ctx, &reset);
        assert!(selected_rows(&ctx).is_empty());
    }
}
