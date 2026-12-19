//! 小型控件工厂：把生产 上一代 的按钮 / 图标 / 文本尺寸契约搬到 egui。

mod switch;

pub use switch::{
    SwitchColors, SwitchHit, SwitchRow, SwitchStyle, TRACK_H, TRACK_W, switch_row, track_rect,
};

use egui::{
    Align, Color32, CornerRadius, FontId, Layout, Rect, Response, RichText, Sense, Stroke, Vec2,
};

use crate::chrome::SettingsPalette;
use crate::icons::{Icon, IconCache};
use crate::layout;
use crate::theme;

pub use crate::text::{text_width, truncate_to_width};

/// 单行按钮：文字超宽时省略，绝不折行。
///
/// 按钮的高度由所在行固定（工具栏 / 对话框 / 表单），一旦折行会顶高整行并压住
/// 相邻控件；统一用省略号收敛，完整语义仍可通过 tooltip / 无障碍文本获得。
pub fn text_button<'a>(text: impl egui::IntoAtoms<'a>) -> egui::Button<'a> {
    egui::Button::new(text).truncate()
}

/// 按钮的悬停说明（名称 + 一句话解释）。
///
/// 文案保持 `&'static str`：翻译表与按钮描述表本身就是静态字符串，
/// 模型每帧重建时不需要为此分配；浮窗内容只在真正悬停时由
/// [`hover_tip`] 组装。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct HoverTip {
    /// 按钮名称（浮窗第一行）。
    pub name: &'static str,
    /// 解释说明（浮窗第二行；空串 = 只显示名称）。
    pub description: &'static str,
}

impl HoverTip {
    /// 名称 + 解释。
    pub const fn new(name: &'static str, description: &'static str) -> Self {
        Self { name, description }
    }

    /// 只有名称的简短说明（窗口按钮等自明控件）。
    pub const fn name_only(name: &'static str) -> Self {
        Self {
            name,
            description: "",
        }
    }

    /// 是否没有任何文案（默认值 = 不显示浮窗）。
    pub const fn is_empty(self) -> bool {
        self.name.is_empty() && self.description.is_empty()
    }
}

/// 给响应挂统一悬停说明；空文案直接原样返回。
///
/// 用 `on_hover_ui` 而不是 `on_hover_text`：名称与解释分两行排版，
/// 且闭包只在浮窗真正显示时执行，不会为未悬停的按钮逐帧拼字符串。
pub fn hover_tip(response: Response, tip: HoverTip) -> Response {
    if tip.is_empty() || pointer_down(&response) {
        return response;
    }
    response.on_hover_ui(|ui| {
        ui.set_max_width(360.0);
        ui.label(
            RichText::new(tip.name)
                .size(theme::font::LABEL)
                .color(theme::text()),
        );
        if !tip.description.is_empty() {
            ui.label(
                RichText::new(tip.description)
                    .size(theme::font::SMALL)
                    .color(theme::text_muted()),
            );
        }
    })
}

/// 指针按住期间不弹说明：悬停浮窗只在「只是看看」时出现，
/// 既不遮挡用户正在按下的按钮，也避免 tooltip 层参与本次点击的命中竞争。
fn pointer_down(response: &Response) -> bool {
    response.ctx.input(|input| input.pointer.any_down())
}

/// 只有一句说明的悬停浮窗（动态 `String` / 单行文案场景）。
pub fn hover_text(response: Response, text: &str) -> Response {
    if text.is_empty() || pointer_down(&response) {
        response
    } else {
        response.on_hover_text(text)
    }
}

/// 指定尺寸的纯文本。
pub fn label(ui: &mut egui::Ui, text: impl Into<String>, size: f32, color: Color32) {
    ui.add(egui::Label::new(RichText::new(text.into()).size(size).color(color)).selectable(false));
}

/// 可点击的菜单文本（标题栏菜单 / 设置菜单）。
pub fn menu_label(ui: &mut egui::Ui, text: &str, selected: bool) -> Response {
    menu_label_sized(ui, text, selected, theme::font::BODY)
}

