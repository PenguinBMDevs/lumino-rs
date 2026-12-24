//! 素材右键上下文菜单：文字行式（经通用模板 [`crate::context_menu`]，与钢琴卷帘一致）。
//!
//! 菜单状态由生产侧持有（`MaterialsPanelModel::context_menu`：条目索引 +
//! 面板局部坐标 + 可编辑性）；本文件只负责条目快照、定位适配与动作映射。
//! 绘制 / 背板关闭 / 贴边翻转 / 置灰表现全部由模板统一。

use egui::{Pos2, Rect};

use super::super::super::model::{
    MaterialContextMenuItem, MaterialContextMenuModel, MaterialsPanelModel,
};
use super::super::{RightSidebarAction, push_action};
use crate::context_menu::{MenuItemSpec, MenuMode, MenuOutcome, MenuRequest, OFFSET};
use crate::icons::{Icon, IconCache};

/// 条目集（图标 / 记录键 / 模型文案字段三元组，顺序即绘制顺序）。
const ENTRIES: &[(MaterialContextMenuItem, Icon, &str)] = &[
    (
        MaterialContextMenuItem::Rename,
        Icon::PencilOutline,
        "material:ctx:rename",
    ),
    (
        MaterialContextMenuItem::Delete,
        Icon::ContextMenuDelete,
        "material:ctx:delete",
    ),
    (
        MaterialContextMenuItem::UploadToCloud,
        Icon::ContextMenuUploadToCloud,
        "material:ctx:upload",
    ),
];

/// 右键上下文菜单：光标东南 `OFFSET` 落点 + 背板关闭（与钢琴卷帘菜单一致）。
pub(super) fn draw(
    ui: &mut egui::Ui,
    content: Rect,
    menu: &MaterialContextMenuModel,
    model: &MaterialsPanelModel,
    icons: &mut IconCache,
) {
    let labels = [
        &model.context_labels.rename,
        &model.context_labels.delete,
        &model.context_labels.upload,
    ];
    let groups = vec![
        ENTRIES
            .iter()
            .zip(&labels)
            .map(|(&(_, icon, key), label)| {
                MenuItemSpec::new((*label).clone(), Some(icon), menu.can_edit, String::new())
                    .with_record_key(key)
            })
            .collect::<Vec<_>>(),
    ];
    // 可用区取滚动视口的可见部分（非滚动内容全高）：否则底部翻转对着
    // 幽灵底边判定，菜单在面板下缘会溢出窗口被裁切。
    let viewport = ui.clip_rect().intersect(content);
    let available = if viewport.width() <= 0.0 || viewport.height() <= 0.0 {
        content
    } else {
        viewport
    };
    let req = MenuRequest {
        position: Pos2::new(content.left() + menu.x, content.top() + menu.y),
        available,
        groups: &groups,
        mode: MenuMode::Text,
        salt: "lumino.right-sidebar.materials-ctx",
        offset: OFFSET,
        panel_record_key: None,
        backdrop_record_key: Some("material:ctx:backdrop"),
    };
    match crate::context_menu::show(ui, icons, &req) {
        Some(MenuOutcome::Clicked(index)) => {
            if let Some(&(item, _, _)) = ENTRIES.get(index) {
                push_action(
                    ui.ctx(),
                    RightSidebarAction::MaterialContextMenuItemClicked {
                        index: menu.index,
                        item,
                    },
                );
            }
        }
        Some(MenuOutcome::Closed) => {
            push_action(ui.ctx(), RightSidebarAction::MaterialContextMenuClosed);
        }
        // 本菜单无子菜单条目，该结果不可达。
        Some(MenuOutcome::SubmenuClicked { .. }) => {}
        None => {}
    }
}
