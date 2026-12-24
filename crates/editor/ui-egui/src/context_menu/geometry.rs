//! 通用右键菜单几何：分组、面板放置（贴边翻转钳位）、行矩形与滚动钳位。
//!
//! 纯几何、不依赖绘制：行宽由调用方按模式测得后传入，`place` 纯函数可在
//! 无 `egui::Context` 的测试里直接调用。由钢琴卷帘菜单几何泛化而来
//! （行高 / 行距 / 分隔线 / 内边距参数化），数值与卷帘原实现逐项一致。

use egui::{Pos2, Rect, Vec2};

use super::{PADDING, ROW_H, SEPARATOR_H};

/// 单列内一个分组的几何（内容区坐标系，不含滚动）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GroupLayout {
    /// 组内首行的全局行号。
    pub first_row: usize,
    /// 组内行数。
    pub rows: usize,
    /// 组内容顶部相对内容区顶部的偏移（已含前面的分隔线）。
    pub top: f32,
}

/// 模式几何参数（不含锚点偏移，偏移由请求单独给出）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MenuGeometryParams {
    /// 单行高度。
    pub row_h: f32,
    /// 行间间距（文字行式为 0 跳行连续；图标列式为 4 留缝）。
    pub gap: f32,
    /// 组间分隔线占位（1px 线 + 上下留白）。
    pub separator_h: f32,
    /// 面板内边距（四边相同）。
    pub pad: f32,
}

impl MenuGeometryParams {
    /// 文字行式（钢琴卷帘同款数值）。
    pub const TEXT: Self = Self {
        row_h: ROW_H,
        gap: 0.0,
        separator_h: SEPARATOR_H,
        pad: PADDING,
    };
    /// 图标列式（40px 钮 + 4px 间距；保留模式，当前菜单均已切换文字行式）。
    pub const ICON_COLUMN: Self = Self {
        row_h: 40.0,
        gap: 4.0,
        separator_h: SEPARATOR_H,
        pad: PADDING,
    };

    /// 行距（行高 + 行距）：相邻行顶部之差。
    pub(crate) fn stride(self) -> f32 {
        self.row_h + self.gap
    }

    /// 一组的行区高度（`rows` 行 + 行内间距；空组为 0）。
    pub(crate) fn group_height(self, rows: usize) -> f32 {
        if rows == 0 {
            0.0
        } else {
            rows as f32 * self.row_h + (rows - 1) as f32 * self.gap
        }
    }
}

/// 本帧菜单几何（窗口坐标）。
#[derive(Debug, Clone, PartialEq)]
pub struct MenuLayout {
    /// 面板矩形（高度已钳到可用区）。
    pub panel: Rect,
    /// 内容视口（面板内边距之内）。
    pub content: Rect,
    /// 单列行宽。
    pub width: f32,
    /// 内容总高（含组间分隔线，不含内边距）。
    pub content_height: f32,
    /// 当前滚动偏移。
    pub scroll: f32,
    /// 分组（单列内自上而下）。
    pub groups: Vec<GroupLayout>,
    /// 模式参数（行矩形 / 焦点可见性计算用）。
    pub(crate) params: MenuGeometryParams,
}

impl MenuLayout {
    /// 最大滚动偏移（内容不超出视口时为 0）。
    pub fn max_scroll(&self) -> f32 {
        (self.content_height - self.content.height()).max(0.0)
    }

    /// 当前滚动偏移。
    pub fn scroll(&self) -> f32 {
        self.scroll
    }

    /// 单列总行数。
    pub fn row_count(&self) -> usize {
        self.groups
            .last()
            .map_or(0, |group| group.first_row + group.rows)
    }

    pub(crate) fn set_scroll(&mut self, scroll: f32) {
        self.scroll = scroll.clamp(0.0, self.max_scroll());
    }

    /// 某行顶部相对内容区顶部的偏移（不含滚动）。
    pub(crate) fn row_top(&self, row: usize) -> Option<f32> {
        let group = self
            .groups
            .iter()
            .find(|group| row >= group.first_row && row < group.first_row + group.rows)?;
        Some(group.top + (row - group.first_row) as f32 * self.params.stride())
    }

    /// 滚动到 `offset` 时视口顶端所在的行（滚轮滚动后据此续接键盘焦点）。
    pub(crate) fn row_at(&self, offset: f32) -> usize {
        let stride = self.params.stride();
        let mut row = 0;
        for group in &self.groups {
            if group.top > offset {
                break;
            }
            let within = if stride > 0.0 {
                ((offset - group.top) / stride).floor().max(0.0) as usize
            } else {
                0
            };
            row = group.first_row + within.min(group.rows.saturating_sub(1));
        }
        row.min(self.row_count().saturating_sub(1))
    }
}

