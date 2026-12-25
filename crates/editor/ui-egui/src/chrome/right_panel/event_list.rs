//! 右侧栏「事件列表」面板：左侧作用范围下拉、右侧筛选按钮（均为独立上下文弹层，作用范围
//! 选项虚拟化），中间三列表格（行虚拟化、单击选中与拉动框选见 `rows`），底部翻页与计数。
//! 全部文案由模型预计算。

use egui::{
    Align2, Color32, Context, CornerRadius, CursorIcon, Id, Layout, Pos2, Rect, Sense, Stroke,
    StrokeKind, Ui, UiBuilder, Vec2,
};

use super::super::model::EventListPanelModel;
use super::{RightSidebarAction, push_action, record_rect};
use crate::text::paint_truncated;
use crate::theme;

mod menu;
mod rows;

const PAD_X: f32 = 8.0;
const TOP_BAR_H: f32 = 30.0;
const FOOTER_H: f32 = 44.0;
const BTN_H: f32 = 24.0;
const FILTER_W: f32 = 44.0;
const GAP: f32 = 6.0;
const PAGE_BTN_W: f32 = 48.0;
const FONT_SIZE: f32 = 12.0;
const POPUP_PAD: f32 = 4.0;
const SCOPE_CHOICE_H: f32 = 22.0;
const SCOPE_POPUP_MAX_H: f32 = 240.0;
const FILTER_ITEM_H: f32 = 24.0;
const FILTER_SEP_H: f32 = 5.0;
const SCOPE_OPEN_STATE: &str = "lumino.right-sidebar.event-list.scope-open";
const FILTER_OPEN_STATE: &str = "lumino.right-sidebar.event-list.filter-open";

/// 便于测试：事件列表当前选中的行下标（按升序；未选中为空）。
pub(super) fn selected_rows(ctx: &Context) -> Vec<usize> {
    rows::selected_rows(ctx)
}

pub(super) fn show(
    ui: &mut Ui,
    rect: Rect,
    model: &EventListPanelModel,
    icons: &mut crate::icons::IconCache,
) {
    crate::profiling::tracy_span!("egui.right_panel.event_list");
    // `rect` 为手柄右侧内容区，背景已由 `right_panel::show` 绘制。
    if rect.width() <= 1.0 || rect.height() <= 1.0 {
        return;
    }
    let mut scope_open = read_flag(ui.ctx(), SCOPE_OPEN_STATE);
    let mut filter_open = read_flag(ui.ctx(), FILTER_OPEN_STATE);
    let (scope_btn, filter_btn) = show_top_bar(ui, rect, model, &mut scope_open, &mut filter_open);
    let footer_top = rect.bottom() - FOOTER_H.min(rect.height());
    let body_top = (rect.top() + TOP_BAR_H).min(footer_top).max(rect.top());
    let left = rect.left() + PAD_X;
    let right = (rect.right() - PAD_X).max(left);
    let body = Rect::from_min_max(Pos2::new(left, body_top), Pos2::new(right, footer_top));
    rows::show_table(ui, body, rect, model, icons);
    let footer = Rect::from_min_max(Pos2::new(rect.left(), footer_top), rect.max);
    show_footer(ui, footer, model);
    let mut scope_pop = None;
    if scope_open {
        let (picked, popup) = show_scope_popup(ui.ctx(), scope_btn, model);
        scope_open &= !picked;
        scope_pop = Some(popup);
    }
    let filter_pop = filter_open.then(|| show_filter_popup(ui.ctx(), rect, filter_btn, model));
    if ui.input(|input| input.key_pressed(egui::Key::Escape)) {
        scope_open = false;
        filter_open = false;
    }
    if ui.input(|input| input.pointer.primary_clicked())
        && let Some(pos) = ui.input(|input| input.pointer.interact_pos())
    {
        let hit_scope = scope_pop.is_some_and(|hit| hit.contains(pos));
        let in_scope = scope_btn.contains(pos) || hit_scope;
        let in_filter =
            filter_btn.contains(pos) || filter_pop.is_some_and(|popup| popup.contains(pos));
        scope_open = scope_open && in_scope;
        filter_open = filter_open && in_filter;
    }
    // 右键菜单打开期间收起作用范围 / 筛选弹层，避免双弹层叠加。
    if model.context_menu.is_some() {
        scope_open = false;
        filter_open = false;
    }
    write_flag(ui.ctx(), SCOPE_OPEN_STATE, scope_open);
    write_flag(ui.ctx(), FILTER_OPEN_STATE, filter_open);
    // 行右键菜单最后绘制（独立图层需晚于表格命中），状态由生产侧持有。
    // 坐标基为行区 body（与打开快照同基），可用区为整面板。
    if let Some(menu) = &model.context_menu {
        menu::draw(ui, body, rect, menu, icons);
    }
}

