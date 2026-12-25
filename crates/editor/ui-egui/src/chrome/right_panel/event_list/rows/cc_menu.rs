//! 事件列表 CC 号格下拉：三角入口 + 选择菜单弹层（样式对齐力度面板 CC 下拉）。
//!
//! 三角入口为精度下拉式弱底方框；弹层为前景 Area + 面板底边框 + 220 高
//! 滚动 selectable 列表（与 `velocity_panel` 的 CC 弹层同构），选中回传
//! CcNumber 改格动作。状态为视图瞬态（egui 临时内存）。

use egui::{
    Context, CornerRadius, CursorIcon, Id, Pos2, Rect, Sense, Stroke, StrokeKind, Ui, Vec2,
};

use super::super::super::super::model::{
    EventListDetailField, EventListPanelModel, EventListRowModel, EventListRowRef,
};
use super::super::super::{RightSidebarAction, push_action, record_rect};
use super::ROW_H;
use super::cells::{CC_TRI_W, RowPaintCtx, parse_cell_value};
use crate::theme;

/// CC 选择菜单打开态（锚格与三角触发区快照；选中后清态）。
#[derive(Debug, Clone, Copy, PartialEq)]
struct CcMenuState {
    view_key: u64,
    target: EventListRowRef,
    current: Option<i32>,
    anchor: Rect,
    trigger: Rect,
}

/// Rect 无 Default，手写供 egui 临时内存 type-map 约束（get_temp 需 Default）。
impl Default for CcMenuState {
    fn default() -> Self {
        Self {
            view_key: 0,
            target: EventListRowRef::Other,
            current: None,
            anchor: Rect::NOTHING,
            trigger: Rect::NOTHING,
        }
    }
}

const CC_MENU_STATE_ID: &str = "lumino.right-sidebar.event-list.cc-menu";

/// 是否有 CC 菜单打开（行收集抑制判据，同类型选择器）。
pub(super) fn cc_menu_active(ctx: &Context, view_key: u64) -> bool {
    load_cc_menu(ctx).is_some_and(|state| state.view_key == view_key)
}

fn load_cc_menu(ctx: &Context) -> Option<CcMenuState> {
    ctx.data(|data| data.get_temp::<CcMenuState>(Id::unique(CC_MENU_STATE_ID)))
}

fn save_cc_menu(ctx: &Context, state: &CcMenuState) {
    ctx.data_mut(|data| data.insert_temp(Id::unique(CC_MENU_STATE_ID), *state));
}

fn clear_cc_menu(ctx: &Context) {
    ctx.data_mut(|data| data.remove_temp::<CcMenuState>(Id::unique(CC_MENU_STATE_ID)));
}

/// CC 号格右侧三角入口（精度下拉入口式的弱底方框 + 下三角）。
/// 点击打开 CC 菜单（当前号以格文本解析，未填为空壳时无选中行）。
pub(super) fn paint_cc_triangle(
    ui: &mut Ui,
    cell_rect: Rect,
    ctx: RowPaintCtx,
    cell_index: usize,
    row: &EventListRowModel,
    cell_text: &str,
) {
    let tri_rect = Rect::from_min_size(
        Pos2::new(cell_rect.right() - CC_TRI_W, cell_rect.top()),
        Vec2::new(CC_TRI_W, ROW_H),
    );
    record_rect(
        ui.ctx(),
        format!("event-list:row:{}:cell-tri", ctx.idx),
        tri_rect,
    );
    let resp = ui
        .interact(
            tri_rect,
            Id::unique(("lumino.event-list.cell-tri", ctx.idx, cell_index)),
            Sense::click(),
        )
        .on_hover_cursor(CursorIcon::PointingHand);
    let box_rect = tri_rect.shrink(1.0);
    ui.painter().rect(
        box_rect,
        CornerRadius::same(3),
        theme::toolbar_bg(),
        Stroke::new(1.0, theme::selected_bg()),
        StrokeKind::Inside,
    );
    let center = tri_rect.center();
    let fill = if resp.hovered() {
        theme::text()
    } else {
        theme::text_muted()
    };
    ui.painter().add(egui::Shape::convex_polygon(
        vec![
            Pos2::new(center.x - 3.5, center.y - 2.0),
            Pos2::new(center.x + 3.5, center.y - 2.0),
            Pos2::new(center.x, center.y + 2.5),
        ],
        fill,
        Stroke::NONE,
    ));
    if resp.clicked() && !ctx.menu_open && !ctx.suppressed {
        save_cc_menu(
            ui.ctx(),
            &CcMenuState {
                view_key: ctx.view_key,
                target: row.row_ref,
                current: parse_cell_value(cell_text, EventListDetailField::CcNumber),
                anchor: cell_rect,
                trigger: tri_rect,
            },
        );
        ui.ctx().request_repaint();
    }
}

