//! 事件列表行右键菜单：文字行式（经通用模板 [`crate::context_menu`]）。
//!
//! 菜单状态由生产侧持有（条目 / 坐标快照）；本文件只负责条目适配
//! （种类 → 图标与记录键）与动作映射，绘制/关闭/键盘全部走模板，
//! 与钢琴卷帘右键菜单行为与样式完全一致。

use egui::{Pos2, Rect, Ui};

use super::super::super::model::{
    EventListContextMenuModel, EventListInsertPosition, EventListMenuItemKind,
    EventListMenuItemModel,
};
use super::super::{RightSidebarAction, push_action};
use crate::context_menu::{MenuItemSpec, MenuMode, MenuOutcome, MenuRequest, OFFSET};
use crate::icons::{Icon, IconCache};

fn kind_key(kind: EventListMenuItemKind) -> &'static str {
    match kind {
        EventListMenuItemKind::Cut => "cut",
        EventListMenuItemKind::Copy => "copy",
        EventListMenuItemKind::Paste => "paste",
        EventListMenuItemKind::Delete => "delete",
        EventListMenuItemKind::Insert => "insert",
        EventListMenuItemKind::InsertBefore => "insert-before",
        EventListMenuItemKind::InsertAfter => "insert-after",
        EventListMenuItemKind::BatchEdit => "batch-edit",
    }
}

fn kind_icon(kind: EventListMenuItemKind) -> Option<Icon> {
    // 子项纯文字行（子面板内不再叠图标列）；父项用 Plus 表「新增」。
    match kind {
        EventListMenuItemKind::Cut => Some(Icon::ContextMenuCut),
        EventListMenuItemKind::Copy => Some(Icon::ContextMenuCopy),
        EventListMenuItemKind::Paste => Some(Icon::ContextMenuPaste),
        EventListMenuItemKind::Delete => Some(Icon::ContextMenuDelete),
        EventListMenuItemKind::Insert => Some(Icon::Plus),
        EventListMenuItemKind::InsertBefore | EventListMenuItemKind::InsertAfter => None,
        EventListMenuItemKind::BatchEdit => Some(Icon::PencilOutline),
    }
}

/// 插入子项种类 → 位置（非插入子项返回 `None`，适配器据此决定回传通道）。
fn insert_position(kind: EventListMenuItemKind) -> Option<EventListInsertPosition> {
    match kind {
        EventListMenuItemKind::InsertBefore => Some(EventListInsertPosition::Before),
        EventListMenuItemKind::InsertAfter => Some(EventListInsertPosition::After),
        _ => None,
    }
}

/// 条目模型 → 模板条目（子菜单递归一层；子项自身的 submenu 应为空）。
fn to_spec(item: &EventListMenuItemModel) -> MenuItemSpec {
    let spec = MenuItemSpec::new(
        item.label.clone(),
        kind_icon(item.kind),
        item.enabled,
        item.hint.clone(),
    )
    .with_record_key(format!("event-list:ctx:item:{}", kind_key(item.kind)));
    if item.submenu.is_empty() {
        spec
    } else {
        spec.with_submenu(item.submenu.iter().map(to_spec).collect())
    }
}

/// 绘制右键菜单；条目点击 / 关闭（背板 / Esc）经动作通道回传生产侧。
///
/// `origin` = 行区（body）矩形：菜单坐标（`menu.x/y`）在打开时按它快照，
/// 绘制原点必须与快照基一致；`available` = 整面板（外点关闭与翻转范围）。
pub(super) fn draw(
    ui: &mut Ui,
    origin: Rect,
    available: Rect,
    menu: &EventListContextMenuModel,
    icons: &mut IconCache,
) {
    let groups = vec![menu.items.iter().map(to_spec).collect::<Vec<_>>()];
    let req = MenuRequest {
        position: Pos2::new(origin.left() + menu.x, origin.top() + menu.y),
        available,
        groups: &groups,
        mode: MenuMode::Text,
        salt: "lumino.event-list.ctx",
        offset: OFFSET,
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
        Some(MenuOutcome::SubmenuClicked { parent, child }) => {
            // 子项点击走专属插入通道（不复用条目通道，避免父项 kind 误投）。
            let position = menu
                .items
                .get(parent)
                .and_then(|item| item.submenu.get(child))
                .and_then(|item| insert_position(item.kind));
            if let Some(position) = position {
                push_action(
                    ui.ctx(),
                    RightSidebarAction::EventListContextMenuInsertClicked(position),
                );
            }
        }
        Some(MenuOutcome::Closed) => {
            push_action(ui.ctx(), RightSidebarAction::EventListContextMenuClosed);
        }
        None => {}
    }
}
