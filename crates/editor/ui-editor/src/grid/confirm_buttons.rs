//! 悬浮 √× 确认/取消按钮的共享几何。
//!
//! 视觉与点击由 egui 覆盖层绘制（`ui-egui::editor_action_buttons` 等）；
//! 本模块只保留生产侧与 egui 模型共用的尺寸常量与矩形换算。

use crate::Editor;
use crate::grid::utils::content_bounds;
use lumino_ui_core::geom::{Point, Rectangle, Size};

/// 悬浮按钮边长（用户要求 30-40 像素，取 36）。
pub const BUTTON_SIZE: f32 = 36.0;

/// 按钮圆角半径。
pub const BUTTON_RADIUS: f32 = 8.0;

/// 按钮组与包围盒的间距（画刷 / 曲线 / 形状三个 tool box 共用）。
pub const BUTTON_SPACING: f32 = 8.0;

/// `lumino_ui_core::geom::Rectangle` → `(x, y, width, height)`。
///
/// 供不依赖 上一代 的 UI 层（egui 悬浮按钮）复用同一份几何。
pub fn rect_tuple(rect: Rectangle) -> (f32, f32, f32, f32) {
    (rect.x, rect.y, rect.width, rect.height)
}

/// 三个 tool box（画刷 / 曲线 / 形状）共用的确认/取消按钮定位算法。
///
/// 由各工具自行算出的包围盒 `(min_x, max_x, min_y, max_y)` 出发，把 √ 与 × 两个按钮
/// 放到包围盒右侧并钳制在卷帘内容区内，消除三份逐行相同的定位逻辑。
///
/// # 参数
/// * `editor` — 编辑器状态，用于取卷帘内容区 [`content_bounds`]
/// * `min_x` — 包围盒左边界（屏幕坐标）
/// * `max_x` — 包围盒右边界（屏幕坐标）
/// * `min_y` — 包围盒上边界（屏幕坐标）
/// * `max_y` — 包围盒下边界（屏幕坐标）
///
/// # 返回值
/// * `Some((confirm, cancel))` — √ 确认与 × 取消两个按钮的屏幕矩形
/// * `None` — 内容区高度不足，或水平空间不足以容纳按钮组
pub(crate) fn confirm_cancel_buttons(
    editor: &Editor,
    min_x: f32,
    max_x: f32,
    min_y: f32,
    max_y: f32,
) -> Option<(Rectangle, Rectangle)> {
    let content = content_bounds(editor);
    if content.height < BUTTON_SIZE {
        return None;
    }
    let mid_x = (min_x + max_x) * 0.5;
    let mid_y = (min_y + max_y) * 0.5;

    let group_w = BUTTON_SIZE * 2.0 + BUTTON_SPACING;
    // 垂直中心钳制到内容区内，避免包围盒 Y 向越界时按钮悬浮到键盘/标尺上方
    let center_y = mid_y.clamp(
        content.y + BUTTON_SIZE * 0.5,
        content.y + content.height - BUTTON_SIZE * 0.5,
    );
    // 水平位置：优先包围盒右侧，超出内容区右边缘时钳制到右边缘
    let x0 = (mid_x + BUTTON_SPACING).min(content.x + content.width - group_w - BUTTON_SPACING);
    if x0 < content.x + BUTTON_SPACING {
        return None;
    }
    let y0 = center_y - BUTTON_SIZE * 0.5;
    let confirm = Rectangle::new(Point::new(x0, y0), Size::new(BUTTON_SIZE, BUTTON_SIZE));
    let cancel = Rectangle::new(
        Point::new(x0 + BUTTON_SIZE + BUTTON_SPACING, y0),
        Size::new(BUTTON_SIZE, BUTTON_SIZE),
    );
    Some((confirm, cancel))
}
