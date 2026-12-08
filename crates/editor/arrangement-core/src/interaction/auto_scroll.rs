//! 拖拽时自动滚动视口
//!
//! 移植自 yinhe `selection/drag.rs` 的 `auto_scroll_on_drag`。

use lumino_message::arrangement_action::ArrangementAction;
use std::time::Instant;

use lumino_message::types::geometry::{Point2, Rect2};

use crate::viewport::ArrangementViewport;

/// 边缘触发距离（像素）。
const MARGIN: f32 = 20.0;
/// 基础滚动速度（像素/秒）。
const BASE_SPEED: f32 = 300.0;
/// 最大单帧时间步长，避免首次事件 dt 过大导致跳跃。
const MAX_DT: f32 = 0.05;

/// 当指针靠近 Canvas 边缘时自动滚动视口。
///
/// 返回实际应用的滚动偏移 `(dx, dy)`，供调用者补偿拖拽锚点（若需要）。
/// 通过 `output` 发布 `ArrangementScrollX` / `ArrangementScrollY` 消息，
/// 由 `Root` 应用到真实视口。
pub fn auto_scroll_on_drag(
    pos: Point2,
    bounds: Rect2,
    viewport: &mut ArrangementViewport,
    track_count: usize,
    last_time: &mut Option<Instant>,
    output: &mut Vec<ArrangementAction>,
) -> (f32, f32) {
    let now = Instant::now();
    let dt = last_time
        .map(|t| (now.duration_since(t).as_secs_f32()).min(MAX_DT))
        .unwrap_or(0.0);
    *last_time = Some(now);

    let mut dx = 0.0f32;
    let mut dy = 0.0f32;

    if pos.x < bounds.x + MARGIN {
        dx = -(bounds.x + MARGIN - pos.x) * BASE_SPEED * dt;
    } else if pos.x > bounds.x + bounds.width - MARGIN {
        dx = (pos.x - (bounds.x + bounds.width - MARGIN)) * BASE_SPEED * dt;
    }

    if pos.y < bounds.y + MARGIN {
        dy = -(bounds.y + MARGIN - pos.y) * BASE_SPEED * dt;
    } else if pos.y > bounds.y + bounds.height - MARGIN {
        dy = (pos.y - (bounds.y + bounds.height - MARGIN)) * BASE_SPEED * dt;
    }

    if dx == 0.0 && dy == 0.0 {
        return (0.0, 0.0);
    }

    let old_x = viewport.scroll_x;
    let old_y = viewport.scroll_y;
    viewport.scroll_x += dx;
    viewport.scroll_y += dy;
    viewport.clamp_scroll(track_count);

    let actual_dx = viewport.scroll_x - old_x;
    let actual_dy = viewport.scroll_y - old_y;

    if actual_dx != 0.0 {
        output.push(ArrangementAction::ScrollX(viewport.scroll_x));
    }
    if actual_dy != 0.0 {
        output.push(ArrangementAction::ScrollY(viewport.scroll_y));
    }

    (actual_dx, actual_dy)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    /// 指针在中心时不触发任何滚动与动作。
    #[test]
    fn center_returns_zero() {
        let bounds = Rect2::new(0.0, 0.0, 800.0, 600.0);
        let mut viewport = ArrangementViewport::default();
        let mut last_time = Some(Instant::now());
        let mut output = Vec::new();

        let delta = auto_scroll_on_drag(
            Point2::new(400.0, 300.0),
            bounds,
            &mut viewport,
            4,
            &mut last_time,
            &mut output,
        );

        assert_eq!(delta, (0.0, 0.0));
        assert!(output.is_empty(), "中心位置不应发布滚动动作");
    }

    /// 右边缘外触发向右滚动，并发布 ScrollX。
    #[test]
    fn right_edge_scrolls_right() {
        let bounds = Rect2::new(0.0, 0.0, 800.0, 600.0);
        let mut viewport = ArrangementViewport::default();
        // 用过去时刻构造 dt，避免依赖 thread::sleep
        let mut last_time = Some(Instant::now() - Duration::from_millis(50));
        let mut output = Vec::new();

        // 右边缘触发线 = 800 - 20 = 780，再往外 10px
        let (dx, _dy) = auto_scroll_on_drag(
            Point2::new(790.0, 300.0),
            bounds,
            &mut viewport,
            4,
            &mut last_time,
            &mut output,
        );

        assert!(dx > 0.0, "右边缘应向正方向滚动，实际 {dx}");
        assert!(
            output
                .iter()
                .any(|action| matches!(action, ArrangementAction::ScrollX(_))),
            "应发布 ScrollX 动作"
        );
    }

    /// scroll_x 已在 0 时，负向边缘滚动被钳掉。
    #[test]
    fn left_edge_at_zero_clamps() {
        let bounds = Rect2::new(0.0, 0.0, 800.0, 600.0);
        let mut viewport = ArrangementViewport::default();
        let mut last_time = Some(Instant::now() - Duration::from_millis(50));
        let mut output = Vec::new();

        let (dx, _dy) = auto_scroll_on_drag(
            Point2::new(-5.0, 300.0),
            bounds,
            &mut viewport,
            4,
            &mut last_time,
            &mut output,
        );

        assert_eq!(dx, 0.0, "scroll_x 已在 0，负向滚动应被钳掉");
        assert!(output.is_empty());
    }

    /// 底边外触发向下滚动；零轨道时纵向上限为 0，不应 panic。
    #[test]
    fn vertical_edge_scrolls_y() {
        let bounds = Rect2::new(0.0, 0.0, 800.0, 600.0);
        let mut viewport = ArrangementViewport::default();

        let mut last_time = Some(Instant::now() - Duration::from_millis(50));
        let mut output = Vec::new();
        let (_dx, dy) = auto_scroll_on_drag(
            Point2::new(400.0, 590.0),
            bounds,
            &mut viewport,
            0,
            &mut last_time,
            &mut output,
        );
        assert_eq!(dy, 0.0, "track_count=0 时纵向上限为 0");
        assert!(output.is_empty());

        let mut last_time = Some(Instant::now() - Duration::from_millis(50));
        let mut output = Vec::new();
        let (_dx, dy) = auto_scroll_on_drag(
            Point2::new(400.0, 590.0),
            bounds,
            &mut viewport,
            40,
            &mut last_time,
            &mut output,
        );
        assert!(dy > 0.0, "底边外应向下滚动，实际 {dy}");
        assert!(
            output
                .iter()
                .any(|action| matches!(action, ArrangementAction::ScrollY(_))),
            "应发布 ScrollY 动作"
        );
    }
}
