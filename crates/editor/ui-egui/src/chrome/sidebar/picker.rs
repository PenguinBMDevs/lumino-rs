//! 音轨取色器 / 端口·通道选择器。
//!
//! - 取色器：色块网格（自定义绘制），几何与 上一代 一致（色块 20 / 间距 4 /
//!   每行 4 个（8 色 + 恢复默认）/ 内边距 8），仅图层与关闭走统一浮层路径；
//! - 数值选择器：经通用菜单模板（[`crate::context_menu`]）的文字行式单列，
//!   行为/样式与其他右键菜单统一，当前值行强调色填充底；
//! - 面板右对齐到面板内容右缘 −8、纵向贴目标行顶部 +8 锚定，贴边翻转钳入内容区；
//! - 关闭：面板外主键点击 / Esc（与模板一致），元素与面板底同层绘制。

use egui::{Color32, CornerRadius, Pos2, Rect, Sense, Stroke, StrokeKind, Vec2};

use super::super::{SidebarColorPickerModel, SidebarNumericPickerKind, SidebarNumericPickerModel};
use super::panel_action::{self, SidebarPanelAction};
use crate::context_menu::{MenuItemSpec, MenuMode, MenuOutcome, MenuPalette, MenuRequest};
use crate::icons::IconCache;

/// 色块直径。
const SWATCH: f32 = 20.0;
/// 元素间距。
const SPACING: f32 = 4.0;
/// 每行元素数（取色器）。
const PER_ROW: usize = 4;
/// 面板内边距。
const PAD: f32 = 8.0;
/// 面板与目标行的纵向偏移。
const OFFSET_Y: f32 = 8.0;
/// 面板与内容右缘的水平间距。
const RIGHT_MARGIN: f32 = 8.0;

/// 预设音轨颜色（与 上一代 `TRACK_COLORS` 逐项一致）。
pub const TRACK_COLORS: [Color32; 8] = [
    Color32::from_rgb(217, 38, 38),
    Color32::from_rgb(38, 191, 89),
    Color32::from_rgb(38, 115, 217),
    Color32::from_rgb(217, 191, 26),
    Color32::from_rgb(191, 38, 191),
    Color32::from_rgb(38, 191, 191),
    Color32::from_rgb(242, 128, 38),
    Color32::from_rgb(128, 128, 128),
];

// 面板底色 / 悬停底色：与右键菜单模板共用同一主题色板
// （[`MenuPalette`]，暗亮自适应），不再另维护一份深色值。

/// 取色器面板尺寸（每行最多 4 个）。
fn panel_size(count: usize, item: f32) -> Vec2 {
    let rows = count.div_ceil(PER_ROW);
    let cols = count.min(PER_ROW);
    Vec2::new(
        cols as f32 * item + (cols.saturating_sub(1)) as f32 * SPACING + PAD * 2.0,
        rows as f32 * item + rows.saturating_sub(1) as f32 * SPACING + PAD * 2.0,
    )
}

/// 面板左上角：右对齐到内容右缘 −8，纵向贴目标行 +8。
fn panel_pos(content: Rect, anchor: Rect, size: Vec2) -> Pos2 {
    Pos2::new(
        (content.right() - RIGHT_MARGIN - size.x).max(content.left()),
        anchor.top() + OFFSET_Y,
    )
}

/// 第 `index` 个元素在面板内的矩形。
fn cell(origin: Pos2, index: usize, item: f32) -> Rect {
    Rect::from_min_size(
        Pos2::new(
            origin.x + PAD + (index % PER_ROW) as f32 * (item + SPACING),
            origin.y + PAD + (index / PER_ROW) as f32 * (item + SPACING),
        ),
        Vec2::splat(item),
    )
}

/// 面板外关闭判定（与菜单模板同口径：内容区内主键点面板外 / Esc）。
fn outside_closed(ui: &egui::Ui, content: Rect, panel: Rect) -> bool {
    let escape = ui.input(|i| i.key_pressed(egui::Key::Escape));
    let outside = ui.input(|i| {
        i.pointer.primary_clicked()
            && i.pointer
                .interact_pos()
                .is_some_and(|pos| content.contains(pos) && !panel.contains(pos))
    });
    escape || outside
}

/// 音轨取色器（网格自定义绘制，经统一浮层图层）；返回本帧动作。
pub(super) fn color_picker(
    ui: &egui::Ui,
    content: Rect,
    anchor: Rect,
    model: &SidebarColorPickerModel,
) -> Option<SidebarPanelAction> {
    // 8 色排 2 行 + 1 行「恢复默认」。
    let count = TRACK_COLORS.len() + 1;
    let size = panel_size(count, SWATCH);
    let panel = Rect::from_min_size(panel_pos(content, anchor, size), size);
    let mut clicked = None;
    crate::chrome::floating_panel(ui.ctx(), "lumino.sidebar.color-picker", panel, |ui| {
        let palette = MenuPalette::current();
        ui.painter().rect(
            panel,
            CornerRadius::same(8),
            palette.panel_bg,
            Stroke::new(1.0, palette.border),
            StrokeKind::Inside,
        );
        clicked = Some(draw_swatches(ui, panel, model));
        None
    });
    clicked.flatten().or_else(|| {
        outside_closed(ui, content, panel)
            .then_some(SidebarPanelAction::ColorPickerClosed(model.track_id))
    })
}

