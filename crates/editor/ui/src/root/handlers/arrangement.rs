//! 工程走带视图交互处理器
//!
//! 负责工程走带视图的滚动、缩放以及相关的走带编辑消息。

use crate::constants::editor;
use crate::editor::arrangement::ArrangementViewport;
use crate::root::Root;

impl Root {
    /// 处理走带视图水平滚动
    pub(crate) fn handle_arrangement_scroll_x(&mut self, x: f32) -> bool {
        // 先计算缓存的最大 tick（可能扫描 track_notes），再借用 viewport
        let max_tick = self.arrangement_max_tick_end();
        let vp = &mut self.arrangement_view.viewport;
        let canvas_w = vp.canvas_size.x.max(1.0);
        let max_scroll = max_scroll_x(vp, max_tick, canvas_w);
        vp.scroll_x = x.max(0.0).min(max_scroll);
        true
    }

    /// 处理走带视图垂直滚动
    pub(crate) fn handle_arrangement_scroll_y(&mut self, y: f32) -> bool {
        let vp = &mut self.arrangement_view.viewport;
        let track_count = self.sidebar.tracks.len().max(1) as f32;
        let total_h = track_count * vp.track_height * vp.zoom_y;
        let canvas_h = vp.canvas_size.y.max(1.0);
        let max_scroll = (total_h - canvas_h).max(0.0);
        vp.scroll_y = y.max(0.0).min(max_scroll);
        true
    }

    /// 处理走带视图水平缩放（固定点缩放）
    pub(crate) fn handle_arrangement_zoom_x(&mut self, zoom: f32, fixed_ratio: f32) -> bool {
        // 先刷新最大 tick 缓存，缩放后用它钳制 scroll_x 上限（与滚动处理器同口径）。
        let max_tick = self.arrangement_max_tick_end();
        let vp = &mut self.arrangement_view.viewport;
        let old_zoom = vp.zoom_x;
        let canvas_w = vp.canvas_size.x.max(1.0);
        let max_zoom = editor::zoom::MAX_ARRANGEMENT_ZOOM_X;
        // 只钳最大缩放；非法值保持旧值，不设最小缩放。
        let new_zoom = if zoom.is_finite() && zoom > 0.0 {
            zoom.min(max_zoom)
        } else {
            old_zoom
        };
        let focus_px = vp.scroll_x + canvas_w * fixed_ratio;
        let focus_tick = focus_px / old_zoom;
        vp.zoom_x = new_zoom;
        let max_scroll = max_scroll_x(vp, max_tick, canvas_w);
        vp.scroll_x = (focus_tick * new_zoom - canvas_w * fixed_ratio)
            .max(0.0)
            .min(max_scroll);
        true
    }

    /// 处理走带视图垂直缩放（固定点缩放）
    pub(crate) fn handle_arrangement_zoom_y(&mut self, zoom: f32, fixed_ratio: f32) -> bool {
        let vp = &mut self.arrangement_view.viewport;
        let old_zoom = vp.zoom_y;
        let canvas_h = vp.canvas_size.y.max(1.0);
        let track_count = self.sidebar.tracks.len().max(1);
        let max_zoom = editor::zoom::MAX_ARRANGEMENT_ZOOM_Y;
        // 只钳最大缩放；缩小方向按“显示范围不超轨道数量”钳正（全部轨道刚好铺满），
        // 非法值保持旧值，不设固定最小缩放。
        let requested = if zoom.is_finite() && zoom > 0.0 {
            zoom.min(max_zoom)
        } else {
            old_zoom
        };
        let new_zoom = vp.clamp_shrink_zoom_y(requested, track_count);
        let focus_px = vp.scroll_y + canvas_h * fixed_ratio;
        let focus_ratio = focus_px / (old_zoom * vp.track_height);
        vp.zoom_y = new_zoom;
        let total_h = track_count as f32 * vp.track_height * new_zoom;
        let max_scroll = (total_h - canvas_h).max(0.0);
        let raw = focus_ratio * new_zoom * vp.track_height - canvas_h * fixed_ratio;
        vp.scroll_y = if raw.is_finite() {
            raw.clamp(0.0, max_scroll)
        } else {
            0.0
        };
        vp.clamp_scroll_y(track_count);
        true
    }
}