/// 指定字号的菜单文本。
pub fn menu_label_sized(ui: &mut egui::Ui, text: &str, selected: bool, size: f32) -> Response {
    let color = if selected {
        theme::accent()
    } else {
        theme::text()
    };
    ui.add(
        egui::Label::new(RichText::new(text).size(size).color(color))
            .selectable(false)
            .sense(Sense::click()),
    )
}

/// 路由栏按钮：48×48 命中区；`indicator` 为 Some 时点亮 2px 指示条。
pub fn route_button(
    ui: &mut egui::Ui,
    cache: &mut IconCache,
    icon: Icon,
    indicator: Option<Color32>,
    indicator_on_right: bool,
) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(layout::ROUTE_BAR_W), Sense::click());
    if let Some(color) = indicator {
        let x = if indicator_on_right {
            rect.right() - 2.0
        } else {
            rect.left()
        };
        ui.painter().rect_filled(
            egui::Rect::from_min_size(egui::pos2(x, rect.top()), Vec2::new(2.0, rect.height())),
            0,
            color,
        );
    }
    let image = cache.default_image(ui.ctx(), icon, 20.0);
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(Layout::centered_and_justified(egui::Direction::TopDown)),
    );
    child.add(egui::Button::image(image).frame(false));
    response
}

/// 图标按钮：固定外框尺寸，图标按生产尺寸绘制。
///
/// 注意：egui 0.37 的 `Button::fill/stroke` 会重新打开 frame，
/// 因此选中态用 `stroke(Stroke::NONE)` 而不是 `frame(false)`。
pub fn icon_button(
    ui: &mut egui::Ui,
    cache: &mut IconCache,
    icon: Icon,
    icon_size: f32,
    button_size: Vec2,
    selected: bool,
) -> Response {
    // 自绘而不是 `egui::Button`：`Button` 会把 `spacing.interact_size`（40×18）
    // 和 frame 内边距算进最小尺寸，导致「请求 25px 实际占 42px」——相邻工具按钮
    // 命中区互相重叠（真机表现：点第 2 个选择器却选中第 1 个）。
    // 这里按请求尺寸精确分配并手绘，几何与生产（上一代）逐像素一致。
    let (rect, response) = ui.allocate_exact_size(button_size, egui::Sense::click());
    if selected {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(4), theme::selected_bg());
    } else if response.hovered() {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(4), theme::hover_bg());
    }
    let image = cache.default_image(ui.ctx(), icon, icon_size);
    image.paint_at(
        ui,
        Rect::from_center_size(rect.center(), Vec2::splat(icon_size)),
    );
    response
}

/// 标题栏窗口按钮（45×29，图标 10）。
pub fn traffic_button(
    ui: &mut egui::Ui,
    cache: &mut IconCache,
    icon: Icon,
    close: bool,
) -> Response {
    let size = egui::vec2(layout::TRAFFIC_BTN_W, layout::TRAFFIC_BTN_H);
    // 先占位、先画悬停底色，再画图标：按钮自带绘制顺序是「图标在下、
    // 悬停底色在上」，会让图标被底色整个盖掉（真机表现为悬停即消失）。
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
    let image = cache.default_image(ui.ctx(), icon, layout::TRAFFIC_ICON);
    if response.hovered() {
        ui.painter().rect_filled(
            rect,
            0,
            if close {
                theme::close_hover()
            } else {
                theme::selected_bg()
            },
        );
    }
    let icon_rect = egui::Rect::from_center_size(
        rect.center(),
        egui::vec2(layout::TRAFFIC_ICON, layout::TRAFFIC_ICON),
    );
    image.paint_at(ui, icon_rect);
    // 纯图标按钮必须提供可访问名，否则无障碍树里是无名按钮。
    let label = match icon {
        Icon::WindowClose => "关闭窗口",
        Icon::WindowMax => "最大化窗口",
        Icon::WindowMin => "最小化窗口",
        _ => "窗口按钮",
    };
    let response = hover_tip(response, HoverTip::name_only(label));
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), label));
    response
}

/// 强调色主按钮（确认 / 保存）。
pub fn accent_button(ui: &mut egui::Ui, text: &str, size: Vec2) -> Response {
    let button = text_button(
        RichText::new(text)
            .size(theme::font::LABEL)
            .color(theme::on_accent()),
    )
    .fill(theme::accent())
    .corner_radius(CornerRadius::same(4));
    ui.add_sized(size, button)
}