/// 色块网格绘制（8 色 + 恢复默认钮），返回本帧点击动作。
fn draw_swatches(
    ui: &mut egui::Ui,
    panel: Rect,
    model: &SidebarColorPickerModel,
) -> Option<SidebarPanelAction> {
    let palette = MenuPalette::current();
    let mut clicked = None;
    for (index, color) in TRACK_COLORS.iter().enumerate() {
        let cell = cell(panel.min, index, SWATCH);
        let response = ui.interact(cell, ui.scope_id().with(("swatch", index)), Sense::click());
        // 色块含义不能只靠颜色本身传达：悬停时给出可读的 RGB 值。
        let response = response.on_hover_ui(|ui| {
            ui.label(format!(
                "RGB #{:02X}{:02X}{:02X}",
                color.r(),
                color.g(),
                color.b()
            ));
        });
        ui.painter()
            .circle_filled(cell.center(), SWATCH / 2.0, *color);
        if response.hovered() {
            // 悬停描边用主题正文色：亮主题下描深色、暗主题下描浅色，均与面板底可分；
            // 写死的白描在浅色面板上会隐形。
            ui.painter()
                .circle_stroke(cell.center(), SWATCH / 2.0, Stroke::new(1.0, palette.text));
        }
        if response.clicked() {
            clicked = Some(SidebarPanelAction::ColorPicked {
                track_id: model.track_id,
                rgb: (color.r(), color.g(), color.b()),
            });
        }
    }

    // 「恢复默认」：灰边圆 + 红色斜杠（与 上一代 `reset_button` 同观感）。
    let reset = cell(panel.min, TRACK_COLORS.len(), SWATCH);
    let response = ui.interact(reset, ui.scope_id().with("reset"), Sense::click());
    let response = crate::widgets::hover_text(response, model.reset_tooltip);
    ui.painter().circle_stroke(
        reset.center(),
        SWATCH / 2.0,
        Stroke::new(1.0, palette.text_disabled),
    );
    if response.hovered() {
        ui.painter()
            .circle_filled(reset.center(), SWATCH / 2.0, palette.row_hover);
    }
    let inset = SWATCH / 2.0 - 3.0;
    ui.painter().line_segment(
        [
            Pos2::new(reset.center().x - inset, reset.center().y + inset),
            Pos2::new(reset.center().x + inset, reset.center().y - inset),
        ],
        Stroke::new(2.0, Color32::from_rgb(230, 26, 26)),
    );
    if response.clicked() {
        clicked = Some(SidebarPanelAction::ColorReset(model.track_id));
    }
    clicked
}

/// 端口 / 通道选择器（模板文字行式单列）；返回本帧动作。
///
/// 它由菜单项主键点击触发（非右键坐标），锚目标行而非光标，不适用右键
/// 菜单「光标东南 OFFSET」统一口径。右对齐手法：锚点取内容右缘 −8 处，
/// 模板 `place` 的钳位上界（`right − panel_w − offset`）把右缘顶齐 −8。
pub(super) fn numeric_picker(
    ui: &egui::Ui,
    content: Rect,
    anchor: Rect,
    model: &SidebarNumericPickerModel,
    icons: &mut IconCache,
) -> Option<SidebarPanelAction> {
    let groups = vec![
        (0..model.choices as usize)
            .map(|value| {
                let label = if model.kind_label.is_empty() {
                    (value + 1).to_string()
                } else {
                    format!("{} {}", model.kind_label, value + 1)
                };
                MenuItemSpec::new(label, None, true, String::new())
                    .with_selected(value == model.current as usize)
                    .with_record_key(format!("sidebar-picker:item:{value}"))
            })
            .collect::<Vec<_>>(),
    ];
    let (salt, closed) = match model.kind {
        SidebarNumericPickerKind::Port => (
            "lumino.sidebar.port-picker",
            SidebarPanelAction::PortPickerClosed(model.track_id),
        ),
        SidebarNumericPickerKind::Channel => (
            "lumino.sidebar.channel-picker",
            SidebarPanelAction::ChannelPickerClosed(model.track_id),
        ),
    };
    let req = MenuRequest {
        position: Pos2::new(content.right() - RIGHT_MARGIN, anchor.top()),
        available: content,
        groups: &groups,
        mode: MenuMode::Text,
        salt,
        offset: OFFSET_Y,
        panel_record_key: None,
        backdrop_record_key: None,
    };
    match crate::context_menu::show(ui, icons, &req) {
        Some(MenuOutcome::Clicked(value)) => Some(match model.kind {
            SidebarNumericPickerKind::Port => SidebarPanelAction::PortPicked {
                track_id: model.track_id,
                value: value as u8,
            },
            SidebarNumericPickerKind::Channel => SidebarPanelAction::ChannelPicked {
                track_id: model.track_id,
                value: value as u8,
            },
        }),
        Some(MenuOutcome::Closed) => Some(closed),
        // 本选择器无子菜单条目，该结果不可达。
        Some(MenuOutcome::SubmenuClicked { .. }) => None,
        None => None,
    }
}

/// 便捷：把选择器动作写进通道。
pub(super) fn emit(ctx: &egui::Context, action: Option<SidebarPanelAction>) {
    if let Some(action) = action {
        panel_action::push_action(ctx, action);
    }
}