/// 走带滚动范围的有效最大 tick（与 `handle_arrangement_scroll_x` / 标尺同口径）。
fn effective_max_tick(vp: &ArrangementViewport, max_tick: f32) -> f32 {
    max_tick
        .max(vp.total_ticks as f32)
        .max(editor::DEFAULT_MIN_TICKS)
}

/// 水平可滚动上限（像素）：内容总宽减视口宽，不小于 0。
fn max_scroll_x(vp: &ArrangementViewport, max_tick: f32, canvas_w: f32) -> f32 {
    (effective_max_tick(vp, max_tick) * vp.zoom_x - canvas_w).max(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::message::Point2;
    use lumino_core::storage::config::UiConfig;

    fn test_root() -> Root {
        let mut root = Root::new(&UiConfig::default());
        let vp = &mut root.arrangement_view.viewport;
        vp.canvas_size = Point2::new(800.0, 600.0);
        vp.total_ticks = 10_000;
        vp.cached_max_tick_end = 0.0;
        root
    }

    /// 把侧栏扩到 `count` 条轨道（测试用，保持 ID 唯一）。
    fn set_track_count(root: &mut Root, count: usize) {
        while root.sidebar.tracks.len() > count {
            root.sidebar.tracks.pop();
        }
        while root.sidebar.tracks.len() < count {
            let mut track = root
                .sidebar
                .tracks
                .last()
                .cloned()
                .expect("默认侧栏至少有一条音轨");
            track.id = root.sidebar.tracks.len();
            track.name = format!("Track {}", track.id);
            track.channel = (track.id % 16) as u8;
            root.sidebar.tracks.push(track);
        }
    }

    /// 横向缩放恢复声明上限；非法值保持旧值，不设最小缩放。
    #[test]
    fn zoom_x_caps_to_declared_max() {
        let mut root = test_root();
        root.handle_arrangement_zoom_x(1000.0, 0.5);
        let zoom = root.arrangement_view.viewport.zoom_x;
        assert!(
            (zoom - editor::zoom::MAX_ARRANGEMENT_ZOOM_X).abs() < 1e-3,
            "横向缩放应钳到 {}，实际 {zoom}",
            editor::zoom::MAX_ARRANGEMENT_ZOOM_X
        );
    }

    /// 横向缩小不设下限：低于旧最小缩放 0.01 的目标值必须原样保留。
    #[test]
    fn zoom_x_has_no_declared_min() {
        let mut root = test_root();
        root.handle_arrangement_zoom_x(0.0001, 0.5);
        let zoom = root.arrangement_view.viewport.zoom_x;
        assert!(
            (zoom - 0.0001).abs() < 1e-6,
            "横向不应再有最小缩放，实际 {zoom}"
        );

        root.handle_arrangement_zoom_x(0.0, 0.5);
        root.handle_arrangement_zoom_x(f32::NAN, 0.5);
        root.handle_arrangement_zoom_x(-1.0, 0.5);
        let kept = root.arrangement_view.viewport.zoom_x;
        assert!(
            (kept - 0.0001).abs() < 1e-6,
            "非法横向缩放应保持旧值，实际 {kept}"
        );
    }

    /// 横向缩小后 scroll_x 必须立即钳到新的可滚动上限，否则滚动条滑块与画面失配。
    #[test]
    fn zoom_x_clamps_scroll_to_new_max() {
        let mut root = test_root();
        let old_zoom = 10.0_f32;
        root.arrangement_view.viewport.zoom_x = old_zoom;
        root.arrangement_view.viewport.scroll_x = 99_200.0;

        // 在画布最左缘锚点缩小：缩放后原 scroll 会超过新上限，必须钳到上限。
        root.handle_arrangement_zoom_x(0.5, 0.0);

        let vp = &root.arrangement_view.viewport;
        let expected_max = vp.total_ticks as f32 * vp.zoom_x - vp.canvas_size.x;
        assert!(
            (vp.scroll_x - expected_max).abs() < 0.01,
            "scroll_x 应钳到新上限 {expected_max}，实际 {}",
            vp.scroll_x
        );
    }

    /// 竖向缩放恢复声明上限；非法值保持旧值，不设最小缩放。
    #[test]
    fn zoom_y_caps_to_declared_max() {
        let mut root = test_root();
        root.handle_arrangement_zoom_y(250.0, 0.5);
        let zoom = root.arrangement_view.viewport.zoom_y;
        assert!(
            (zoom - editor::zoom::MAX_ARRANGEMENT_ZOOM_Y).abs() < 1e-3,
            "竖向缩放应钳到 {}，实际 {zoom}",
            editor::zoom::MAX_ARRANGEMENT_ZOOM_Y
        );
    }

    /// 纵向缩小：取消固定最小缩放，但不能缩到显示范围超轨道数量（下方留白）。
    #[test]
    fn zoom_y_shrink_stops_at_track_fit_without_blank() {
        let mut root = test_root();
        // 200 轨铺满缩放 = 600 / (200 * 48) = 0.0625，低于旧最小缩放 0.2。
        set_track_count(&mut root, 200);
        root.arrangement_view.viewport.scroll_y = 500.0;

        root.handle_arrangement_zoom_y(0.1, 0.5);
        let vp = &root.arrangement_view.viewport;
        assert!(
            (vp.zoom_y - 0.1).abs() < 1e-6,
            "轨道未铺满前应允许缩到旧最小缩放 0.2 以下，实际 {}",
            vp.zoom_y
        );
        assert!(vp.scroll_y.is_finite(), "缩放后滚动必须是有限值");

        root.handle_arrangement_zoom_y(0.0001, 0.5);
        let vp = &root.arrangement_view.viewport;
        let fit = vp.canvas_size.y / (200.0 * vp.track_height);
        assert!(
            (vp.zoom_y - fit).abs() < 1e-6,
            "继续缩小必须钳在全部轨道铺满缩放 {fit}，实际 {}",
            vp.zoom_y
        );
        let total_h = 200.0 * vp.track_height * vp.zoom_y;
        assert!(
            total_h + 1e-3 >= vp.canvas_size.y,
            "钳正后不得露出轨道下方空白：总高 {total_h} / 视口 {}",
            vp.canvas_size.y
        );
        assert_eq!(vp.scroll_y, 0.0, "铺满后纵向滚动必须归零");
        let (first, last) = vp.visible_track_range(200);
        assert!(
            first < last && last <= 200,
            "可见范围不得超轨道数量：{first}..{last}"
        );

        // 非法目标值保持旧值。
        root.handle_arrangement_zoom_y(0.0, 0.5);
        root.handle_arrangement_zoom_y(f32::INFINITY, 0.5);
        let kept = root.arrangement_view.viewport.zoom_y;
        assert!(
            (kept - fit).abs() < 1e-6,
            "非法竖向缩放应保持旧值，实际 {kept}"
        );

        // 放大后再缩回应能回到铺满缩放，不得卡在放大值或继续缩到空白。
        root.handle_arrangement_zoom_y(5.0, 0.5);
        assert!(
            (root.arrangement_view.viewport.zoom_y - 5.0).abs() < 1e-6,
            "放大应能到上限内目标值"
        );
        root.handle_arrangement_zoom_y(0.0001, 0.5);
        let vp = &root.arrangement_view.viewport;
        assert!(
            (vp.zoom_y - fit).abs() < 1e-6,
            "再次缩小应回到铺满缩放 {fit}，实际 {}",
            vp.zoom_y
        );
        assert_eq!(vp.scroll_y, 0.0, "缩回铺满后滚动必须归零");
    }

    /// 少量轨道默认缩放下已有留白：缩小方向不得继续压低，也不得向上跳变。
    #[test]
    fn zoom_y_shrink_blocked_when_tracks_already_short() {
        let mut root = test_root();
        let before = root.arrangement_view.viewport.zoom_y;
        root.handle_arrangement_zoom_y(0.5, 0.5);
        let after = root.arrangement_view.viewport.zoom_y;
        assert!(
            (after - before).abs() < f32::EPSILON,
            "已小于铺满缩放时缩小应保持原值，不得继续缩小或向上跳变：before={before}, after={after}"
        );
    }
}
