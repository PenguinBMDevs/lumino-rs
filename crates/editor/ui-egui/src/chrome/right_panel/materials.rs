//! 右侧栏「素材库」面板渲染。
//!
//! 结构对齐生产 `right_sidebar/materials_view.rs`：
//! - 内容内边距 8、列间距 8；标题 14px、小标题 12px；
//! - 「添加素材」全宽主色按钮（`primary.weak` 底 / 悬停 `primary.base`）；
//! - 素材条目 `background.weaker` 底、圆角 4、内边距 `[6,8]`，名称 12px；
//! - 右键上下文菜单为模板文字行式（实测宽），落在鼠标东南 16px，
//!   贴近面板右/下缘时翻转到另一侧；
//! - 悬停提示显示名称 / 作者 / 位置 / 轨道数 / 来源。

use egui::{Align2, CornerRadius, FontId, Id, Layout, Margin, Pos2, Rect, Sense, Stroke, Vec2};

mod ctx;

use super::super::model::{
    MaterialItemModel, MaterialMenuEntryModel, MaterialMenuKind, MaterialsPanelModel,
};
use super::widgets;
use super::{RightSidebarAction, push_action, record_rect};
use crate::icons::IconCache;
use crate::theme;

const PAD: f32 = 8.0;
const GAP: f32 = 8.0;
const HEADER_H: f32 = 20.0;
const BUTTON_H: f32 = 28.0;
const MENU_PAD: f32 = 4.0;
const MENU_GAP: f32 = 2.0;
const MENU_ITEM_H: f32 = 24.0;
const SECTION_H: f32 = 18.0;
const SECTION_GAP: f32 = 4.0;
const ITEM_H: f32 = 27.0;
const ITEM_GAP: f32 = 2.0;
const ITEM_PAD_X: f32 = 8.0;

fn content_height(model: &MaterialsPanelModel) -> f32 {
    let mut height = PAD * 2.0 + HEADER_H + GAP + BUTTON_H;
    if let Some(items) = &model.add_menu {
        height += MENU_GAP
            + MENU_PAD * 2.0
            + items.len() as f32 * MENU_ITEM_H
            + items.len().saturating_sub(1) as f32 * MENU_GAP;
    }
    height += GAP;
    if model.placeholder.is_some() {
        height += 18.0;
    }
    for section in &model.sections {
        height += SECTION_H + SECTION_GAP;
        height += section.entries.len() as f32 * (ITEM_H + ITEM_GAP);
        height += GAP;
    }
    height
}

/// 绘制面板（`rect` = 手柄右侧的内容区）。
pub(super) fn show(
    ui: &mut egui::Ui,
    rect: Rect,
    model: &MaterialsPanelModel,
    icons: &mut IconCache,
) {
    let total = content_height(model);
    widgets::scroll_body(
        ui,
        rect,
        "lumino.right-sidebar.materials",
        total,
        |ui, content| draw_panel(ui, content, model, icons),
    );
}

fn draw_panel(ui: &mut egui::Ui, rect: Rect, model: &MaterialsPanelModel, icons: &mut IconCache) {
    let left = rect.left() + PAD;
    let right = rect.right() - PAD;
    let width = (right - left).max(0.0);
    let mut y = rect.top() + PAD;

    // 标题。
    draw_header(ui, left, y, width, &model.title);
    y += HEADER_H + GAP;

    // 添加素材按钮。
    draw_add_button(ui, left, y, width, &model.add_label);
    y += BUTTON_H;

    // 添加下拉菜单（贴着按钮、面板底色）。
    if let Some(items) = &model.add_menu {
        y += MENU_GAP;
        y += draw_add_menu(ui, left, y, width, items);
    }
    y += GAP;

    // 列表占位 / 分区。
    draw_sections(ui, rect, model, y, left, width);

    if let Some(menu) = &model.context_menu {
        ctx::draw(ui, rect, menu, model, icons);
    }
}

/// 面板标题。
fn draw_header(ui: &mut egui::Ui, left: f32, y: f32, width: f32, title: &str) {
    ui.painter().text(
        Pos2::new(left, y + HEADER_H / 2.0),
        Align2::LEFT_CENTER,
        crate::text::truncate_to_width(ui, title, theme::font::LABEL, width),
        FontId::proportional(theme::font::LABEL),
        theme::text_on_weak(),
    );
}

