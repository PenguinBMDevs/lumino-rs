//! 一级子菜单的展开状态机与几何构建（模板内置，调用方无感）。
//!
//! 展开判据三路同源（都写 [`super::MenuFocus::open_submenu`]）：
//! - 悬停启用父项行 → 展开、切换父项时焦点子行归零；
//! - 点击父项行 → 展开（渲染层回传后写入，与悬停同效）；
//! - 键盘 `Enter`/`→` 于父项 → 展开，`←` 收起（见 `apply_keyboard`）。
//!
//! 指针在子面板内或主面板外时不改变状态：斜移不闪断，键盘展开后
//! 鼠标停在别处也不会误关。绘制（配色/行命中）仍在 `render.rs`。

use egui::{Context, Rect, Ui};

use super::geometry::submenu_place;
use super::{MenuFocus, MenuGeometryParams, MenuItemSpec, MenuLayout, MenuMode, item_rect};

/// 当前展开子菜单的快照（父项下标 + 子项借用 + 子面板几何）。
pub(super) struct SubmenuState<'a> {
    /// 父项下标（分组摊平序）。
    pub parent: usize,
    /// 子项借用（父项 `submenu` 顺序）。
    pub specs: Vec<&'a MenuItemSpec>,
    /// 子面板布局（已含滚动 0、单组）。
    pub layout: MenuLayout,
}

/// 悬停开关（渲染前几何扫描以同帧展开）：悬停启用父项 → 展开它；
/// 悬停其它行 → 收起；指针不在主内容区（子面板/面板外）→ 不变。
pub(super) fn apply_hover(
    ctx: &Context,
    flat: &[&MenuItemSpec],
    layout: &MenuLayout,
    focus: &mut MenuFocus,
) {
    let Some(pos) = ctx.input(|i| i.pointer.hover_pos()) else {
        return;
    };
    if !layout.content.contains(pos) {
        return;
    }
    for (row, spec) in flat.iter().enumerate() {
        if item_rect(layout, row).contains(pos) {
            if spec.enabled && !spec.submenu.is_empty() {
                if focus.open_submenu != Some(row) {
                    focus.submenu_row = 0;
                }
                focus.open_submenu = Some(row);
            } else {
                focus.open_submenu = None;
                focus.submenu_row = 0;
            }
            return;
        }
    }
}

/// 构建当前展开子菜单的快照；父项失效（越界/置灰/图标列模式）时
/// 顺带把焦点暂存里的展开状态清掉，返回 `None`。
pub(super) fn state<'a>(
    ui: &Ui,
    mode: MenuMode,
    available: Rect,
    flat: &[&'a MenuItemSpec],
    layout: &MenuLayout,
    params: MenuGeometryParams,
    focus: &mut MenuFocus,
) -> Option<SubmenuState<'a>> {
    if mode != MenuMode::Text {
        focus.open_submenu = None;
        return None;
    }
    let parent = focus.open_submenu?;
    let spec = flat.get(parent).copied()?;
    if !spec.enabled || spec.submenu.is_empty() {
        focus.open_submenu = None;
        focus.submenu_row = 0;
        return None;
    }
    let specs: Vec<&MenuItemSpec> = spec.submenu.iter().collect();
    let width = super::row_width(ui, mode, &specs);
    let sub_layout = submenu_place(
        layout.panel,
        item_rect(layout, parent),
        available,
        width,
        specs.len(),
        params,
    );
    Some(SubmenuState {
        parent,
        specs,
        layout: sub_layout,
    })
}
