//! 通用右键菜单绘制：深色面板 / 分隔线 / 行（图标 + 文字或纯图标）/ 聚焦框 / 滚动条。
//!
//! 配色与交互常量为全 crate 右键菜单的唯一定义处，数值与钢琴卷帘菜单
//! 原实现逐项一致（面板固定深色，不跟随主题）。

use egui::{Color32, CornerRadius, FontId, Rect, Stroke, StrokeKind, Vec2};

use super::geometry::MenuLayout;
use super::{
    FOCUS_RING, ICON, ICON_DISABLED, ICON_GAP, MenuMode, MenuRequest, PANEL_BG, ROW_HOVER, ROW_PAD,
    ROW_PRESSED, SCROLL_BAR_GAP, SCROLL_BAR_W, SCROLL_THUMB, SCROLL_TRACK, SEPARATOR, TEXT,
    TEXT_DISABLED, TEXT_SIZE,
};
use crate::chrome::right_panel::record_rect;
use crate::icons::IconCache;

/// 图标列模式的图标边长。
const ICON_COLUMN_ICON: f32 = 36.0;

/// 绘制整块面板；返回本帧被点击的行下标（摊平序）。
pub(super) fn panel(
    ui: &egui::Ui,
    req: &MenuRequest<'_>,
    flat: &[&super::MenuItemSpec],
    layout: &MenuLayout,
    focus_row: Option<usize>,
    icons: &mut IconCache,
) -> Option<usize> {
    let painter = ui.painter().with_clip_rect(req.available);
    painter.rect(
        layout.panel,
        CornerRadius::same(8),
        PANEL_BG,
        Stroke::new(0.0, Color32::TRANSPARENT),
        StrokeKind::Inside,
    );

    draw_separators(ui, layout);
    let clicked = draw_rows(ui, req, flat, layout, icons);
    draw_focus(ui, layout, focus_row);
    draw_scrollbar(ui, layout);
    clicked
}

/// 组间分隔线（随滚动一起移动）。
fn draw_separators(ui: &egui::Ui, layout: &MenuLayout) {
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
            Stroke::new(1.0, SEPARATOR),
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
            painter.rect_filled(rect, CornerRadius::same(4), crate::theme::accent_strong());
        } else if pressed {
            painter.rect_filled(rect, CornerRadius::same(4), ROW_PRESSED);
        } else if hovered {
            painter.rect_filled(rect, CornerRadius::same(4), ROW_HOVER);
        }
        let tint = Some(if spec.enabled { TEXT } else { ICON_DISABLED });
        match req.mode {
            MenuMode::Text => draw_text_row(&painter, rect, spec, reserve_icons, icons),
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
        let response = apply_tooltip(req.mode, spec, response);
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
) {
    let mut label_x = rect.left() + ROW_PAD;
    if reserve_icons {
        if let Some(icon) = spec.icon {
            let icon_rect = Rect::from_center_size(
                egui::pos2(rect.left() + ROW_PAD + ICON * 0.5, rect.center().y),
                Vec2::splat(ICON),
            );
            icons.paint_tinted(
                painter,
                icon,
                icon_rect,
                Some(if spec.enabled { TEXT } else { ICON_DISABLED }),
            );
        }
        label_x += ICON + ICON_GAP;
    }
    let color = if spec.enabled { TEXT } else { TEXT_DISABLED };
    let galley = painter.layout_no_wrap(spec.label.clone(), FontId::proportional(TEXT_SIZE), color);
    // 面板固定深色：启用项 near-white、禁用项置灰，galley 覆盖色与版面色一致。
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
) -> egui::Response {
    if !spec.enabled && !spec.hint.is_empty() {
        let hint = spec.hint.clone();
        return response.on_hover_ui(|ui| {
            egui::Frame::new()
                .fill(Color32::from_rgba_premultiplied(20, 20, 26, 245))
                .inner_margin(egui::Margin::symmetric(6, 3))
                .corner_radius(CornerRadius::same(4))
                .show(ui, |ui| {
                    ui.label(
                        egui::RichText::new(hint)
                            .size(11.0)
                            .color(Color32::from_rgb(150, 150, 158)),
                    );
                });
        });
    }
    if mode == MenuMode::IconColumn {
        return response.on_hover_text(spec.label.clone());
    }
    response
}

/// 键盘聚焦框（只在用过方向键且焦点行完整可见时出现）。
fn draw_focus(ui: &egui::Ui, layout: &MenuLayout, focus_row: Option<usize>) {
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
        Stroke::new(1.5, FOCUS_RING),
        StrokeKind::Inside,
    );
}

/// 内容高于视口时在右缘画细滚动条。
fn draw_scrollbar(ui: &egui::Ui, layout: &MenuLayout) {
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
    painter.rect_filled(track, CornerRadius::same(2), SCROLL_TRACK);

    let ratio = layout.content.height() / layout.content_height;
    let thumb_h = (track.height() * ratio).max(24.0).min(track.height());
    let travel = (track.height() - thumb_h).max(0.0);
    let top = track.top() + travel * (layout.scroll / max);
    let thumb = Rect::from_min_size(
        egui::pos2(track.left(), top),
        Vec2::new(track.width(), thumb_h),
    );
    painter.rect_filled(thumb, CornerRadius::same(2), SCROLL_THUMB);
}
