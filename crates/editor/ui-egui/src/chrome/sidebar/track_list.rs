//! 左侧音轨列表：编号 / 名称分列对齐。
//!
//! 几何来自生产 上一代 `sidebar/panel.rs` + `sidebar/panel/track_item.rs`：
//! - 面板内容宽 = panel_width - 6（拖拽手柄），列内边距 8，右侧 8px 滚动条槽；
//! - 行按钮水平内边距 10，行内容内边距 4（添加行为 6）；
//! - 第一列固定 36 宽（含 2px 左内边距），列间距 4 → 名称列起点 = 行左 + 54
//!   （指挥轨图标同列，保证所有名称纵向对齐）；
//! - 独奏 `S` 右对齐到内容右边界（独奏时用警告色），点击切换独奏；
//! - 音轨行高 35，添加行高 40。
//!
//! 单行（含 S 命中）在 [`row`]；本文件只保留列表容器与「添加音轨」行。

mod row;

use egui::{Align, Align2, CornerRadius, FontId, Layout, Rect, Sense, UiBuilder, Vec2};

use super::super::SidebarModel;
use super::panel_action::{self, SidebarPanelAction};
use crate::icons::{Icon, IconCache};
use crate::layout;
use crate::theme;

use row::track_row;

/// 渲染音轨列表（标题 + 行 + 添加音轨）。
pub(super) fn show_model(
    ui: &mut egui::Ui,
    content: Rect,
    model: &SidebarModel,
    icons: &mut IconCache,
) {
    crate::profiling::tracy_span!("egui.sidebar.track_list");
    let (list_area, backdrop_secondary_pressed) = show_header(ui, content, model);
    // 指示线沿用列表区的左右边界与顶沿。
    let list_left = list_area.left();
    let list_right = list_area.right();
    let list_top = list_area.top();
    let RowLayout {
        scroll_offset,
        reorder_started,
        reorder_dragging,
        reorder_ended,
        secondary_pressed_on_row,
    } = show_rows(ui, list_area, model, icons);
    // 面板空白右键认按下帧（与行右键同口径，理由见 row.rs）：候选在标题层按下时
    // 记录、行按下时让位（行在内层后注册优先）——决策必须等行跑完才能定，
    // 故不在 show_header 里直接发动作。
    if backdrop_secondary_pressed && !secondary_pressed_on_row {
        panel_action::push_action(ui.ctx(), SidebarPanelAction::OpenPanelMenu);
    }
    push_reorder_actions(
        ui,
        list_top,
        scroll_offset,
        model.tracks.len(),
        reorder_started,
        reorder_dragging,
        reorder_ended,
    );

    // 插入指示线：3px 强调色，画在目标行上沿（末位画在最后一行下沿）。
    // 虚拟化后不能依赖 `rows` 里一定有该下标（目标行可能在视口外），
    // 用「行号 × 行高 − 滚动偏移」直接推导屏幕 y。
    if let Some(reorder) = &model.reorder
        && let Some(index) = reorder.hover_index
    {
        let index = index.min(model.tracks.len());
        let y = list_top + index as f32 * layout::TRACK_ROW_H - scroll_offset;
        ui.painter().rect_filled(
            Rect::from_min_size(
                egui::pos2(list_left, y - 1.5),
                Vec2::new(list_right - list_left, 3.0),
            ),
            0,
            theme::accent_strong(),
        );
    }

    // 行矩形推导：虚拟化后只渲染可见行，菜单/取色器的锚点按行号与滚动偏移计算，
    // 目标行滚出视口时仍能得到正确锚点（与旧实现按 rows 查找等价）。
    let row_anchor = |track_id: usize| -> Option<Rect> {
        let index = model.tracks.iter().position(|track| track.id == track_id)?;
        Some(Rect::from_min_size(
            egui::pos2(
                list_left,
                list_top + index as f32 * layout::TRACK_ROW_H - scroll_offset,
            ),
            Vec2::new(list_right - list_left, layout::TRACK_ROW_H),
        ))
    };

    // 右键菜单（由生产状态驱动）：行菜单与空白菜单都锚打开时的光标快照。
    if let Some(menu_model) = &model.context_menu
        && let Some(anchor) = row_anchor(menu_model.track_id)
    {
        let action = super::menu::track_menu(ui, content, anchor, menu_model, icons);
        super::menu::emit(ui.ctx(), action);
    }
    if let Some(menu_model) = &model.panel_menu {
        let action = super::menu::panel_menu(ui, content, menu_model, icons);
        super::menu::emit(ui.ctx(), action);
    }

    // 取色器 / 端口·通道选择器：同样锚定到目标行。
    if let Some(picker) = &model.color_picker
        && let Some(anchor) = row_anchor(picker.track_id)
    {
        let action = super::picker::color_picker(ui, content, anchor, picker);
        super::picker::emit(ui.ctx(), action);
    }
    if let Some(picker) = &model.numeric_picker
        && let Some(anchor) = row_anchor(picker.track_id)
    {
        let action = super::picker::numeric_picker(ui, content, anchor, picker, icons);
        super::picker::emit(ui.ctx(), action);
    }
}