fn show_top_bar(
    ui: &mut Ui,
    rect: Rect,
    model: &EventListPanelModel,
    scope_open: &mut bool,
    filter_open: &mut bool,
) -> (Rect, Rect) {
    let left = rect.left() + PAD_X;
    let right = (rect.right() - PAD_X).max(left);
    let inner_w = (right - left).max(0.0);
    let filter_w = FILTER_W.min(inner_w);
    let scope_w = (inner_w - filter_w - GAP).max(0.0);
    let top_y = rect.top() + (TOP_BAR_H - BTN_H) / 2.0;
    let scope_size = Vec2::new(scope_w, BTN_H);
    let scope = Rect::from_min_size(Pos2::new(left, top_y), scope_size);
    let filter_size = Vec2::new(filter_w, BTN_H);
    let filter = Rect::from_min_size(Pos2::new(right - filter_w, top_y), filter_size);
    record_rect(ui.ctx(), "event-list:scope".to_owned(), scope);
    let scope_id = Id::unique("lumino.event-list.scope");
    let scope_resp = ui.interact(scope, scope_id, Sense::click());
    let hovered = *scope_open || scope_resp.hovered();
    let fill = pick(hovered, theme::hover_bg(), theme::toolbar_bg());
    let stroke = pick(*scope_open, theme::accent(), theme::selected_bg());
    paint_box(ui, scope, fill, stroke);
    let current = model
        .scope_choices
        .iter()
        .find(|choice| choice.scope == model.scope);
    let current = current.map_or("", |choice| choice.label.as_str());
    let scope_text_w = (scope.width() - 20.0).max(1.0);
    left_text(
        ui,
        scope.left() + 6.0,
        scope.center().y,
        current,
        theme::text(),
        scope_text_w,
    );
    let (ax, ay) = (scope.right() - 8.0, scope.center().y);
    let arrow = Stroke::new(1.5, theme::text_muted());
    ui.painter().line_segment(
        [Pos2::new(ax - 3.0, ay - 1.5), Pos2::new(ax, ay + 1.5)],
        arrow,
    );
    ui.painter().line_segment(
        [Pos2::new(ax, ay + 1.5), Pos2::new(ax + 3.0, ay - 1.5)],
        arrow,
    );
    if scope_resp.clicked() {
        *scope_open = !*scope_open;
        *filter_open &= !*scope_open;
    }
    record_rect(ui.ctx(), "event-list:filter".to_owned(), filter);
    let filter_id = Id::unique("lumino.event-list.filter");
    let filter_resp = ui.interact(filter, filter_id, Sense::click());
    let lit = *filter_open || filter_resp.hovered();
    let idle_fill = pick(lit, theme::hover_bg(), theme::toolbar_bg());
    let fill = pick(model.filter_active, theme::accent(), idle_fill);
    let text_color = pick(model.filter_active, theme::on_accent(), theme::text());
    let idle_stroke = pick(*filter_open, theme::accent(), theme::selected_bg());
    let stroke = pick(model.filter_active, theme::accent_strong(), idle_stroke);
    paint_box(ui, filter, fill, stroke);
    let filter_text_w = (filter.width() - 8.0).max(1.0);
    center_text(
        ui,
        filter.center(),
        &model.filter_title,
        FONT_SIZE,
        text_color,
        filter_text_w,
    );
    if filter_resp.clicked() {
        *filter_open = !*filter_open;
        *scope_open &= !*filter_open;
    }
    (scope, filter)
}

