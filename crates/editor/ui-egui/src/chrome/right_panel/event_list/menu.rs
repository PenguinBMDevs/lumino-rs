//! 事件列表行右键菜单：文字行式（经通用模板 [`crate::context_menu`]）。
//!
//! 菜单状态由生产侧持有（条目 / 坐标快照）；本文件只负责条目适配
//! （种类 → 图标与记录键）与动作映射，绘制/关闭/键盘全部走模板，
//! 与钢琴卷帘右键菜单行为与样式完全一致。

use egui::{Pos2, Rect, Ui};

use super::super::super::model::{EventListContextMenuModel, EventListMenuItemKind};
use super::super::{RightSidebarAction, push_action};
use crate::context_menu::{MenuItemSpec, MenuMode, MenuOutcome, MenuRequest};
use crate::icons::{Icon, IconCache};

fn kind_key(kind: EventListMenuItemKind) -> &'static str {
    match kind {
        EventListMenuItemKind::Cut => "cut",
        EventListMenuItemKind::Copy => "copy",
        EventListMenuItemKind::Paste => "paste",
        EventListMenuItemKind::Delete => "delete",
        EventListMenuItemKind::BatchEdit => "batch-edit",
    }
}

fn kind_icon(kind: EventListMenuItemKind) -> Icon {
    match kind {
        EventListMenuItemKind::Cut => Icon::ContextMenuCut,
        EventListMenuItemKind::Copy => Icon::ContextMenuCopy,
        EventListMenuItemKind::Paste => Icon::ContextMenuPaste,
        EventListMenuItemKind::Delete => Icon::ContextMenuDelete,
        EventListMenuItemKind::BatchEdit => Icon::PencilOutline,
    }
}

/// 绘制右键菜单；条目点击 / 关闭（背板 / Esc）经动作通道回传生产侧。
pub(super) fn draw(
    ui: &mut Ui,
    rect: Rect,
    menu: &EventListContextMenuModel,
    icons: &mut IconCache,
) {
    let groups = vec![
        menu.items
            .iter()
            .map(|item| {
                MenuItemSpec::new(
                    item.label.clone(),
                    Some(kind_icon(item.kind)),
                    item.enabled,
                    item.hint.clone(),
                )
                .with_record_key(format!("event-list:ctx:item:{}", kind_key(item.kind)))
            })
            .collect::<Vec<_>>(),
    ];
    let req = MenuRequest {
        position: Pos2::new(rect.left() + menu.x, rect.top() + menu.y),
        available: rect,
        groups: &groups,
        mode: MenuMode::Text,
        salt: "lumino.event-list.ctx",
        offset: 4.0,
        panel_record_key: Some("event-list:ctx:panel"),
        backdrop_record_key: Some("event-list:ctx:backdrop"),
    };
    match crate::context_menu::show(ui, icons, &req) {
        Some(MenuOutcome::Clicked(index)) => {
            if let Some(item) = menu.items.get(index) {
                push_action(
                    ui.ctx(),
                    RightSidebarAction::EventListContextMenuItemClicked(item.kind),
                );
            }
        }
        Some(MenuOutcome::Closed) => {
            push_action(ui.ctx(), RightSidebarAction::EventListContextMenuClosed);
        }
        None => {}
    }
}
