//! 通用右键菜单绘制：主题面板 / 分隔线 / 行（图标 + 文字或纯图标）/ 聚焦框 / 滚动条。
//!
//! 配色唯一定义在 `super::palette::MenuPalette`（从主题色板派生，暗亮自适应）；
//! 本文件只负责把色板画到面板上（另叠淡入衰减）。

use egui::{Color32, CornerRadius, FontId, Rect, Stroke, StrokeKind, Vec2};

use super::geometry::MenuLayout;
use super::{
    ICON, ICON_GAP, MenuMode, MenuPalette, MenuRequest, ROW_PAD, SCROLL_BAR_GAP, SCROLL_BAR_W,
    TEXT_SIZE,
};
use crate::chrome::right_panel::record_rect;
use crate::icons::IconCache;

/// 图标列模式的图标边长。
const ICON_COLUMN_ICON: f32 = 36.0;

/// 淡入衰减：预乘颜色四分量同比缩放（alpha=1 时原色返回）。
fn faded(color: Color32, alpha: f32) -> Color32 {
    if alpha >= 0.999 {
        return color;
    }
    let a = alpha.clamp(0.0, 1.0);
    Color32::from_rgba_premultiplied(
        (f32::from(color.r()) * a) as u8,
        (f32::from(color.g()) * a) as u8,
        (f32::from(color.b()) * a) as u8,
        (f32::from(color.a()) * a) as u8,
    )
}

/// 绘制整块面板；返回本帧被点击的行下标（摊平序）。
/// `alpha` 为打开/重开淡入进度（1 = 终态原色）。
pub(super) fn panel(
    ui: &egui::Ui,
    req: &MenuRequest<'_>,
    flat: &[&super::MenuItemSpec],
    layout: &MenuLayout,
    focus_row: Option<usize>,
    icons: &mut IconCache,
    alpha: f32,
) -> Option<usize> {
    // 配色每帧从当前主题派生：切主题即时生效，菜单打开期间也跟随。
    let palette = MenuPalette::current();
    let painter = ui.painter().with_clip_rect(req.available);
    painter.rect(
        layout.panel,
        CornerRadius::same(8),
        faded(palette.panel_bg, alpha),
        // 主题底与画布/侧栏底可能同色（深色 card_bg == 卷帘底），
        // 1px 边框是面板轮廓的唯一分界（与标题栏菜单浮层同口径）。
        Stroke::new(1.0, faded(palette.border, alpha)),
        StrokeKind::Inside,
    );

    draw_separators(ui, layout, &palette, alpha);
    let clicked = draw_rows(ui, req, flat, layout, icons, &palette, alpha);
    draw_focus(ui, layout, focus_row, &palette, alpha);
    draw_scrollbar(ui, layout, &palette, alpha);
    clicked
}

/// 组间分隔线（随滚动一起移动）。
fn draw_separators(ui: &egui::Ui, layout: &MenuLayout, palette: &MenuPalette, alpha: f32) {
    let painter = ui.painter().with_clip_rect(layout.content);
    let sep_h = layout.params.separator_h;
    for group in layout.groups.iter().skip(1) {
        let y = layout.content.top() + group.top - layout.scroll - sep_h * 0.5;
        if y < layout.content.top() || y > layout.content.bottom() {
            continue;
        }
        painter.line_segment(
            [
                egui::pos2(layout.content.left() + 2.0, y),
                egui::pos2(layout.content.right() - 2.0, y),
            ],
            Stroke::new(1.0, faded(palette.separator, alpha)),
        );
    }
}