pub(super) fn left_text(ui: &Ui, x: f32, y: f32, text: &str, color: Color32, max_w: f32) {
    paint_truncated(
        ui,
        Pos2::new(x, y),
        Align2::LEFT_CENTER,
        text,
        FONT_SIZE,
        color,
        max_w,
    );
}

pub(super) fn right_text(ui: &Ui, x: f32, y: f32, text: &str, color: Color32, max_w: f32) {
    paint_truncated(
        ui,
        Pos2::new(x, y),
        Align2::RIGHT_CENTER,
        text,
        FONT_SIZE,
        color,
        max_w,
    );
}

fn center_text(ui: &Ui, pos: Pos2, text: &str, size: f32, color: Color32, max_w: f32) {
    paint_truncated(ui, pos, Align2::CENTER_CENTER, text, size, color, max_w);
}

fn show_footer(ui: &mut Ui, footer: Rect, model: &EventListPanelModel) {
    if footer.height() <= 0.0 {
        return;
    }
    let left = footer.left() + PAD_X;
    let right = (footer.right() - PAD_X).max(left);
    let inner_w = (right - left).max(0.0);
    let (top, bottom) = (footer.top(), footer.bottom());
    let line = [Pos2::new(left, top), Pos2::new(right, top)];
    ui.painter()
        .line_segment(line, Stroke::new(1.0, theme::border()));
    let page_y = top + 6.0;
    let page_h = 22.0_f32.min((bottom - page_y).max(0.0));
    let btn_w = PAGE_BTN_W.min(inner_w / 2.0);
    let prev = Rect::from_min_size(Pos2::new(left, page_y), Vec2::new(btn_w, page_h));
    let next = Rect::from_min_size(Pos2::new(right - btn_w, page_y), Vec2::new(btn_w, page_h));
    if page_h > 0.0 {
        if show_page_button(
            ui,
            prev,
            "event-list:prev",
            &model.prev_label,
            model.has_prev,
        ) {
            push_action(ui.ctx(), RightSidebarAction::EventListPageMoved(-1));
        }
        if show_page_button(
            ui,
            next,
            "event-list:next",
            &model.next_label,
            model.has_next,
        ) {
            push_action(ui.ctx(), RightSidebarAction::EventListPageMoved(1));
        }
        let label_w = next.left() - prev.right() - 8.0;
        if label_w > 0.0 {
            let center = Pos2::new((prev.right() + next.left()) / 2.0, page_y + page_h / 2.0);
            center_text(
                ui,
                center,
                &model.page_label,
                FONT_SIZE,
                theme::text_muted(),
                label_w,
            );
        }
    }
    let center = Pos2::new((left + right) / 2.0, (page_y + page_h + bottom) / 2.0);
    let style = (theme::font::SMALL, theme::text_dim(), inner_w.max(1.0));
    center_text(ui, center, &model.count_label, style.0, style.1, style.2);
}

fn show_page_button(ui: &mut Ui, rect: Rect, key: &str, label: &str, enabled: bool) -> bool {
    record_rect(ui.ctx(), key.to_owned(), rect);
    let id = Id::unique(("lumino.right-sidebar.event-list.page", key));
    let sense = pick(enabled, Sense::click(), Sense::hover());
    let response = ui.interact(rect, id, sense);
    let hover_fill = pick(
        enabled && response.hovered(),
        theme::hover_bg(),
        theme::toolbar_bg(),
    );
    paint_box(ui, rect, hover_fill, theme::selected_bg());
    let color = pick(enabled, theme::text(), theme::text_dim());
    let max_w = (rect.width() - 8.0).max(1.0);
    center_text(ui, rect.center(), label, FONT_SIZE, color, max_w);
    enabled && response.clicked()
}

