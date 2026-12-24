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
use crate::icons::{Icon, IconCache};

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

/// 本帧绘制命中汇总（主面板 + 子面板）。
#[derive(Debug, Default)]
pub(super) struct PanelHit {
    /// 被点中的叶子行（摊平序）。
    pub clicked: Option<usize>,
    /// 被点中的子项（父项摊平序, 子项序）。
    pub submenu_clicked: Option<(usize, usize)>,
    /// 被点击的主菜单父项（摊平序；只展开不回传条目点击）。
    pub parent_clicked: Option<usize>,
}

/// 子面板绘制参数（几何与子项由 `super::submenu::state` 构建）。
pub(super) struct SubmenuDraw<'a> {
    /// 父项下标（摊平序）。
    pub parent: usize,
    /// 子项条目。
    pub specs: &'a [&'a super::MenuItemSpec],
    /// 子面板布局。
    pub layout: &'a MenuLayout,
    /// 子菜单键盘焦点行（用过方向键且子菜单展开时）。
    pub focus_row: Option<usize>,
}

/// 单列行绘制的命中汇总。
#[derive(Debug, Default)]
struct RowsHit {
    clicked: Option<usize>,
    parent_clicked: Option<usize>,
}

/// 面板背景（主/子面板同口径：主题底 + 1px 边框，边框是同色底时的唯一分界）。
fn draw_panel_bg(painter: &egui::Painter, rect: Rect, palette: &MenuPalette, alpha: f32) {
    painter.rect(
        rect,
        CornerRadius::same(8),
        faded(palette.panel_bg, alpha),
        Stroke::new(1.0, faded(palette.border, alpha)),
        StrokeKind::Inside,
    );
}

/// 绘制参数包（焦点行 / 子面板 / 淡入进度）。
pub(super) struct PanelPaint<'a> {
    /// 主菜单键盘焦点行（用过方向键时）。
    pub focus_row: Option<usize>,
    /// 展开中的子菜单（无则 `None`）。
    pub submenu: Option<&'a SubmenuDraw<'a>>,
    /// 打开/重开淡入进度（1 = 终态原色）。
    pub alpha: f32,
}

/// 绘制整块面板（+ 展开时的子面板，与主面板同套配色/行渲染）。
pub(super) fn panel(
    ui: &egui::Ui,
    req: &MenuRequest<'_>,
    flat: &[&super::MenuItemSpec],
    layout: &MenuLayout,
    paint: &PanelPaint<'_>,
    icons: &mut IconCache,
) -> PanelHit {
    // 配色每帧从当前主题派生：切主题即时生效，菜单打开期间也跟随。
    let palette = MenuPalette::current();
    let alpha = paint.alpha;
    let painter = ui.painter().with_clip_rect(req.available);
    draw_panel_bg(&painter, layout.panel, &palette, alpha);

    draw_separators(ui, layout, &palette, alpha);
    let open_parent = paint.submenu.map(|sub| sub.parent);
    let main_hit = draw_rows(
        ui,
        req,
        flat,
        layout,
        icons,
        &RowPaint {
            palette: &palette,
            alpha,
            open_parent,
            id_tag: "row",
        },
    );
    let mut hit = PanelHit {
        clicked: main_hit.clicked,
        submenu_clicked: None,
        parent_clicked: main_hit.parent_clicked,
    };
    if let Some(sub) = paint.submenu {
        // 子面板与主面板同一套配色/行渲染（风格一致的唯一保证：同一函数画两块）。
        draw_panel_bg(&painter, sub.layout.panel, &palette, alpha);
        record_rect(ui.ctx(), format!("{}:submenu", req.salt), sub.layout.panel);
        let sub_hit = draw_rows(
            ui,
            req,
            sub.specs,
            sub.layout,
            icons,
            &RowPaint {
                palette: &palette,
                alpha,
                open_parent: None,
                id_tag: "subrow",
            },
        );
        if let Some(child) = sub_hit.clicked {
            hit.submenu_clicked = Some((sub.parent, child));
        }
        draw_focus(ui, sub.layout, sub.focus_row, &palette, alpha);
    }
    draw_focus(ui, layout, paint.focus_row, &palette, alpha);
    draw_scrollbar(ui, layout, &palette, alpha);
    hit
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

/// 行绘制参数包（色板 / 淡入 / 展开中父行）。
struct RowPaint<'a> {
    /// 本帧主题色板。
    palette: &'a MenuPalette,
    /// 打开/重开淡入进度。
    alpha: f32,
    /// 当前展开子菜单的父行（主画布调用时传入）：其底色保持悬停态，
    /// 指针移进子面板后父行不“失焦”。
    open_parent: Option<usize>,
    /// 命中 Id 标签（主面板 "row" / 子面板 "subrow"）：同盐同行号若同 Id，
    /// 主行与子项的 hover/click 状态会在 egui 里互相串扰。
    id_tag: &'static str,
}

/// 逐行绘制并注册命中；只对落在视口内的部分创建交互。
fn draw_rows(
    ui: &egui::Ui,
    req: &MenuRequest<'_>,
    flat: &[&super::MenuItemSpec],
    layout: &MenuLayout,
    icons: &mut IconCache,
    paint: &RowPaint<'_>,
) -> RowsHit {
    let palette = paint.palette;
    let alpha = paint.alpha;
    let open_parent = paint.open_parent;
    let reserve_icons = req.mode == MenuMode::Text && flat.iter().any(|spec| spec.icon.is_some());
    let mut hit = RowsHit::default();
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
            egui::Id::unique((req.salt, paint.id_tag, row)),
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
        } else if hovered || open_parent == Some(row) {
            // 展开中的父行保持悬停底：指针在子面板里时父行仍须“亮着”。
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
            // 父项点击只展开（不回传条目点击）；叶子行点击回传下标。
            if spec.submenu.is_empty() {
                hit.clicked = Some(row);
            } else {
                hit.parent_clicked = Some(row);
            }
        }
    }
    hit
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
    // 父项行尾展开指示（现成 submenu-expand-indicator，与行图标同色同尺寸；
    // 行宽测算已为它预留 ICON + ICON_GAP，见 `row_width`）。
    if !spec.submenu.is_empty() {
        let chevron = Rect::from_center_size(
            egui::pos2(rect.right() - ROW_PAD - ICON * 0.5, rect.center().y),
            Vec2::splat(ICON),
        );
        icons.paint_tinted(
            painter,
            Icon::AngleRight,
            chevron,
            Some(faded(icon_color, alpha)),
        );
    }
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