/// 按行宽与分组行数放置面板（纯几何）。
///
/// `position` 为锚点（光标 / 期望角点对应的点），面板左上角落在
/// `position + (offset, offset)`；下方放不下时翻到锚点上方；全程钳入
/// `available`。`group_rows` 应已过滤空组。
pub fn place(
    position: Pos2,
    available: Rect,
    width: f32,
    group_rows: &[usize],
    params: MenuGeometryParams,
    offset: f32,
    scroll: f32,
) -> MenuLayout {
    let content_height: f32 = group_rows
        .iter()
        .map(|&rows| params.group_height(rows))
        .sum::<f32>()
        + group_rows.len().saturating_sub(1) as f32 * params.separator_h;
    let panel_w = width + params.pad * 2.0;
    let panel_h = (content_height + params.pad * 2.0)
        .min(available.height())
        .max(0.0);

    let x = (position.x + offset).clamp(
        available.left(),
        (available.right() - panel_w - offset).max(available.left()),
    );
    let below = position.y + offset;
    let y = if below + panel_h > available.bottom() {
        (position.y - panel_h - offset).max(available.top())
    } else {
        below
    };
    let y = y.min((available.bottom() - panel_h).max(available.top()));
    let panel = Rect::from_min_size(Pos2::new(x, y), Vec2::new(panel_w, panel_h));
    build_layout(panel, width, content_height, group_rows, params, scroll)
}

/// 子菜单面板放置（纯几何）：紧贴主面板右侧、顶部对齐父行；
/// 右侧放不下时翻到主面板左侧；底部放不下时上移钳入可用区。
/// 无行间隙的紧贴保证指针斜移时不穿出「父行 ∪ 子面板」区域。
pub fn submenu_place(
    parent_panel: Rect,
    parent_row: Rect,
    available: Rect,
    width: f32,
    rows: usize,
    params: MenuGeometryParams,
) -> MenuLayout {
    let panel_w = width + params.pad * 2.0;
    let panel_h = (params.group_height(rows) + params.pad * 2.0)
        .min(available.height())
        .max(0.0);
    // 两侧避让：右侧够放贴右、左侧够放贴左；都放不下时选空间大的一侧
    // 钳入可用区（必然与主面板重叠，取重叠较小侧；后续绘制在主面板之上）。
    let space_right = available.right() - parent_panel.right();
    let space_left = parent_panel.left() - available.left();
    let max_x = (available.right() - panel_w).max(available.left());
    let x = if panel_w <= space_right {
        parent_panel.right()
    } else if panel_w <= space_left {
        parent_panel.left() - panel_w
    } else if space_right >= space_left {
        max_x
    } else {
        available.left()
    };
    let y = parent_row.top().clamp(
        available.top(),
        (available.bottom() - panel_h).max(available.top()),
    );
    let panel = Rect::from_min_size(Pos2::new(x, y), Vec2::new(panel_w, panel_h));
    build_layout(
        panel,
        width,
        params.group_height(rows),
        &[rows],
        params,
        0.0,
    )
}

/// 由面板矩形组装布局（`place` 与 `submenu_place` 共用尾段）。
fn build_layout(
    panel: Rect,
    width: f32,
    content_height: f32,
    group_rows: &[usize],
    params: MenuGeometryParams,
    scroll: f32,
) -> MenuLayout {
    let panel_h = panel.height();
    let viewport_h = (panel_h - params.pad * 2.0).max(0.0);
    let content = Rect::from_min_size(
        Pos2::new(panel.left() + params.pad, panel.top() + params.pad),
        Vec2::new(width, viewport_h),
    );
    let max_scroll = (content_height - viewport_h).max(0.0);

    let mut groups = Vec::with_capacity(group_rows.len());
    let mut first_row = 0;
    let mut top = 0.0;
    for (index, &count) in group_rows.iter().enumerate() {
        if index > 0 {
            top += params.separator_h;
        }
        groups.push(GroupLayout {
            first_row,
            rows: count,
            top,
        });
        first_row += count;
        top += params.group_height(count);
    }

    MenuLayout {
        panel,
        content,
        width,
        content_height,
        scroll: scroll.clamp(0.0, max_scroll),
        groups,
        params,
    }
}