fn show_scope_popup(ctx: &Context, btn: Rect, model: &EventListPanelModel) -> (bool, Rect) {
    let choices = &model.scope_choices;
    if choices.is_empty() {
        return (false, Rect::NOTHING);
    }
    let width = btn.width().max(1.0);
    let list_h = (choices.len() as f32 * SCOPE_CHOICE_H).min(SCOPE_POPUP_MAX_H);
    let mut picked = false;
    let area_rect = Rect::from_min_size(
        Pos2::new(btn.left(), btn.bottom() + 2.0),
        Vec2::new(width, list_h + POPUP_PAD * 2.0),
    );
    let popup = popup_area(
        ctx,
        "lumino.event-list.scope-popup",
        area_rect,
        |ui, inner| {
            let child = UiBuilder::new()
                .max_rect(inner)
                .layout(Layout::top_down(egui::Align::Min));
            let mut list = ui.new_child(child);
            list.spacing_mut().item_spacing = Vec2::ZERO;
            let row_size = Vec2::new(inner.width().max(1.0), SCOPE_CHOICE_H);
            egui::ScrollArea::vertical()
                .id_salt("lumino.event-list.scope-list")
                .max_height(list_h)
                .auto_shrink([false, false])
                .show_rows(&mut list, SCOPE_CHOICE_H, choices.len(), |ui, range| {
                    for index in range {
                        let Some(choice) = choices.get(index) else {
                            continue;
                        };
                        let (rect, _) = ui.allocate_exact_size(row_size, Sense::hover());
                        let selected = choice.scope == model.scope;
                        record_rect(ui.ctx(), format!("event-list:scope-choice:{index}"), rect);
                        let sid = Id::unique(("lumino.event-list.scope-choice", index));
                        let resp = ui.interact(rect, sid, Sense::click());
                        let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
                        if selected {
                            ui.painter().rect_filled(
                                rect,
                                CornerRadius::same(2),
                                theme::selected_bg(),
                            );
                        } else if resp.hovered() {
                            ui.painter().rect_filled(
                                rect,
                                CornerRadius::same(2),
                                theme::hover_bg(),
                            );
                        }
                        let color = pick(selected, theme::text(), theme::text_on_weak());
                        let max_w = (rect.width() - 12.0).max(1.0);
                        let label = &choice.label;
                        left_text(ui, rect.left() + 6.0, rect.center().y, label, color, max_w);
                        if resp.clicked() {
                            let act = RightSidebarAction::EventListScopeChanged(choice.scope);
                            push_action(ui.ctx(), act);
                            picked = true;
                        }
                    }
                });
        },
    );
    (picked, popup)
}