/// 列表滚动区收集到的滚动偏移与拖拽状态。
struct RowLayout {
    /// 列表滚动偏移（像素）；锚点与插入下标按「行号 × 行高 − 偏移」推导。
    scroll_offset: f32,
    /// 本次拖拽起始的音轨 ID。
    reorder_started: Option<usize>,
    /// 正在拖拽的音轨 ID。
    reorder_dragging: Option<usize>,
    /// 本次拖拽是否结束。
    reorder_ended: bool,
    /// 本帧是否有行吃到副键按下（面板空白右键须让位，见 `show_model`）。
    secondary_pressed_on_row: bool,
}

/// 标题、面板空白右键层与内容底色，返回列表区域（标题下沿到内容底部）
/// 与「本帧副键是否按在面板内容区内」的空白右键候选。
fn show_header(ui: &mut egui::Ui, content: Rect, model: &SidebarModel) -> (Rect, bool) {
    let list_left = content.left() + 8.0;
    // 上一代 的滚动条不占布局宽度（内容溢出时覆盖在右侧 8px 上），
    // 因此行宽 = 面板内容宽 - 左右各 8px 内边距。
    let list_right = content.right() - 8.0;
    let list_top = content.top() + layout::TRACK_LIST_HEADER_H;

    ui.painter().text(
        egui::pos2(list_left, content.top() + 15.0),
        Align2::LEFT_CENTER,
        crate::text::truncate_to_width(
            ui,
            &model.track_list_title,
            12.0,
            (list_right - list_left).max(1.0),
        ),
        FontId::proportional(12.0),
        theme::text(),
    );

    // 面板空白右键：行在内层会上移（egui 后注册者优先命中），因此这里先注册背景层。
    // 动作不在此发：副键按下先记为候选，等行跑完确认没有行吃到这次按下再发
    // （决策次序见 `show_model`）。判定认按下帧，理由同 row.rs。
    let _backdrop = ui.interact(
        content,
        egui::Id::unique("lumino.sidebar.panel-bg"),
        Sense::click(),
    );
    let backdrop_secondary_pressed = ui
        .ctx()
        .input(|i| i.pointer.button_pressed(egui::PointerButton::Secondary))
        && ui
            .ctx()
            .input(|i| i.pointer.interact_pos())
            .is_some_and(|pos| content.contains(pos));

    // 内容底色只铺「音轨行 + 添加行」的高度（与 上一代 的可滚动内容同高），
    // 面板其余区域仍透出面板底色——否则整块面板会比 上一代 多一层底色。
    let content_height = layout::TRACK_ROW_H * model.tracks.len() as f32 + layout::TRACK_ADD_ROW_H;
    let background = Rect::from_min_size(
        egui::pos2(list_left, list_top),
        Vec2::new(list_right - list_left, content_height),
    );
    ui.painter().rect_filled(background, 0, theme::base_bg());

    (
        Rect::from_min_max(
            egui::pos2(list_left, list_top),
            egui::pos2(list_right, content.bottom()),
        ),
        backdrop_secondary_pressed,
    )
}

