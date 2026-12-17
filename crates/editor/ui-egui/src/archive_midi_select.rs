//! 压缩包多文件选择对话框（`DialogType::ArchiveMidiSelect`，MIDI-LOADER-001）。
//!
//! 整窗骨架沿用找回删除音轨对话框：内边距 24、标题 18px、提示 12px muted；
//! 列表区带 1px 边框与圆角 4，行高 36、行距 2，左列序号右对齐、右侧完整条目名
//! 单行截断；空列表在列表区顶部 80 高居中显示空态。底部右对齐「取消」「加载」，
//! 未选中（`can_confirm == false`）时「加载」置灰且点击不产生动作。
//!
//! 交互：
//! - 打开时列表自动获得键盘焦点，默认不选中任何条目；
//! - 单击行 → `SelectionChanged(index)`（0 基）；双击行 → 直接 `Confirm` 该行；
//! - 列表聚焦时 ↑/↓ 切换选中（无选中时落到第 0 项），Enter 确认选中条目；
//! - Esc 在对话框显示时始终 `Cancel`；
//! - 点击行或空白 / 置灰按钮后恢复列表焦点，便于继续键盘操作。
//!
//! 文件 IO / 解压由 Runner 完成，本层只渲染模型并回传动作。

use egui::{Align, Color32, CornerRadius, RichText, Sense, Stroke, Vec2};

use crate::chrome::{ArchiveMidiSelectModel, ArchiveMidiSelectRowModel};
use crate::theme;

const ACTION_ID: &str = "lumino.archive-midi-select.action";
/// 列表焦点控件的全局 ID。
const LIST_FOCUS_ID: &str = "lumino.archive-midi-select.list.focus";
/// 列表滚动区的稳定 salt。
const LIST_SCROLL_ID: &str = "lumino.archive-midi-select.list";
/// 最近一次渲染所在 pass（用于识别对话框重新打开的首帧）。
const STATE_ID: &str = "lumino.archive-midi-select.state";
/// 键盘移动选中项后，待下一帧把选中行滚入视口。
const SCROLL_PENDING_ID: &str = "lumino.archive-midi-select.scroll-pending";

/// 整窗内边距（生产 `container(...).padding(24)`）。
const PAD: f32 = 24.0;
/// 标题高度（18px，行高 27）。
const TITLE_H: f32 = 27.0;
/// 提示高度（12px，行高 18）。
const HINT_H: f32 = 18.0;
/// 行高。
const ROW_H: f32 = 36.0;
/// 行距。
const ROW_GAP: f32 = 2.0;
/// 列表区固定高度。
const LIST_H: f32 = 400.0;
/// 空态高度。
const EMPTY_H: f32 = 80.0;
/// 单元格左右内边距。
const CELL_PAD_X: f32 = 8.0;
/// 序号列固定宽度（右对齐）。
const INDEX_COL_W: f32 = 44.0;
/// 底部按钮（同找回删除音轨对话框：110×34）。
const BUTTON_W: f32 = 110.0;
const BUTTON_H: f32 = 34.0;
const BUTTON_GAP: f32 = 8.0;
/// 列表区底部到按钮行的间距（16 + 4，与找回删除音轨一致）。
const BUTTON_ROW_GAP: f32 = 20.0;

/// 压缩包多文件选择对话框产生的动作。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ArchiveMidiSelectAction {
    /// 选中第 `index` 行（0 基）。
    SelectionChanged(usize),
    /// 确认加载所选条目。
    Confirm {
        /// 所选条目完整名。
        name: String,
    },
    /// 取消（Esc / 取消按钮）。
    Cancel,
}

// 记录并取走本帧动作（一帧只保留第一个）。
crate::action_slot::define_action_channel!(ArchiveMidiSelectAction, ACTION_ID);

/// 上次渲染的 pass 编号。
#[derive(Clone, Copy)]
struct LastPass(u64);