fn show_filter_popup(ctx: &Context, panel: Rect, btn: Rect, model: &EventListPanelModel) -> Rect {
    if model.filter_items.is_empty() {
        return Rect::NOTHING;
    }
    let width = (panel.width() - PAD_X * 2.0).max(1.0);
    let separators = model
        .filter_items
        .iter()
        .filter(|item| item.separator_before)
        .count();
    let items_h = model.filter_items.len() as f32 * FILTER_ITEM_H;
    let height = POPUP_PAD * 2.0 + items_h + separators as f32 * FILTER_SEP_H;
    let popup_x = (btn.right() - width).max(panel.left() + PAD_X);
    let pos = Pos2::new(popup_x, btn.bottom() + 2.0);
    let area = Rect::from_min_size(pos, Vec2::new(width, height));
    popup_area(ctx, "lumino.event-list.filter-popup", area, |ui, inner| {
        let mut y = inner.top();
        for (index, item) in model.filter_items.iter().enumerate() {
            if item.separator_before {
                let ly = y + FILTER_SEP_H / 2.0;
                let line = [Pos2::new(inner.left(), ly), Pos2::new(inner.right(), ly)];
                ui.painter()
                    .line_segment(line, Stroke::new(1.0, theme::border()));
                y += FILTER_SEP_H;
            }
            let size = Vec2::new(inner.width().max(1.0), FILTER_ITEM_H);
            let rect = Rect::from_min_size(Pos2::new(inner.left(), y), size);
            record_rect(ui.ctx(), format!("event-list:filter:{:?}", item.kind), rect);
            let id = Id::unique(("lumino.event-list.filter-item", index));
            let response = ui.interact(rect, id, Sense::click());
            let response = response.on_hover_cursor(CursorIcon::PointingHand);
            if response.hovered() {
                ui.painter()
                    .rect_filled(rect, CornerRadius::same(2), theme::hover_bg());
            }
            let center = Pos2::new(rect.left() + 12.0, rect.center().y);
            paint_checkbox(ui, center, item.checked);
            let max_w = (rect.width() - 28.0).max(1.0);
            let pos = Pos2::new(rect.left() + 24.0, rect.center().y);
            left_text(ui, pos.x, pos.y, &item.label, theme::text(), max_w);
            if response.clicked() {
                let kind = item.kind;
                let enable = !item.checked;
                let act = RightSidebarAction::EventListFilterToggled {
                    kind,
                    enabled: enable,
                };
                push_action(ui.ctx(), act);
            }
            y += FILTER_ITEM_H;
        }
    })
}

fn paint_checkbox(ui: &Ui, center: Pos2, checked: bool) {
    let box_rect = Rect::from_center_size(center, Vec2::splat(12.0));
    let fill = pick(checked, theme::accent(), theme::base_bg());
    let stroke = pick(checked, theme::accent_strong(), theme::selected_bg());
    ui.painter()
        .rect_filled(box_rect, CornerRadius::same(2), fill);
    let stroke = Stroke::new(1.0, stroke);
    ui.painter()
        .rect_stroke(box_rect, CornerRadius::same(2), stroke, StrokeKind::Inside);
    if checked {
        let start = Pos2::new(box_rect.left() + 2.5, center.y);
        let down = Pos2::new(box_rect.left() + 5.0, center.y + 2.5);
        let end = Pos2::new(box_rect.right() - 2.5, center.y - 2.5);
        let stroke = Stroke::new(1.5, theme::on_accent());
        ui.painter().line_segment([start, down], stroke);
        ui.painter().line_segment([down, end], stroke);
    }
}

fn pick<T>(condition: bool, on: T, off: T) -> T {
    if condition { on } else { off }
}

fn paint_box(ui: &Ui, rect: Rect, fill: Color32, stroke: Color32) {
    ui.painter().rect_filled(rect, CornerRadius::same(4), fill);
    let stroke = Stroke::new(1.0, stroke);
    ui.painter()
        .rect_stroke(rect, CornerRadius::same(4), stroke, StrokeKind::Inside);
}

fn popup_area(ctx: &Context, id: &str, rect: Rect, add: impl FnOnce(&mut Ui, Rect)) -> Rect {
    let area = egui::Area::new(Id::unique(id))
        .order(egui::Order::Foreground)
        .fixed_pos(rect.min)
        .show(ctx, |ui| {
            let (popup, _) = ui.allocate_exact_size(rect.size(), Sense::hover());
            paint_box(ui, popup, theme::toolbar_bg(), theme::border());
            let _ = ui.interact(popup, ui.scope_id().with("bg"), Sense::click());
            add(ui, popup.shrink(POPUP_PAD));
            popup
        });
    area.inner
}

fn read_flag(ctx: &Context, id: &str) -> bool {
    ctx.data(|data| data.get_temp::<bool>(Id::unique(id)))
        .unwrap_or(false)
}

fn write_flag(ctx: &Context, id: &str, value: bool) {
    ctx.data_mut(|data| data.insert_temp(Id::unique(id), value));
}