/// 次级按钮（关闭 / 取消）。
pub fn secondary_button(ui: &mut egui::Ui, text: &str, size: Vec2) -> Response {
    let button = egui::Button::new(
        RichText::new(text)
            .size(theme::font::LABEL)
            .color(theme::text()),
    )
    .fill(theme::toolbar_bg())
    .corner_radius(CornerRadius::same(4))
    .truncate();
    ui.add_sized(size, button)
}

/// 工具栏小文本按钮（精度 / 数值）。
pub fn small_text_button(ui: &mut egui::Ui, text: &str, selected: bool) -> Response {
    let fill = if selected {
        theme::selected_bg()
    } else {
        theme::toolbar_bg()
    };
    let button = egui::Button::new(
        RichText::new(text)
            .size(theme::font::SMALL)
            .color(theme::text()),
    )
    .fill(fill)
    .corner_radius(CornerRadius::same(3))
    .truncate();
    ui.add_sized([44.0, 26.0], button)
}

/// 设置页下拉框字号（上一代 `pick_list` 默认 16）。
const SETTINGS_COMBO_TEXT: f32 = 16.0;
/// 设置页输入框字号（上一代 `text_input` 默认 16）。
const SETTINGS_INPUT_TEXT: f32 = 16.0;

/// 下拉框（设置页 / 工具栏）。
pub fn combo_box(
    ui: &mut egui::Ui,
    id: &str,
    selected: &str,
    options: &[String],
    width: f32,
    palette: &SettingsPalette,
) -> Option<usize> {
    let mut selected_index = None;
    // 生产 `pick_list` 高 32、左右内边距 8、边框 `background.strong`；
    // egui 默认按 `interact_size.y`(18) + 文本只有 24 高，必须显式对齐。
    let previous_padding = ui.spacing().button_padding;
    let previous_interact = ui.spacing().interact_size;
    ui.spacing_mut().button_padding.x = 8.0;
    ui.spacing_mut().interact_size.y = layout::SETTINGS_COMBO_H;
    // 生产 `pick_list` 按钮底色 = `background.weak`、文字 = `background.base.text`；
    // egui 默认按钮底色是中性灰，深浅主题都必须显式对齐。
    let previous_visuals = ui.visuals().clone();
    ui.visuals_mut().widgets.inactive.weak_bg_fill = palette.toolbar;
    ui.visuals_mut().widgets.inactive.bg_fill = palette.toolbar;
    ui.visuals_mut().widgets.inactive.fg_stroke.color = palette.text;
    let response = egui::ComboBox::from_id_salt(id)
        .selected_text(
            RichText::new(crate::text::truncate_to_width(
                ui,
                selected,
                SETTINGS_COMBO_TEXT,
                (width - 24.0).max(1.0),
            ))
            .size(SETTINGS_COMBO_TEXT)
            .color(palette.text),
        )
        .width(width)
        .show_ui(ui, |ui| {
            for (index, option) in options.iter().enumerate() {
                if ui
                    .selectable_label(
                        option.as_str() == selected,
                        RichText::new(option.as_str()).size(SETTINGS_COMBO_TEXT),
                    )
                    .clicked()
                {
                    selected_index = Some(index);
                }
            }
        });
    ui.spacing_mut().button_padding = previous_padding;
    ui.spacing_mut().interact_size = previous_interact;
    *ui.visuals_mut() = previous_visuals;
    let rect = response.response.rect;
    ui.painter().rect_stroke(
        rect,
        egui::CornerRadius::same(4),
        Stroke::new(1.0, palette.input_border),
        egui::StrokeKind::Inside,
    );
    selected_index
}