/// 渲染整个对话框窗口（`ui` = 客户端区域）。
pub fn show(ui: &mut egui::Ui, model: &ArchiveMidiSelectModel) {
    // 统一整窗骨架：准备皮肤、铺底色、让出标题栏并裁出内边距 24 的内容区。
    let Some(inner) = crate::widgets::dialog_body(ui, model.titlebar, PAD) else {
        return;
    };

    let ctx = ui.ctx().clone();
    let fresh = begin_frame_focus(&ctx);
    let list_focused = fresh || ctx.memory(|memory| memory.has_focus(list_focus_id()));

    // 键盘先于鼠标处理：Esc 始终取消；列表聚焦时方向键 / 回车。
    handle_keyboard(&ctx, model, list_focused);

    // 标题（18px）+ 8 + 提示（12px muted）。
    let mut y = inner.top();
    label_left(
        ui,
        egui::Rect::from_min_size(
            egui::pos2(inner.left(), y),
            Vec2::new(inner.width(), TITLE_H),
        ),
        &model.title,
        18.0,
        theme::text(),
    );
    y += TITLE_H + 8.0;
    label_left(
        ui,
        egui::Rect::from_min_size(
            egui::pos2(inner.left(), y),
            Vec2::new(inner.width(), HINT_H),
        ),
        &model.hint,
        12.0,
        theme::text_muted(),
    );
    y += HINT_H + 16.0;

    // 列表区（1px 边框、圆角 4）。
    let list_rect = egui::Rect::from_min_size(
        egui::pos2(inner.left(), y),
        Vec2::new(
            inner.width(),
            LIST_H
                .min(inner.height() - (y - inner.top()) - BUTTON_ROW_GAP - BUTTON_H)
                .max(ROW_H),
        ),
    );
    ui.painter().rect(
        list_rect,
        CornerRadius::same(4),
        theme::base_bg(),
        Stroke::new(1.0, theme::selected_bg()),
        egui::StrokeKind::Inside,
    );
    // 列表焦点控件：不参与点击命中（行各自可点），只让 egui 记住焦点归属。
    let _focus_response = ui.interact(
        list_rect,
        list_focus_id(),
        Sense::focusable_noninteractive(),
    );
    list_rows(ui, list_rect.shrink(1.0), model);

    // 底部按钮行：右对齐 取消 / 加载。
    let buttons_y = list_rect.bottom() + BUTTON_ROW_GAP;
    draw_buttons(ui, inner, buttons_y, model);

    // 指针点击后恢复列表焦点（置灰加载 / 空白区点击会令 egui 默认收起焦点）。
    if ctx.input(|input| input.pointer.any_click())
        && !ctx.memory(|memory| memory.has_focus(list_focus_id()))
    {
        keep_list_focus(&ctx);
    }
}

/// 列表焦点控件的全局 ID。
fn list_focus_id() -> egui::Id {
    egui::Id::unique(LIST_FOCUS_ID)
}

/// 首帧自动聚焦列表；返回本帧是否对话框重新打开后的首帧。
fn begin_frame_focus(ctx: &egui::Context) -> bool {
    let pass = ctx.cumulative_pass_nr();
    let state_id = egui::Id::unique(STATE_ID);
    let fresh = ctx
        .data(|data| data.get_temp::<LastPass>(state_id))
        .is_none_or(|last| pass > last.0.saturating_add(1));
    ctx.data_mut(|data| data.insert_temp(state_id, LastPass(pass)));
    if fresh {
        keep_list_focus(ctx);
    }
    fresh
}

/// 让列表持有键盘焦点，并取消 egui 默认的方向键焦点迁移。
fn keep_list_focus(ctx: &egui::Context) {
    let id = list_focus_id();
    ctx.memory_mut(|memory| {
        memory.request_focus(id);
        memory.move_focus(egui::FocusDirection::None);
    });
}

/// 键盘：Esc 始终取消；列表聚焦时 ↑/↓ 切换选中、Enter 确认选中条目。
fn handle_keyboard(ctx: &egui::Context, model: &ArchiveMidiSelectModel, list_focused: bool) {
    let (escape, down, up, enter) = ctx.input(|input| {
        (
            input.key_pressed(egui::Key::Escape),
            input.key_pressed(egui::Key::ArrowDown),
            input.key_pressed(egui::Key::ArrowUp),
            input.key_pressed(egui::Key::Enter),
        )
    });
    if escape {
        push_action(ctx, ArchiveMidiSelectAction::Cancel);
        return;
    }
    if !list_focused {
        return;
    }
    if down || up {
        if let Some(target) = step_selection(model, down) {
            let moved = current_selection_index(model) != Some(target);
            push_action(ctx, ArchiveMidiSelectAction::SelectionChanged(target));
            if moved {
                mark_scroll_pending(ctx);
            }
            keep_list_focus(ctx);
        }
        return;
    }
    if enter && let Some(selected) = &model.selected {
        push_action(
            ctx,
            ArchiveMidiSelectAction::Confirm {
                name: selected.name.clone(),
            },
        );
    }
}