/// 「添加素材」按钮。
fn draw_add_button(ui: &mut egui::Ui, left: f32, y: f32, width: f32, label: &str) {
    let add = Rect::from_min_size(Pos2::new(left, y), Vec2::new(width, BUTTON_H));
    record_rect(ui.ctx(), "material:add".to_owned(), add);
    let response = ui.interact(add, Id::unique("material-add"), Sense::click());
    ui.painter().rect_filled(
        add,
        CornerRadius::same(4),
        if response.hovered() {
            theme::accent()
        } else {
            theme::accent_dark()
        },
    );
    ui.painter().text(
        add.center(),
        Align2::CENTER_CENTER,
        crate::text::truncate_to_width(ui, label, theme::font::BODY, (add.width() - 12.0).max(1.0)),
        FontId::proportional(theme::font::BODY),
        theme::text(),
    );
    if response.clicked() {
        push_action(ui.ctx(), RightSidebarAction::MaterialAdd);
    }
}

/// 添加下拉菜单（贴着按钮、面板底色）；返回菜单面板高度。
fn draw_add_menu(
    ui: &mut egui::Ui,
    left: f32,
    y: f32,
    width: f32,
    items: &[MaterialMenuEntryModel],
) -> f32 {
    let panel_h = MENU_PAD * 2.0
        + items.len() as f32 * MENU_ITEM_H
        + items.len().saturating_sub(1) as f32 * MENU_GAP;
    let panel = Rect::from_min_size(Pos2::new(left, y), Vec2::new(width, panel_h));
    ui.painter()
        .rect_filled(panel, CornerRadius::same(4), theme::toolbar_bg());
    let mut item_y = panel.top() + MENU_PAD;
    for entry in items {
        let inner = Rect::from_min_size(
            Pos2::new(left + MENU_PAD, item_y),
            Vec2::new(width - MENU_PAD * 2.0, MENU_ITEM_H),
        );
        let key = match entry.kind {
            MaterialMenuKind::DownloadFromWeb => "material:menu:download",
            MaterialMenuKind::ImportFromLocal => "material:menu:local",
        };
        record_rect(ui.ctx(), key.to_owned(), inner);
        let response = ui.interact(inner, Id::unique(key), Sense::click());
        if response.hovered() {
            ui.painter()
                .rect_filled(inner, CornerRadius::same(4), theme::base_bg());
        }
        ui.painter().text(
            Pos2::new(inner.left() + 6.0, inner.center().y),
            Align2::LEFT_CENTER,
            crate::text::truncate_to_width(ui, &entry.label, 12.0, (inner.width() - 12.0).max(1.0)),
            FontId::proportional(12.0),
            theme::text(),
        );
        if response.clicked() {
            push_action(ui.ctx(), RightSidebarAction::MaterialMenu(entry.kind));
        }
        item_y += MENU_ITEM_H + MENU_GAP;
    }
    panel_h
}

/// 列表占位与各分区条目。
fn draw_sections(
    ui: &mut egui::Ui,
    content: Rect,
    model: &MaterialsPanelModel,
    top: f32,
    left: f32,
    width: f32,
) {
    let mut y = top;
    if let Some(placeholder) = &model.placeholder {
        ui.painter().text(
            Pos2::new(left, y + 9.0),
            Align2::LEFT_CENTER,
            crate::text::truncate_to_width(ui, placeholder, 12.0, width),
            FontId::proportional(12.0),
            theme::text_muted(),
        );
        y += 18.0;
    }
    for section in &model.sections {
        ui.painter().text(
            Pos2::new(left, y + SECTION_H / 2.0),
            Align2::LEFT_CENTER,
            crate::text::truncate_to_width(ui, &section.label, 12.0, width),
            FontId::proportional(12.0),
            theme::text_muted(),
        );
        y += SECTION_H + SECTION_GAP;
        for item in &section.entries {
            draw_item(
                ui,
                content,
                left,
                y,
                width,
                item,
                model.context_menu.is_none(),
                &model.rename_placeholder,
            );
            y += ITEM_H + ITEM_GAP;
        }
        y += GAP;
    }
}