/// 滚动区：音轨行与「添加音轨」行，收集行矩形与拖拽状态。
///
/// 虚拟化：只布局/绘制 `viewport` 覆盖到的行（含上下各 1 行过扫），
/// 25k 轨列表不再每帧遍历全部行（P0 性能修复）。
fn show_rows(
    ui: &mut egui::Ui,
    area: Rect,
    model: &SidebarModel,
    icons: &mut IconCache,
) -> RowLayout {
    crate::profiling::tracy_span!("egui.sidebar.track_rows");
    let row_height = layout::TRACK_ROW_H;
    let add_height = layout::TRACK_ADD_ROW_H;
    let track_count = model.tracks.len();
    crate::profiling::tracy_plot!("egui.sidebar.track_count", track_count);
    let content_height = row_height * track_count as f32 + add_height;
    // 手工逐行布局（不再用 `TableBuilder`）：表格的行间距会把「添加音轨」行
    // 推到最后一行的下半部分（实测行距 ≈ 41 vs 行高 36 → 10px 重叠）。
    // 上一代 的 `column![...rows, add]` 是 0 间距，这里保持一致。
    let mut list_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(area)
            .layout(Layout::top_down(Align::Min)),
    );
    list_ui.spacing_mut().item_spacing.y = 0.0;
    let mut reorder_started: Option<usize> = None;
    let mut reorder_dragging: Option<usize> = None;
    let mut reorder_ended = false;
    let mut secondary_pressed_on_row = false;
    let output = egui::ScrollArea::vertical()
        .id_salt("lumino-track-list")
        .auto_shrink([false, false])
        .show_viewport(&mut list_ui, |ui, viewport| {
            crate::profiling::tracy_span!("egui.sidebar.track_row_loop");
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.set_height(content_height);
            let content_top = ui.max_rect().top();
            let first_row = ((viewport.min.y / row_height).floor().max(0.0) as usize)
                .saturating_sub(1)
                .min(track_count);
            let last_row = (((viewport.max.y / row_height).ceil() as usize) + 1).min(track_count);
            let add_visible = viewport.max.y >= track_count as f32 * row_height
                && viewport.min.y <= content_height;
            let y_min = content_top + first_row as f32 * row_height;
            let y_max = content_top
                + if add_visible {
                    content_height
                } else {
                    last_row.max(first_row) as f32 * row_height
                };
            if first_row < last_row || add_visible {
                let rect = Rect::from_x_y_ranges(ui.max_rect().x_range(), y_min..=y_max);
                ui.scope_builder(UiBuilder::new().max_rect(rect), |viewport_ui| {
                    viewport_ui.spacing_mut().item_spacing.y = 0.0;
                    // 与 egui 自带 `show_rows` 同口径：按首行偏移补齐自动 ID，
                    // 保证滚动前后同一行的交互 ID 稳定。
                    viewport_ui.skip_ahead_auto_ids(first_row);
                    for index in first_row..last_row {
                        let Some(track) = model.tracks.get(index) else {
                            continue;
                        };
                        let response = track_row(viewport_ui, track, icons, model.solo_tip);
                        // 排序拖拽只认主键：副键按下即开菜单（见 row.rs），
                        // 若仍按 any-button 判定，持键漂移会把右键转成排序拖拽。
                        if response.drag_started_by(egui::PointerButton::Primary) {
                            reorder_started = Some(track.id);
                        }
                        if response.dragged_by(egui::PointerButton::Primary) {
                            reorder_dragging = Some(track.id);
                        }
                        if response.drag_stopped_by(egui::PointerButton::Primary) {
                            reorder_ended = true;
                            reorder_dragging = Some(track.id);
                        }
                        if viewport_ui
                            .ctx()
                            .input(|i| i.pointer.button_pressed(egui::PointerButton::Secondary))
                            && viewport_ui
                                .ctx()
                                .input(|i| i.pointer.interact_pos())
                                .is_some_and(|pos| response.rect.contains(pos))
                        {
                            secondary_pressed_on_row = true;
                        }
                    }
                    if add_visible {
                        let (add_rect, _) = viewport_ui.allocate_exact_size(
                            Vec2::new(viewport_ui.available_width(), add_height),
                            Sense::hover(),
                        );
                        add_track_row(viewport_ui, add_rect, &model.add_track_label, icons);
                    }
                });
            }
        });
    RowLayout {
        scroll_offset: output.state.unclamped_offset().y,
        reorder_started,
        reorder_dragging,
        reorder_ended,
        secondary_pressed_on_row,
    }
}