/// CC 选择菜单弹层（样式对齐力度面板 CC 下拉：前景 Area + 面板底/边框 +
/// 220 高滚动列表 + selectable 行，当前号高亮）；选中回传 CcNumber 改格
/// 动作并关菜单，外点（触发区外主键）/ Esc 关闭。
pub(super) fn draw_cc_menu(ui: &mut Ui, available: Rect, model: &EventListPanelModel) {
    let Some(state) = load_cc_menu(ui.ctx()).filter(|state| state.view_key == model.view_key)
    else {
        return;
    };
    const POPUP_W: f32 = 220.0;
    const POPUP_H: f32 = 224.0;
    let x = state
        .anchor
        .left()
        .min((available.right() - POPUP_W).max(available.left()));
    let y0 = state.anchor.bottom() + 2.0;
    let y = if y0 + POPUP_H > available.bottom() && available.bottom() - POPUP_H > available.top() {
        available.bottom() - POPUP_H
    } else {
        y0
    };
    let mut picked: Option<u8> = None;
    let area = egui::Area::new(Id::unique("lumino.event-list.cc-menu"))
        .order(egui::Order::Foreground)
        .fixed_pos(Pos2::new(x, y))
        .show(ui.ctx(), |ui| {
            egui::Frame::popup(ui.style())
                .fill(theme::panel_bg())
                .stroke(Stroke::new(1.0, theme::border()))
                .inner_margin(egui::Margin::symmetric(2, 2))
                .show(ui, |ui| {
                    ui.set_max_width(220.0);
                    egui::ScrollArea::vertical()
                        .id_salt("lumino.event-list.cc-menu-list")
                        .max_height(220.0)
                        .show(ui, |ui| {
                            for n in 0..=127u8 {
                                let label = lumino_message::CcOption::Cc(n).to_string();
                                let resp =
                                    ui.selectable_label(state.current == Some(i32::from(n)), label);
                                record_rect(
                                    ui.ctx(),
                                    format!("event-list:cc-menu:item:{n}"),
                                    resp.rect,
                                );
                                if resp.clicked() {
                                    picked = Some(n);
                                }
                            }
                        });
                });
        });
    record_rect(
        ui.ctx(),
        "event-list:cc-menu:panel".to_owned(),
        area.response.rect,
    );
    if let Some(n) = picked {
        clear_cc_menu(ui.ctx());
        push_action(
            ui.ctx(),
            RightSidebarAction::EventListDetailCellEdited {
                target: state.target,
                field: EventListDetailField::CcNumber,
                value: i32::from(n),
            },
        );
        ui.ctx().request_repaint();
        return;
    }
    let clicked_outside = ui.input(|i| i.pointer.primary_clicked())
        && !ui
            .input(|i| i.pointer.interact_pos())
            .is_some_and(|pos| state.trigger.contains(pos) || area.response.rect.contains(pos));
    if clicked_outside || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
        clear_cc_menu(ui.ctx());
    }
}