/// 单行数字输入框：外观对齐生产 `text_input`（高 31、1px `background.strong`
/// 边框、背景 `background.base`、左内边距 8、字号 16）。
///
/// `id` 由调用方给：输入框的焦点与草稿都需要**跨帧稳定**的标识，
/// 自动 id 会在行重排后漂移（见 [`draft_text_input`]）。
pub fn numeric_input(
    ui: &mut egui::Ui,
    value: &mut String,
    width: f32,
    palette: &SettingsPalette,
    id: egui::Id,
) -> Response {
    let (rect, _) =
        ui.allocate_exact_size(Vec2::new(width, layout::SETTINGS_INPUT_H), Sense::click());
    ui.painter().rect(
        rect,
        CornerRadius::same(4),
        palette.background,
        Stroke::new(1.0, palette.input_border),
        egui::StrokeKind::Inside,
    );
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect.shrink2(Vec2::new(8.0, 0.0)))
            .layout(Layout::left_to_right(Align::Center)),
    );
    child.add(
        egui::TextEdit::singleline(value)
            .id(id)
            .frame(egui::Frame::NONE)
            .font(FontId::proportional(SETTINGS_INPUT_TEXT))
            .text_color(palette.text)
            .desired_width(f32::INFINITY),
    )
}

/// 草稿键：`输入框 id + "draft"`。
fn draft_id(id: egui::Id) -> egui::Id {
    id.with("draft")
}

/// 聚焦期间由控件持有草稿的单行输入框。
///
/// 生产的字段值住在面板状态里，并按 `parse` 收口非法输入（空串、只输入 `-`
/// 这类中间态会被丢弃）。若输入框每帧都从状态重建文本，中间态就会被旧值顶
/// 回去——真机表现正是「全选删除无效、文字还在」。
///
/// 这里把草稿存在 `ctx.data`：**聚焦期间文本归控件**，失焦后仍以模型为唯一
/// 真相；聚焦的瞬间用模型值重建草稿，避免复活上一次被放弃的输入。
///
/// 返回 `(响应, 本帧文本)`；调用方按 `response.changed()` 决定是否回传动作。
pub fn draft_text_input(
    ui: &mut egui::Ui,
    id: egui::Id,
    model_value: &str,
    width: f32,
    palette: &SettingsPalette,
) -> (Response, String) {
    let focused = ui.memory(|m| m.has_focus(id));
    let draft = draft_id(id);
    let mut text = if focused {
        ui.ctx()
            .data(|d| d.get_temp::<String>(draft))
            .unwrap_or_else(|| model_value.to_owned())
    } else {
        model_value.to_owned()
    };
    let response = numeric_input(ui, &mut text, width, palette, id);
    if response.gained_focus() || response.changed() {
        ui.ctx().data_mut(|d| d.insert_temp(draft, text.clone()));
    } else if response.lost_focus() {
        ui.ctx().data_mut(|d| d.remove_temp::<String>(draft));
    }
    (response, text)
}

/// 固定尺寸的空白占位。
pub fn spacer(ui: &mut egui::Ui, width: f32) {
    ui.add_space(width);
}

/// 在固定矩形内居中绘制图标。
pub fn centered_icon(
    ui: &mut egui::Ui,
    cache: &mut IconCache,
    icon: Icon,
    size: f32,
    rect: egui::Rect,
) {
    let image = cache.default_image(ui.ctx(), icon, size);
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(Layout::centered_and_justified(egui::Direction::TopDown)),
    );
    child.add(image);
}

/// 对话框公共骨架的前半段：准备皮肤、铺内容区底色并裁出内容区。
///
/// 从 `dialog_frame` 拆出，供「只要骨架、不要固定标题」的对话框复用；
/// 严格保持原有调用顺序，返回收缩后的 `inner` 矩形。
///
/// # 参数
/// * `ui` — 对话框客户端区域的 `Ui`。
/// * `titlebar` — 是否让出顶部标题栏，原样传给 `layout::body_rect`。
/// * `pad` — 整窗内边距，用于从 `body` 收缩出内容区。
///
/// # 返回值
/// 内容区矩形 `inner`；当宽或高小于等于 0 时返回 `None`，
/// 调用方应据此提前返回，不再绘制其余内容。
pub fn dialog_body(ui: &mut egui::Ui, titlebar: bool, pad: f32) -> Option<Rect> {
    crate::skin::prepare(ui);

    let rect = ui.max_rect();
    let body = crate::layout::body_rect(rect, titlebar);
    ui.painter().rect_filled(body, 0, theme::base_bg());
    let inner = body.shrink(pad);
    if inner.width() <= 0.0 || inner.height() <= 0.0 {
        return None;
    }
    Some(inner)
}

