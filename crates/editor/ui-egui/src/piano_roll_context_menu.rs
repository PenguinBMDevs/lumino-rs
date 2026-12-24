//! 钢琴卷帘右键上下文菜单：条目/文案来自 `lumino_message::context_menu`
//! 单一来源，绘制与行为走通用模板 [`crate::context_menu`]（与侧栏/素材/
//! 事件列表菜单共用同一实现与样式），本模块只负责条目快照与动作映射。
//!
//! # 为什么不是图标格子
//!
//! 图标库只有 10 个右键菜单字形，而待确认图形有 27 个动作；实测 27 个槽位
//! 只用到 8 个字形，其中「齿轮」被 8 个动作复用。图标无法承担区分职责，
//! 因此保留 REAPER 式行式菜单（每行 = 图标 + 文字），但收成单竖列:
//! 列宽按最长文字实测，面板高度钳到可用区并在面板内滚动，
//! **不拆列、不隐藏条目**；键盘上下移动、回车触发。

#[cfg(test)]
use egui::Vec2;
use egui::{Pos2, Rect};
use lumino_message::context_menu::{item_disabled_hint, item_enabled, item_label, menu_groups};
use lumino_message::{
    ContextMenuAvailability, ContextMenuTarget, PianoRollContextMenuAction,
    PianoRollContextMenuItem as Item,
};

use crate::context_menu::{MenuItemSpec, MenuMode, MenuOutcome, MenuRequest};
use crate::icons::IconCache;

mod icons;

use crate::context_menu::OFFSET;
pub use crate::context_menu::{MenuLayout, item_rect};
#[cfg(test)]
pub(super) use crate::context_menu::{PADDING, ROW_H, SEPARATOR_H};

/// 右键菜单模型（全部为窗口逻辑坐标）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PianoRollMenuModel {
    /// 右键按下的画布位置（已换算成窗口坐标）。
    pub position: Pos2,
    /// 可放置菜单的画布区域（窗口坐标）。
    pub available: Rect,
    /// 作用目标（决定条目集）。
    pub target: ContextMenuTarget,
    /// 编辑状态（决定无选中 / 无刀时是否置灰）。
    pub availability: ContextMenuAvailability,
}

/// 盐值（图层 / 焦点 / 布局缓存命名空间，与通用模板一致）。
const SALT: &str = "lumino.piano-roll-menu";

/// 单列的全部条目（按分组顺序摊平）。
fn flat_items(target: ContextMenuTarget) -> Vec<Item> {
    menu_groups(target)
        .iter()
        .flat_map(|group| group.iter().copied())
        .collect()
}

/// 本帧菜单几何（供测试与诊断取用）。
pub fn cached_layout(ctx: &egui::Context) -> Option<MenuLayout> {
    crate::context_menu::cached_layout(ctx, SALT)
}

/// 兼容旧几何入口（模块单测用）：等价于模板 `place` 的文字行参数化。
#[cfg(test)]
pub(super) fn place(
    model: &PianoRollMenuModel,
    width: f32,
    rows: &[usize],
    scroll: f32,
) -> MenuLayout {
    crate::context_menu::place(
        model.position,
        model.available,
        width,
        rows,
        crate::context_menu::MenuGeometryParams::TEXT,
        OFFSET,
        scroll,
    )
}

// 记录并取走本帧菜单动作（后写覆盖先写）。
crate::action_slot::define_action_channel!(PianoRollContextMenuAction, SALT, overwrite);

/// 分组条目快照：文案 / 图标 / 可用性 / 置灰说明全部按打开时刻的模型生成。
fn spec_groups(model: &PianoRollMenuModel) -> Vec<Vec<MenuItemSpec>> {
    menu_groups(model.target)
        .iter()
        .map(|group| {
            group
                .iter()
                .map(|&item| {
                    let enabled = item_enabled(model.target, item, model.availability);
                    MenuItemSpec::new(
                        item_label(item).to_owned(),
                        Some(icons::item_icon(item)),
                        enabled,
                        if enabled {
                            String::new()
                        } else {
                            item_disabled_hint(model.target, item, model.availability).to_owned()
                        },
                    )
                })
                .collect()
        })
        .collect()
}

/// 绘制菜单并返回本帧动作（条目行下标映射回分组条目）。
pub fn show(
    ui: &egui::Ui,
    model: &PianoRollMenuModel,
    icons: &mut IconCache,
) -> Option<PianoRollContextMenuAction> {
    let groups = spec_groups(model);
    let req = MenuRequest {
        position: model.position,
        available: model.available,
        groups: &groups,
        mode: MenuMode::Text,
        salt: SALT,
        offset: OFFSET,
        panel_record_key: None,
        backdrop_record_key: None,
    };
    match crate::context_menu::show(ui, icons, &req) {
        Some(MenuOutcome::Clicked(index)) => flat_items(model.target)
            .get(index)
            .copied()
            .map(PianoRollContextMenuAction::ItemClicked),
        Some(MenuOutcome::Closed) => Some(PianoRollContextMenuAction::Close),
        // 本菜单无子菜单条目，该结果不可达（模板仅在父项有子菜单时产出）。
        Some(MenuOutcome::SubmenuClicked { .. }) => None,
        None => None,
    }
}

#[cfg(test)]
mod tests;
