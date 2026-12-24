//! 左侧栏右键菜单：文字行式（经通用模板 [`crate::context_menu`]，与钢琴卷帘一致）。
//!
//! 菜单由生产状态驱动（`SidebarModel::context_menu` / `panel_menu`）；
//! 本文件只负责把模型条目快照成模板请求并映射回 `SidebarMenuAction`。
//! 位置统一为光标快照 + 模板 `OFFSET`（东南 16px），面板宽按文案实测，
//! 贴边翻转钳入内容区；键盘焦点 / 外点关闭 / Esc 全部由模板统一。

use egui::Rect;

use super::super::{SidebarMenuEntry, SidebarPanelMenuModel, SidebarTrackMenuModel};
use super::panel_action::{self, SidebarMenuAction};
use crate::context_menu::{MenuItemSpec, MenuMode, MenuOutcome, MenuRequest, OFFSET};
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

/// 音轨行菜单：锚点为打开时光标快照（东南 `OFFSET`，与钢琴卷帘一致）。
///
/// `content` = 面板内容矩形（同时作模板可用区：贴边翻转钳入其内），
/// `anchor` = 目标行矩形（仅宿主未捕获光标时作位置回退）。
pub(super) fn track_menu(
    ui: &egui::Ui,
    content: Rect,
    anchor: Rect,
    model: &SidebarTrackMenuModel,
    icons: &mut IconCache,
) -> Option<SidebarMenuAction> {
    let groups = specs(&model.entries, "sidebar-track-menu");
    let req = MenuRequest {
        position: model.pos.unwrap_or(anchor.min),
        available: content,
        groups: &groups,
        mode: MenuMode::Text,
        salt: "lumino.sidebar.track-menu",
        offset: OFFSET,
        panel_record_key: None,
        backdrop_record_key: None,
    };
    match crate::context_menu::show(ui, icons, &req) {
        Some(MenuOutcome::Clicked(index)) => Some(SidebarMenuAction::TrackItem {
            track_id: model.track_id,
            index,
        }),
        Some(MenuOutcome::Closed) => Some(SidebarMenuAction::CloseTrackMenu),
        // 本菜单无子菜单条目，该结果不可达。
        Some(MenuOutcome::SubmenuClicked { .. }) => None,
        None => None,
    }
}

/// 面板空白菜单：锚点为触发时光标位置（东南 `OFFSET`，与钢琴卷帘一致）。
pub(super) fn panel_menu(
    ui: &egui::Ui,
    content: Rect,
    model: &SidebarPanelMenuModel,
    icons: &mut IconCache,
) -> Option<SidebarMenuAction> {
    let groups = specs(&model.entries, "sidebar-panel-menu");
    let req = MenuRequest {
        position: model.pos,
        available: content,
        groups: &groups,
        mode: MenuMode::Text,
        salt: "lumino.sidebar.panel-menu",
        offset: OFFSET,
        panel_record_key: None,
        backdrop_record_key: None,
    };
    match crate::context_menu::show(ui, icons, &req) {
        Some(MenuOutcome::Clicked(index)) => Some(SidebarMenuAction::PanelItem(index)),
        Some(MenuOutcome::Closed) => Some(SidebarMenuAction::ClosePanelMenu),
        // 本菜单无子菜单条目，该结果不可达。
        Some(MenuOutcome::SubmenuClicked { .. }) => None,
        None => None,
    }
}

/// 便捷：把菜单动作写进通道（供 `track_list` 调用）。
pub(super) fn emit(ctx: &egui::Context, action: Option<SidebarMenuAction>) {
    if let Some(action) = action {
        panel_action::push_menu_action(ctx, action);
    }
}