/// 按给定矩形创建统一布局的内容区子 `Ui`（`top_down(Align::Min)`）。
///
/// 从 `scroll_child` 拆出，供不需要滚动条的对话框复用；
/// 只负责创建子 `Ui`，不配置滚动条与 `item_spacing`。
///
/// # 参数
/// * `ui` — 父级 `Ui`。
/// * `rect` — 子 `Ui` 的最大矩形。
///
/// # 返回值
/// 拥有所有权的子 `Ui`，调用方按需以 `&mut` 形式传给各绘制函数。
pub fn body_child(ui: &mut egui::Ui, rect: Rect) -> egui::Ui {
    ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(Layout::top_down(Align::Min)),
    )
}

/// 可滚动列表的公共子 `Ui` 脚手架。
///
/// 子 `Ui` 由 [`body_child`] 统一创建，再配置非浮动滚动条
/// （宽 8、内外边距均为 0），并把 `inactive / hovered / active` 三种状态
/// 的前景色分别设为 `theme::selected_bg()` / `theme::hover_border()` /
/// `theme::active_bg()`。返回拥有所有权的子 `Ui`，调用方按需以 `&mut`
/// 形式传给 `ScrollArea::show`。
///
/// # 参数
/// * `ui` — 父级 `Ui`。
/// * `rect` — 子 `Ui` 的最大矩形（即列表区矩形）。
///
/// # 返回值
/// 配置完成的子 `Ui`；调用方继续使用其子级绘制列表内容。
pub fn scroll_child(ui: &mut egui::Ui, rect: Rect) -> egui::Ui {
    let mut child = body_child(ui, rect);
    {
        let scroll = &mut child.spacing_mut().scroll;
        scroll.bar_width = 8.0;
        scroll.bar_inner_margin = 0.0;
        scroll.bar_outer_margin = 0.0;
        scroll.floating = false;
    }
    let visuals = child.visuals_mut();
    visuals.widgets.inactive.fg_stroke.color = theme::selected_bg();
    visuals.widgets.hovered.fg_stroke.color = theme::hover_border();
    visuals.widgets.active.fg_stroke.color = theme::active_bg();
    child
}

/// 对话框通用外框脚手架：准备皮肤、绘制整窗底色、裁出内容区并绘制标题。
///
/// 供使用 `crate::layout::body_rect` 让出标题栏的弹窗对话框复用，保证
/// 底色、内边距、非法尺寸提前返回以及标题绘制逐像素一致。骨架由
/// [`dialog_body`] 提供，标题沿用各对话框内 `label_block` 的画法：
/// 固定矩形 + 左对齐子 `Ui` + `truncate`。
///
/// # 参数
/// * `ui` — 对话框客户端区域的 `Ui`。
/// * `titlebar` — 是否让出顶部标题栏，原样传给 `layout::body_rect`。
/// * `pad` — 整窗内边距，用于从 `body` 收缩出内容区。
/// * `title_h` — 标题标签所占矩形的高度。
/// * `title` — 标题文本。
///
/// # 返回值
/// 成功时返回内容区矩形 `inner`；当宽或高小于等于 0 时返回 `None`，
/// 调用方应据此提前返回，不再绘制其余内容。
pub fn dialog_frame(
    ui: &mut egui::Ui,
    titlebar: bool,
    pad: f32,
    title_h: f32,
    title: &str,
) -> Option<Rect> {
    let inner = dialog_body(ui, titlebar, pad)?;

    // 标题画法与对话框内的 label_block 完全一致，避免任何像素级偏差。
    let mut title_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(Rect::from_min_size(
                inner.min,
                Vec2::new(inner.width(), title_h),
            ))
            .layout(Layout::left_to_right(Align::Center)),
    );
    title_ui.add(
        egui::Label::new(RichText::new(title).size(18.0).color(theme::text()))
            .selectable(false)
            .truncate(),
    );
    Some(inner)
}
