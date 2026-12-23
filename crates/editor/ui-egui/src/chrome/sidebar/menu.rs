//! 左侧栏右键菜单：图标列式（经通用模板 [`crate::context_menu`]）。
//!
//! 菜单由生产状态驱动（`SidebarModel::context_menu` / `panel_menu`）；
//! 本文件只负责把模型条目快照成模板请求并映射回 `SidebarMenuAction`。
//! 几何与 上一代 一致：面板宽 56（40px 图标钮 + 两侧 8 内边距）、圆角 8、
//! 深底由模板统一（含键盘焦点 / 外点关闭 / Esc，行为与其他右键菜单一致）。

use egui::{Pos2, Rect};

use super::super::{SidebarMenuEntry, SidebarPanelMenuModel, SidebarTrackMenuModel};
use super::panel_action::{self, SidebarMenuAction};
use crate::context_menu::{MenuItemSpec, MenuMode, MenuOutcome, MenuRequest};
use crate::icons::IconCache;

/// 面板宽（40 钮宽 + 两侧 8 内边距，与模板图标列几何一致）。
const MENU_W: f32 = 56.0;

fn specs(entries: &[SidebarMenuEntry]) -> Vec<Vec<MenuItemSpec>> {
    vec![
        entries
            .iter()
            .map(|entry| {
                MenuItemSpec::new(entry.label.clone(), Some(entry.icon), true, String::new())
            })
            .collect(),
    ]
}

/// 音轨行菜单：右对齐到面板内容右边界 −8，纵向对齐到该行上方 +8。
///
/// `content` = 面板内容矩形（同时作模板可用区：贴边翻转钳入其内），
/// `anchor` = 目标行矩形。
pub(super) fn track_menu(
    ui: &egui::Ui,
    content: Rect,
    anchor: Rect,
    model: &SidebarTrackMenuModel,
    icons: &mut IconCache,
) -> Option<SidebarMenuAction> {
    let groups = specs(&model.entries);
    let req = MenuRequest {
        position: Pos2::new(content.right() - 8.0 - MENU_W - 8.0, anchor.top()),
        available: content,
        groups: &groups,
        mode: MenuMode::IconColumn,
        salt: "lumino.sidebar.track-menu",
        offset: 8.0,
        panel_record_key: None,
        backdrop_record_key: None,
    };
    match crate::context_menu::show(ui, icons, &req) {
        Some(MenuOutcome::Clicked(index)) => Some(SidebarMenuAction::TrackItem {
            track_id: model.track_id,
            index,
        }),
        Some(MenuOutcome::Closed) => Some(SidebarMenuAction::CloseTrackMenu),
        None => None,
    }
}

/// 面板空白菜单：右对齐、纵向贴触发点 +4（触发点为窗口坐标）。
pub(super) fn panel_menu(
    ui: &egui::Ui,
    content: Rect,
    model: &SidebarPanelMenuModel,
    icons: &mut IconCache,
) -> Option<SidebarMenuAction> {
    let groups = specs(&model.entries);
    let req = MenuRequest {
        position: Pos2::new(content.right() - 4.0 - MENU_W - 4.0, model.pos.y),
        available: content,
        groups: &groups,
        mode: MenuMode::IconColumn,
        salt: "lumino.sidebar.panel-menu",
        offset: 4.0,
        panel_record_key: None,
        backdrop_record_key: None,
    };
    match crate::context_menu::show(ui, icons, &req) {
        Some(MenuOutcome::Clicked(index)) => Some(SidebarMenuAction::PanelItem(index)),
        Some(MenuOutcome::Closed) => Some(SidebarMenuAction::ClosePanelMenu),
        None => None,
    }
}

/// 便捷：把菜单动作写进通道（供 `track_list` 调用）。
pub(super) fn emit(ctx: &egui::Context, action: Option<SidebarMenuAction>) {
    if let Some(action) = action {
        panel_action::push_menu_action(ctx, action);
    }
}