/// 当前选中条目在 `entries` 中的下标（按完整名匹配）。
fn current_selection_index(model: &ArchiveMidiSelectModel) -> Option<usize> {
    let selection = model.selected.as_ref()?;
    model
        .entries
        .iter()
        .position(|entry| entry.name == selection.name)
}

/// 方向键的目标下标：无选中时落到第 0 项，有选中时向下 / 向上移动并钳制。
fn step_selection(model: &ArchiveMidiSelectModel, down: bool) -> Option<usize> {
    let len = model.entries.len();
    if len == 0 {
        return None;
    }
    let Some(current) = current_selection_index(model) else {
        return Some(0);
    };
    if down {
        Some((current + 1).min(len - 1))
    } else {
        Some(current.saturating_sub(1))
    }
}

/// 标记下一帧需要把选中行滚入视口。
fn mark_scroll_pending(ctx: &egui::Context) {
    ctx.data_mut(|data| data.insert_temp(egui::Id::unique(SCROLL_PENDING_ID), true));
}

/// 取走并清空「把选中行滚入视口」标记。
fn take_scroll_pending(ctx: &egui::Context) -> bool {
    ctx.data_mut(|data| {
        data.remove_temp::<bool>(egui::Id::unique(SCROLL_PENDING_ID))
            .unwrap_or(false)
    })
}

/// 列表内容（可滚动，行距 2；空态 80 高居中）。
fn list_rows(ui: &mut egui::Ui, rect: egui::Rect, model: &ArchiveMidiSelectModel) {
    if rect.width() <= 0.0 || rect.height() <= 0.0 {
        return;
    }
    let mut child = crate::widgets::scroll_child(ui, rect);

    if model.entries.is_empty() {
        draw_empty(ui, rect, &model.empty);
        return;
    }

    let scroll_pending = take_scroll_pending(ui.ctx());
    egui::ScrollArea::vertical()
        .id_salt(LIST_SCROLL_ID)
        .auto_shrink([false, false])
        .show(&mut child, |ui| {
            ui.spacing_mut().item_spacing.y = ROW_GAP;
            let width = ui.available_width().max(1.0);
            for (index, entry) in model.entries.iter().enumerate() {
                draw_row(ui, width, index, entry, scroll_pending);
            }
        });
}

/// 空态：列表区顶部 80 高居中显示 muted 文案。
fn draw_empty(ui: &mut egui::Ui, rect: egui::Rect, text: &str) {
    let mut empty = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(egui::Rect::from_min_size(
                rect.min,
                Vec2::new(rect.width(), EMPTY_H),
            ))
            .layout(egui::Layout::centered_and_justified(
                egui::Direction::LeftToRight,
            )),
    );
    empty.add(egui::Label::new(
        RichText::new(text).size(13.0).color(theme::text_muted()),
    ));
}

/// 单元格文本参数（行矩形、列偏移 / 宽度、对齐与颜色）。
struct CellText<'a> {
    /// 行矩形。
    row: egui::Rect,
    /// 相对行左边的列偏移。
    offset: f32,
    /// 列宽度。
    width: f32,
    /// 文本。
    text: &'a str,
    /// 对齐方式（左 / 右）。
    align: Align,
    /// 文字颜色。
    color: Color32,
}