/// 逐行绘制并注册命中；只对落在视口内的部分创建交互。
fn draw_rows(
    ui: &egui::Ui,
    req: &MenuRequest<'_>,
    flat: &[&super::MenuItemSpec],
    layout: &MenuLayout,
    icons: &mut IconCache,
    palette: &MenuPalette,
    alpha: f32,
) -> Option<usize> {
    let reserve_icons = req.mode == MenuMode::Text && flat.iter().any(|spec| spec.icon.is_some());
    let mut clicked = None;
    for (row, spec) in flat.iter().enumerate() {
        let rect = super::geometry::item_rect(layout, row);
        if let Some(key) = &spec.record_key {
            record_rect(ui.ctx(), key.clone(), rect);
        }
        let visible = rect.intersect(layout.content);
        if visible.width() <= 0.0 || visible.height() <= 0.0 {
            continue;
        }
        let response = ui.interact(
            visible,
            egui::Id::unique((req.salt, "row", row)),
            egui::Sense::click(),
        );
        let pressed = spec.enabled && response.is_pointer_button_down_on();
        let hovered = spec.enabled && response.hovered();
        let painter = ui
            .painter()
            .with_clip_rect(layout.content)
            .with_clip_rect(req.available);
        if spec.selected {
            // 当前值行：主题强调色填充（优先于悬停/按下，与数值选择器旧网格一致）。
            painter.rect_filled(
                rect,
                CornerRadius::same(4),
                faded(palette.selected_fill, alpha),
            );
        } else if pressed {
            painter.rect_filled(
                rect,
                CornerRadius::same(4),
                faded(palette.row_pressed, alpha),
            );
        } else if hovered {
            painter.rect_filled(rect, CornerRadius::same(4), faded(palette.row_hover, alpha));
        }
        // 图标 tint：选中行落在强调色填充上，必须用填充对比色（黑/白随亮度翻转），
        // 不能沿用正文色；其余行启用取正文色、置灰取置灰图标色。
        let tint = Some(faded(
            if spec.selected {
                palette.selected_text
            } else if spec.enabled {
                palette.text
            } else {
                palette.icon_disabled
            },
            alpha,
        ));
        match req.mode {
            MenuMode::Text => {
                draw_text_row(&painter, rect, spec, reserve_icons, icons, palette, alpha)
            }
            MenuMode::IconColumn => {
                if let Some(icon) = spec.icon {
                    let icon_rect =
                        Rect::from_center_size(rect.center(), Vec2::splat(ICON_COLUMN_ICON));
                    icons.paint_tinted(&painter, icon, icon_rect, tint);
                }
            }
        }
        let response = response.on_hover_cursor(if spec.enabled {
            egui::CursorIcon::PointingHand
        } else {
            egui::CursorIcon::NotAllowed
        });
        let response = apply_tooltip(req.mode, spec, response, palette, alpha);
        if spec.enabled && response.clicked() {
            clicked = Some(row);
        }
    }
    clicked
}

/// 文字行：图标槽（任一行有图标时整列预留）+ 标签。
fn draw_text_row(
    painter: &egui::Painter,
    rect: Rect,
    spec: &super::MenuItemSpec,
    reserve_icons: bool,
    icons: &mut IconCache,
    palette: &MenuPalette,
    alpha: f32,
) {
    // 选中行文字/图标落在强调色填充上：用填充对比色（亮填充深字、暗填充白字）；
    // 普通行启用取主题正文色（暗主题亮字、亮主题深字）、置灰取主题弱化色。
    let (icon_color, text_color) = if spec.selected {
        (palette.selected_text, palette.selected_text)
    } else if spec.enabled {
        (palette.text, palette.text)
    } else {
        (palette.icon_disabled, palette.text_disabled)
    };
    let mut label_x = rect.left() + ROW_PAD;
    if reserve_icons {
        if let Some(icon) = spec.icon {
            let icon_rect = Rect::from_center_size(
                egui::pos2(rect.left() + ROW_PAD + ICON * 0.5, rect.center().y),
                Vec2::splat(ICON),
            );
            icons.paint_tinted(painter, icon, icon_rect, Some(faded(icon_color, alpha)));
        }
        label_x += ICON + ICON_GAP;
    }
    let color = faded(text_color, alpha);
    let galley = painter.layout_no_wrap(spec.label.clone(), FontId::proportional(TEXT_SIZE), color);
    painter.galley(
        egui::pos2(label_x, rect.center().y - galley.size().y * 0.5),
        galley,
        color,
    );
}