/// 第 `row` 行的矩形（窗口坐标，未裁剪到视口）；越界返回 [`Rect::NOTHING`]。
pub fn item_rect(layout: &MenuLayout, row: usize) -> Rect {
    let Some(top) = layout.row_top(row) else {
        return Rect::NOTHING;
    };
    Rect::from_min_size(
        Pos2::new(
            layout.content.left(),
            layout.content.top() + top - layout.scroll,
        ),
        Vec2::new(layout.width, layout.params.row_h),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn available() -> Rect {
        Rect::from_min_size(Pos2::new(0.0, 0.0), Vec2::new(800.0, 600.0))
    }

    /// 图标列几何：3 项面板高 = 内边距×2 + 3×40 + 2×4 间距；行间留缝。
    #[test]
    fn icon_column_geometry_includes_gaps() {
        let layout = place(
            Pos2::new(100.0, 100.0),
            available(),
            40.0,
            &[3],
            MenuGeometryParams::ICON_COLUMN,
            4.0,
            0.0,
        );
        assert_eq!(layout.panel.width(), 56.0, "40 钮宽 + 两侧 8 内边距");
        assert_eq!(layout.panel.height(), 16.0 + 3.0 * 40.0 + 2.0 * 4.0);
        let first = item_rect(&layout, 0);
        let second = item_rect(&layout, 1);
        assert_eq!(second.top() - first.bottom(), 4.0, "图标钮之间留 4px 缝");
    }

    /// 贴边翻转双模式一致：右下角锚点时面板整体钳入可用区。
    #[test]
    fn icon_column_flips_inside_available() {
        let layout = place(
            Pos2::new(790.0, 590.0),
            available(),
            40.0,
            &[3],
            MenuGeometryParams::ICON_COLUMN,
            4.0,
            0.0,
        );
        assert!(
            available().contains_rect(layout.panel),
            "翻转后不得越界: {:?}",
            layout.panel
        );
        assert!(layout.panel.bottom() <= 590.0, "应翻到锚点上方");
    }

    /// 文字行模式与钢琴卷帘原几何一致：行间零缝、分隔线占位 9。
    #[test]
    fn text_rows_are_contiguous_with_separator() {
        let layout = place(
            Pos2::new(100.0, 100.0),
            available(),
            160.0,
            &[2, 1],
            MenuGeometryParams::TEXT,
            16.0,
            0.0,
        );
        assert_eq!(layout.content_height, 3.0 * 24.0 + 9.0);
        let last_regular = item_rect(&layout, 1);
        let first_special = item_rect(&layout, 2);
        assert_eq!(first_special.top() - last_regular.bottom(), 9.0);
    }

    /// 子菜单默认右侧紧贴：左缘 = 主面板右缘、顶部对齐父行、高度 = 两行 + 内边距。
    #[test]
    fn submenu_place_docks_right_of_parent_aligned_with_row() {
        let main = Rect::from_min_size(Pos2::new(100.0, 100.0), Vec2::new(160.0, 200.0));
        let row = Rect::from_min_size(Pos2::new(108.0, 148.0), Vec2::new(144.0, 24.0));
        let layout = submenu_place(main, row, available(), 120.0, 2, MenuGeometryParams::TEXT);
        assert_eq!(
            layout.panel.left(),
            main.right(),
            "子面板必须紧贴主面板右缘"
        );
        assert_eq!(layout.panel.top(), row.top(), "子面板顶部必须对齐父行");
        assert_eq!(layout.panel.height(), 16.0 + 2.0 * 24.0);
        assert_eq!(layout.content_height, 2.0 * 24.0);
    }

    /// 右侧放不下时翻到主面板左侧紧贴；贴底时上移钳入可用区、不得越界。
    #[test]
    fn submenu_place_flips_left_and_clamps_bottom() {
        let main = Rect::from_min_size(Pos2::new(600.0, 500.0), Vec2::new(160.0, 90.0));
        let row = Rect::from_min_size(Pos2::new(608.0, 560.0), Vec2::new(144.0, 24.0));
        let layout = submenu_place(main, row, available(), 120.0, 2, MenuGeometryParams::TEXT);
        assert_eq!(
            layout.panel.right(),
            main.left(),
            "右侧无空间必须翻到主面板左侧紧贴"
        );
        assert!(
            available().contains_rect(layout.panel),
            "子面板不得越出可用区: {:?}",
            layout.panel
        );
        assert_eq!(
            layout.panel.bottom(),
            available().bottom(),
            "贴底父行应把子面板上移钳到可用区底缘"
        );
    }

    /// 两侧都放不下时：选空间大的一侧钳入可用区（面板必在可用区内，
    /// 重叠取较小侧）。事件列表窄面板（可用区 ≈ 主面板宽两倍）即此态。
    #[test]
    fn submenu_place_clamps_to_roomier_side_when_cramped() {
        // 窄可用区（500 宽）两侧都放不下 416 宽的子面板：右侧空间 200 > 左侧
        // 100 → 贴可用区右缘钳入；镜像主面板位置则贴左缘（取重叠较小侧）。
        let narrow = Rect::from_min_size(Pos2::new(0.0, 0.0), Vec2::new(500.0, 600.0));
        let row = Rect::from_min_size(Pos2::new(108.0, 148.0), Vec2::new(184.0, 24.0));
        let main = Rect::from_min_size(Pos2::new(100.0, 100.0), Vec2::new(200.0, 120.0));
        let layout = submenu_place(main, row, narrow, 400.0, 2, MenuGeometryParams::TEXT);
        assert_eq!(layout.panel.right(), narrow.right(), "应贴可用区右缘");
        assert!(
            narrow.contains_rect(layout.panel),
            "钳入后不得越出可用区: {:?}",
            layout.panel
        );
        let main = Rect::from_min_size(Pos2::new(200.0, 100.0), Vec2::new(200.0, 120.0));
        let layout = submenu_place(main, row, narrow, 400.0, 2, MenuGeometryParams::TEXT);
        assert_eq!(layout.panel.left(), narrow.left(), "应贴可用区左缘");
    }
}