/// 单行：序号右对齐 + 完整条目名单行截断；点击选中、双击直接确认。
fn draw_row(
    ui: &mut egui::Ui,
    width: f32,
    index: usize,
    entry: &ArchiveMidiSelectRowModel,
    scroll_pending: bool,
) {
    let (row, response) = ui.allocate_exact_size(Vec2::new(width, ROW_H), Sense::CLICK);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &entry.name));
    if entry.selected {
        ui.painter()
            .rect_filled(row, CornerRadius::same(4), theme::accent());
    } else if response.hovered() {
        ui.painter()
            .rect_filled(row, CornerRadius::same(4), theme::toolbar_bg());
    }
    let name_color = if entry.selected {
        theme::on_accent()
    } else {
        theme::text()
    };
    let index_color = if entry.selected {
        theme::on_accent()
    } else {
        theme::text_muted()
    };
    let index_text = entry.index.to_string();
    cell_text(
        ui,
        CellText {
            row,
            offset: 0.0,
            width: INDEX_COL_W,
            text: &index_text,
            align: Align::Max,
            color: index_color,
        },
    );
    cell_text(
        ui,
        CellText {
            row,
            offset: INDEX_COL_W,
            width: row.width() - INDEX_COL_W,
            text: &entry.name,
            align: Align::Min,
            color: name_color,
        },
    );

    // 双击优先：同帧同时置 clicked + double_clicked 时只确认，不先占动作槽。
    if response.double_clicked() {
        push_action(
            ui.ctx(),
            ArchiveMidiSelectAction::Confirm {
                name: entry.name.clone(),
            },
        );
    } else if response.clicked() {
        keep_list_focus(ui.ctx());
        push_action(ui.ctx(), ArchiveMidiSelectAction::SelectionChanged(index));
    }
    if entry.selected && scroll_pending {
        response.scroll_to_me_animation(Some(Align::Center), egui::style::ScrollAnimation::none());
    }
}

/// 单元格文本（单行截断；左 / 右对齐，内边距 8，进入可访问树）。
fn cell_text(ui: &mut egui::Ui, cell: CellText<'_>) {
    let left = cell.row.left() + cell.offset + CELL_PAD_X;
    let right = cell.row.left() + cell.offset + cell.width - CELL_PAD_X;
    if right <= left {
        return;
    }
    let rect = egui::Rect::from_min_max(
        egui::pos2(left, cell.row.top()),
        egui::pos2(right, cell.row.bottom()),
    );
    let layout = match cell.align {
        Align::Max => egui::Layout::right_to_left(Align::Center),
        _ => egui::Layout::left_to_right(Align::Center),
    };
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(layout));
    child.add(
        egui::Label::new(RichText::new(cell.text).size(13.0).color(cell.color))
            .selectable(false)
            .truncate(),
    );
}

/// 底部按钮行：右对齐 取消 / 加载（加载在未选中时置灰且点击无动作）。
fn draw_buttons(ui: &mut egui::Ui, inner: egui::Rect, y: f32, model: &ArchiveMidiSelectModel) {
    let mut x = inner.right() - BUTTON_W;
    let confirm = button(
        ui,
        x,
        y,
        &model.confirm,
        ButtonKind::Primary(model.can_confirm),
    );
    if confirm.clicked()
        && model.can_confirm
        && let Some(selected) = &model.selected
    {
        push_action(
            ui.ctx(),
            ArchiveMidiSelectAction::Confirm {
                name: selected.name.clone(),
            },
        );
    }
    x -= BUTTON_GAP + BUTTON_W;
    if button(ui, x, y, &model.cancel, ButtonKind::Neutral).clicked() {
        push_action(ui.ctx(), ArchiveMidiSelectAction::Cancel);
    }
}

/// 按钮种类（决定底色与置灰）。
enum ButtonKind {
    /// 取消（`toolbar_bg` 底、正文色）。
    Neutral,
    /// 加载（主色底 + `on_accent` 字；`can_confirm == false` 时置灰）。
    Primary(bool),
}

/// 110×34 底部按钮。
fn button(ui: &mut egui::Ui, x: f32, y: f32, label: &str, kind: ButtonKind) -> egui::Response {
    let rect = egui::Rect::from_min_size(egui::pos2(x, y), Vec2::new(BUTTON_W, BUTTON_H));
    let (fill, text) = match kind {
        ButtonKind::Neutral => (theme::toolbar_bg(), theme::text()),
        ButtonKind::Primary(true) => (theme::accent(), theme::on_accent()),
        ButtonKind::Primary(false) => (theme::toolbar_bg(), theme::text_muted()),
    };
    let button =
        crate::widgets::text_button(RichText::new(label).size(theme::font::LABEL).color(text))
            .fill(fill)
            .corner_radius(CornerRadius::same(4));
    ui.put(rect, button)
}

/// 固定矩形内的左对齐文本标签（保留可访问树节点）。
fn label_left(ui: &mut egui::Ui, rect: egui::Rect, text: &str, size: f32, color: Color32) {
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(egui::Layout::left_to_right(Align::Center)),
    );
    child.add(
        egui::Label::new(RichText::new(text).size(size).color(color))
            .selectable(false)
            .truncate(),
    );
}