/// 拖拽排序：把开始/移动/结束状态转成面板动作。
#[allow(clippy::too_many_arguments)]
fn push_reorder_actions(
    ui: &egui::Ui,
    list_top: f32,
    scroll_offset: f32,
    track_count: usize,
    reorder_started: Option<usize>,
    reorder_dragging: Option<usize>,
    reorder_ended: bool,
) {
    // 拖拽排序：插入下标 = 指针上方的行数。
    // 虚拟化后不再持有全部行矩形，按「指针相对列表顶部的距离 + 滚动偏移」
    // 与行高推导：行 i 的中心在 list_top - scroll_offset + (i + 0.5) * row_h，
    // 中心严格小于指针 y 的行数 = ceil((y - list_top + scroll_offset - row_h/2) / row_h)。
    let insert_index = |ui: &egui::Ui| -> Option<usize> {
        let pos = ui.ctx().pointer_latest_pos()?;
        let raw = ((pos.y - list_top + scroll_offset - layout::TRACK_ROW_H * 0.5)
            / layout::TRACK_ROW_H)
            .ceil();
        let index = raw.max(0.0) as usize;
        Some(index.min(track_count))
    };
    if let Some(track_id) = reorder_started {
        panel_action::push_action(ui.ctx(), SidebarPanelAction::ReorderStarted(track_id));
    }
    if reorder_ended {
        if let Some(index) = insert_index(ui) {
            panel_action::push_action(ui.ctx(), SidebarPanelAction::ReorderEnded { index });
        }
    } else if reorder_dragging.is_some()
        && let Some(index) = insert_index(ui)
    {
        panel_action::push_action(ui.ctx(), SidebarPanelAction::ReorderMoved { index });
    }
}

/// 仅「添加音轨」行（`Route::Arrangement`）：面板内边距 8，行宽 = 内容宽 - 16。
pub(super) fn show_add_track(
    ui: &mut egui::Ui,
    content: Rect,
    model: &SidebarModel,
    icons: &mut IconCache,
) {
    let rect = Rect::from_min_size(
        egui::pos2(content.left() + 8.0, content.top() + 8.0),
        Vec2::new((content.width() - 16.0).max(0.0), layout::TRACK_ADD_ROW_H),
    );
    add_track_row(ui, rect, &model.add_track_label, icons);
}

/// 「添加音轨」行：图标列 24 + 列间距 4。
fn add_track_row(ui: &mut egui::Ui, rect: Rect, label: &str, cache: &mut IconCache) {
    ui.painter()
        .rect_filled(rect, CornerRadius::same(6), theme::base_bg());
    // 命中区与绘制同源；点击只给 egui（否则 上一代 的添加按钮会再加一条音轨）。
    let response = ui.interact(
        rect,
        egui::Id::unique(("lumino.add-track", rect.top() as i32)),
        Sense::click(),
    );
    if response.hovered() {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(6), theme::toolbar_bg());
    }
    if response.clicked() {
        panel_action::push_action(ui.ctx(), SidebarPanelAction::AddTrack);
    }
    super::super::menu::extend_blocked(ui.ctx(), [rect]);

    let inner_left = rect.left() + layout::TRACK_BUTTON_PAD_X + layout::TRACK_ADD_ROW_PAD;
    let icon_rect = Rect::from_min_size(
        egui::pos2(inner_left + 2.0, rect.center().y - 9.0),
        Vec2::splat(18.0),
    );
    cache.paint(ui.painter(), Icon::Plus, icon_rect);

    let label_x = inner_left + layout::TRACK_ADD_ICON_COL_W + layout::TRACK_COL_GAP;
    ui.painter().text(
        egui::pos2(label_x, rect.center().y),
        Align2::LEFT_CENTER,
        crate::text::truncate_to_width(
            ui,
            label,
            theme::font::LABEL,
            (rect.right() - label_x - 8.0).max(1.0),
        ),
        FontId::proportional(theme::font::LABEL),
        theme::text(),
    );
}
