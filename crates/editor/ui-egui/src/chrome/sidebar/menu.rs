//! 左侧栏右键菜单：文字行式（经通用模板 [`crate::context_menu`]，与钢琴卷帘一致）。
//!
//! 菜单由生产状态驱动（`SidebarModel::context_menu` / `panel_menu`）；
//! 本文件只负责把模型条目快照成模板请求并映射回 `SidebarMenuAction`。
//! 面板宽按文案实测、右对齐到内容右缘（轨菜单 −8 / 面板菜单 −4），
//! 键盘焦点 / 外点关闭 / Esc / 贴边翻转全部由模板统一。

use egui::{Pos2, Rect};

use super::super::{SidebarMenuEntry, SidebarPanelMenuModel, SidebarTrackMenuModel};
use super::panel_action::{self, SidebarMenuAction};
use crate::context_menu::{MenuItemSpec, MenuMode, MenuOutcome, MenuRequest};
use crate::icons::IconCache;

fn specs(entries: &[SidebarMenuEntry], record_prefix: &str) -> Vec<Vec<MenuItemSpec>> {
    vec![
        entries
            .iter()
            .enumerate()
            .map(|(index, entry)| {
                MenuItemSpec::new(entry.label.clone(), Some(entry.icon), true, String::new())
                    .with_record_key(format!("{record_prefix}:item:{index}"))
            })
            .collect(),
    ]
}

/// 音轨行菜单：右对齐到面板内容右边界 −8，纵向对齐到该行上方 +8。
///
/// `content` = 面板内容矩形（同时作模板可用区：贴边翻转钳入其内），
/// `anchor` = 目标行矩形。右对齐手法：锚点取右缘 −8 处、offset 8，
/// 模板钳位上界把面板右缘顶齐到右缘 −8。
pub(super) fn track_menu(
    ui: &egui::Ui,
    content: Rect,
    anchor: Rect,
    model: &SidebarTrackMenuModel,
    icons: &mut IconCache,
) -> Option<SidebarMenuAction> {
    let groups = specs(&model.entries, "sidebar-track-menu");
    let req = MenuRequest {
        position: Pos2::new(content.right() - 8.0, anchor.top()),
        available: content,
        groups: &groups,
        mode: MenuMode::Text,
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
    let groups = specs(&model.entries, "sidebar-panel-menu");
    let req = MenuRequest {
        position: Pos2::new(content.right() - 4.0, model.pos.y),
        available: content,
        groups: &groups,
        mode: MenuMode::Text,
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