/// 行悬停提示：置灰项优先说明原因（自定义深框，与钢琴卷帘一致）；
/// 图标列模式下可用项提示标签；文字行可用项不提示（文字已可见）。
fn apply_tooltip(
    mode: MenuMode,
    spec: &super::MenuItemSpec,
    response: egui::Response,
    palette: &MenuPalette,
    alpha: f32,
) -> egui::Response {
    if !spec.enabled && !spec.hint.is_empty() {
        let hint = spec.hint.clone();
        // 提示框跟随主题：弱底（toolbar_bg）+ 弱底正文色 + 边框，与面板同系。
        let fill = faded(palette.tooltip_fill, alpha);
        let text = faded(palette.tooltip_text, alpha);
        let stroke = Stroke::new(1.0, faded(palette.border, alpha));
        return response.on_hover_ui(|ui| {
            egui::Frame::new()
                .fill(fill)
                .stroke(stroke)
                .inner_margin(egui::Margin::symmetric(6, 3))
                .corner_radius(CornerRadius::same(4))
                .show(ui, |ui| {
                    ui.label(egui::RichText::new(hint).size(11.0).color(text));
                });
        });
    }
    if mode == MenuMode::IconColumn {
        return response.on_hover_text(spec.label.clone());
    }
    response
}

/// 键盘聚焦框（只在用过方向键且焦点行完整可见时出现）。
fn draw_focus(
    ui: &egui::Ui,
    layout: &MenuLayout,
    focus_row: Option<usize>,
    palette: &MenuPalette,
    alpha: f32,
) {
    let Some(row) = focus_row else {
        return;
    };
    let rect = super::geometry::item_rect(layout, row);
    if rect == Rect::NOTHING || !layout.content.contains_rect(rect) {
        return;
    }
    ui.painter().with_clip_rect(layout.content).rect_stroke(
        rect.shrink(1.0),
        CornerRadius::same(4),
        Stroke::new(1.5, faded(palette.focus_ring, alpha)),
        StrokeKind::Inside,
    );
}

/// 内容高于视口时在右缘画细滚动条。
fn draw_scrollbar(ui: &egui::Ui, layout: &MenuLayout, palette: &MenuPalette, alpha: f32) {
    let max = layout.max_scroll();
    if max <= 0.0 {
        return;
    }
    let right = layout.panel.right() - SCROLL_BAR_GAP;
    let track = Rect::from_min_max(
        egui::pos2(right - SCROLL_BAR_W, layout.content.top()),
        egui::pos2(right, layout.content.bottom()),
    );
    let painter = ui.painter().with_clip_rect(layout.panel);
    painter.rect_filled(
        track,
        CornerRadius::same(2),
        faded(palette.scroll_track, alpha),
    );

    let ratio = layout.content.height() / layout.content_height;
    let thumb_h = (track.height() * ratio).max(24.0).min(track.height());
    let travel = (track.height() - thumb_h).max(0.0);
    let top = track.top() + travel * (layout.scroll / max);
    let thumb = Rect::from_min_size(
        egui::pos2(track.left(), top),
        Vec2::new(track.width(), thumb_h),
    );
    painter.rect_filled(
        thumb,
        CornerRadius::same(2),
        faded(palette.scroll_thumb, alpha),
    );
}

#[cfg(test)]
mod tests {
    use super::faded;
    use egui::Color32;

    #[test]
    fn faded_scales_premultiplied_and_keeps_terminal_color() {
        // 中性样例色（与任何主题色板无关，只验缩放算术）。
        let panel = Color32::from_rgba_premultiplied(32, 64, 128, 200);
        assert_eq!(faded(panel, 1.0), panel, "终态必须原色返回");
        let half = faded(panel, 0.5);
        assert_eq!(half.a(), 100, "200*0.5 应为 100，实际 {half:?}");
        assert_eq!(half.r(), 16, "32*0.5 应为 16，实际 {half:?}");
        assert_eq!(faded(panel, 0.0), Color32::TRANSPARENT);
    }
}