/// 单个素材条目。
#[allow(clippy::too_many_arguments)]
fn draw_item(
    ui: &mut egui::Ui,
    content: Rect,
    left: f32,
    y: f32,
    width: f32,
    item: &MaterialItemModel,
    menu_closed: bool,
    rename_placeholder: &str,
) {
    let rect = Rect::from_min_size(Pos2::new(left, y), Vec2::new(width, ITEM_H));
    record_rect(ui.ctx(), format!("material:item:{}", item.index), rect);
    ui.painter()
        .rect_filled(rect, CornerRadius::same(4), theme::route_bar_bg());

    if let Some(buffer) = &item.renaming {
        draw_rename(ui, rect, item.index, buffer, rename_placeholder);
        return;
    }

    let color = if item.valid {
        theme::text_on_weak()
    } else {
        theme::text_dim()
    };
    ui.painter().text(
        Pos2::new(left + ITEM_PAD_X, rect.center().y),
        Align2::LEFT_CENTER,
        crate::text::truncate_to_width(ui, &item.name, 12.0, (width - ITEM_PAD_X * 2.0).max(1.0)),
        FontId::proportional(12.0),
        color,
    );

    let hover = ui.interact(
        rect,
        Id::unique(("material-item", item.index)),
        Sense::hover(),
    );
    if !item.tooltip.is_empty() {
        hover.on_hover_ui(|ui| {
            ui.set_max_width(280.0);
            for line in &item.tooltip {
                ui.label(
                    egui::RichText::new(line)
                        .size(10.0)
                        .color(crate::theme::text()),
                );
            }
        });
    }

    // 有效素材：按下即开始拖出；右键打开上下文菜单。无效素材不可交互。
    // 菜单打开期间：主键按下仍不开始拖出（先由模板外点关闭处理），但副键
    // 必须放行——在别条素材上继续右键要在新位置重开并换目标（与卷帘一致）。
    if !item.valid {
        return;
    }
    if menu_closed && widgets::pressed_in(ui, rect, egui::PointerButton::Primary) {
        push_action(
            ui.ctx(),
            RightSidebarAction::MaterialDragStarted(item.index),
        );
    } else if widgets::pressed_in(ui, rect, egui::PointerButton::Secondary)
        && let Some(pointer) = widgets::pointer_pos(ui)
    {
        push_action(
            ui.ctx(),
            RightSidebarAction::MaterialContextMenuOpened {
                index: item.index,
                x: pointer.x - content.left(),
                y: pointer.y - content.top(),
            },
        );
    }
}

/// 重命名编辑态：输入框、占位提示与提交 / 取消。
fn draw_rename(
    ui: &mut egui::Ui,
    rect: Rect,
    index: usize,
    buffer: &str,
    rename_placeholder: &str,
) {
    let input_rect = rect.shrink2(Vec2::new(ITEM_PAD_X, 3.0));
    record_rect(ui.ctx(), format!("material:rename:{}", index), input_rect);
    ui.painter().rect(
        input_rect,
        CornerRadius::same(2),
        theme::base_bg(),
        Stroke::new(1.0, theme::selected_bg()),
        egui::StrokeKind::Inside,
    );
    let mut text = buffer.to_owned();
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(input_rect.shrink2(Vec2::new(4.0, 0.0)))
            .layout(Layout::left_to_right(egui::Align::Center)),
    );
    let response = child
        .push_id(("material-rename", index), |ui| {
            ui.add(
                egui::TextEdit::singleline(&mut text)
                    .frame(egui::Frame::NONE)
                    .margin(Margin::ZERO)
                    .font(FontId::proportional(12.0))
                    .text_color(theme::text())
                    .hint_text(
                        egui::RichText::new(rename_placeholder)
                            .size(12.0)
                            .color(theme::text_dim()),
                    )
                    .desired_width(f32::INFINITY),
            )
        })
        .inner;
    if response.changed() {
        push_action(ui.ctx(), RightSidebarAction::MaterialRenameInput(text));
    }
    if response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
        push_action(ui.ctx(), RightSidebarAction::MaterialRenameConfirmed);
    }
}
