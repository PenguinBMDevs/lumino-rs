//! 事件列表行右键上下文菜单：覆盖背板 + 文本竖排面板（仿素材库菜单）。
//!
//! 菜单状态由生产侧持有（`EventListPanelModel::context_menu`），这里只负责
//! 按面板局部快照定位、绘制与命中；条目点击 / 关闭经 `RightSidebarAction` 回传。

use egui::{Color32, CornerRadius, Id, Pos2, Rect, Sense, Stroke, Ui, Vec2};

use super::super::super::model::{EventListContextMenuModel, EventListMenuItemKind};
use super::super::{RightSidebarAction, push_action, record_rect};
use super::left_text;
use crate::theme;

const MENU_W: f32 = 132.0;
const MENU_PAD: f32 = 4.0;
const ITEM_H: f32 = 24.0;
const ITEM_GAP: f32 = 2.0;
const OFFSET: f32 = 4.0;
const TEXT_PAD_X: f32 = 10.0;

const MENU_BG: Color32 = Color32::from_rgba_premultiplied(15, 15, 20, 245);
const ITEM_HOVER: Color32 = Color32::from_rgba_premultiplied(255, 255, 255, 31);

fn menu_height(count: usize) -> f32 {
    MENU_PAD * 2.0 + count as f32 * ITEM_H + count.saturating_sub(1) as f32 * ITEM_GAP
}

fn kind_key(kind: EventListMenuItemKind) -> &'static str {
    match kind {
        EventListMenuItemKind::Cut => "cut",
        EventListMenuItemKind::Copy => "copy",
        EventListMenuItemKind::Paste => "paste",
        EventListMenuItemKind::Delete => "delete",
        EventListMenuItemKind::BatchEdit => "batch-edit",
    }
}

/// 绘制菜单：面板内条目点击回传条目动作；点面板外空白 / Esc 回传关闭。
pub(super) fn draw(ui: &mut Ui, content: Rect, menu: &EventListContextMenuModel) {
    record_rect(ui.ctx(), "event-list:ctx:backdrop".to_owned(), content);
    let backdrop = ui.interact(
        content,
        Id::unique("event-list-ctx-backdrop"),
        Sense::click(),
    );

    // 定位：默认右下方，贴近右/下缘翻转到另一侧（与素材库菜单同策略）。
    let height = menu_height(menu.items.len());
    let x = if menu.x + MENU_W + OFFSET * 2.0 <= content.width() {
        content.left() + menu.x + OFFSET
    } else {
        (content.left() + menu.x - MENU_W - OFFSET).max(content.left())
    };
    let y = if menu.y + height + OFFSET * 2.0 <= content.height() {
        content.top() + menu.y + OFFSET
    } else {
        (content.top() + menu.y - height - OFFSET).max(content.top())
    };
    let panel = Rect::from_min_size(Pos2::new(x, y), Vec2::new(MENU_W, height));
    record_rect(ui.ctx(), "event-list:ctx:panel".to_owned(), panel);
    ui.painter()
        .rect_filled(panel, CornerRadius::same(8), MENU_BG);
    ui.painter().rect_stroke(
        panel,
        CornerRadius::same(8),
        Stroke::new(1.0, theme::border()),
        egui::StrokeKind::Inside,
    );

    let mut clicked = None;
    let mut item_y = panel.top() + MENU_PAD;
    for (index, item) in menu.items.iter().enumerate() {
        let rect = Rect::from_min_size(
            Pos2::new(panel.left() + MENU_PAD, item_y),
            Vec2::new(MENU_W - MENU_PAD * 2.0, ITEM_H),
        );
        record_rect(
            ui.ctx(),
            format!("event-list:ctx:item:{}", kind_key(item.kind)),
            rect,
        );
        let response = ui.interact(
            rect,
            Id::unique(("event-list-ctx-item", index)),
            if item.enabled {
                Sense::click()
            } else {
                Sense::hover()
            },
        );
        if item.enabled && response.hovered() {
            ui.painter()
                .rect_filled(rect, CornerRadius::same(4), ITEM_HOVER);
        }
        let color = if item.enabled {
            theme::text()
        } else {
            theme::text_dim()
        };
        left_text(
            ui,
            rect.left() + TEXT_PAD_X,
            rect.center().y,
            &item.label,
            color,
            (rect.width() - TEXT_PAD_X * 2.0).max(1.0),
        );
        let hit = item.enabled && response.clicked();
        if !item.enabled && !item.hint.is_empty() {
            response.on_hover_text(&item.hint);
        }
        if hit {
            clicked = Some(item.kind);
        }
        item_y += ITEM_H + ITEM_GAP;
    }

    let escape = ui.input(|i| i.key_pressed(egui::Key::Escape));
    let backdrop_outside = backdrop.clicked()
        && ui
            .input(|i| i.pointer.interact_pos())
            .is_some_and(|pos| !panel.contains(pos));
    if let Some(kind) = clicked {
        push_action(
            ui.ctx(),
            RightSidebarAction::EventListContextMenuItemClicked(kind),
        );
    } else if escape || backdrop_outside {
        push_action(ui.ctx(), RightSidebarAction::EventListContextMenuClosed);
    }
}
