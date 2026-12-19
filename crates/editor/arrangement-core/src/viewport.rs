//! 工程走带视口（框架无关）。
//!
//! 从 `lumino-ui-editor/src/arrangement.rs` 抽出：原实现用 `Point` 表示
//! canvas 偏移/尺寸，替换成中立的 `Point2` 后由编辑内核与 egui 共用。

use lumino_message::types::geometry::Point2;

/// 走带视图 X 轴最大缩放。
pub const MAX_ARRANGEMENT_ZOOM_X: f32 = 10.0;
/// 走带视图 Y 轴最大缩放。
pub const MAX_ARRANGEMENT_ZOOM_Y: f32 = 5.0;
/// 默认最小 tick 值（用于画布宽度下限）。
pub const DEFAULT_MIN_TICKS: f32 = 960.0 * 4.0;

/// 工程走带视口状态
#[derive(Debug, Clone)]
pub struct ArrangementViewport {
    /// 水平滚动（像素）
    pub scroll_x: f32,
    /// 垂直滚动（像素）
    pub scroll_y: f32,
    /// 水平缩放（像素/tick）
    pub zoom_x: f32,
    /// 垂直缩放（倍率，1.0 = 默认高度）
    pub zoom_y: f32,
    /// 每轨高度（像素）
    pub track_height: f32,
    /// Canvas 偏移（屏幕坐标，GPU 实例使用，每帧从 viewport_info 刷新）
    pub canvas_offset: Point2,
    /// Canvas 尺寸（用于滚动条范围计算 + GPU 实例构建）
    pub canvas_size: Point2,
    /// 总 tick 数
    pub total_ticks: u32,
    /// 分辨率 (Pulses Per Quarter note)
    pub ppq: u16,
    /// 缓存的音符最大 tick 终点，避免每帧全量扫描 track_notes
    pub cached_max_tick_end: f32,
    /// 缓存失效版本号，对应 EditorData::track_notes_gen
    pub cached_track_notes_gen: u64,
}

impl Default for ArrangementViewport {
    fn default() -> Self {
        Self {
            scroll_x: 0.0,
            scroll_y: 0.0,
            // 200px 一个小节：tpb = DEFAULT_PPQ * 4 = 7680 ticks/bar, 7680 * zoom_x = 200
            zoom_x: 200.0 / (lumino_core::view_state::DEFAULT_PPQ as f32 * 4.0),
            zoom_y: 1.0,
            track_height: 48.0,
            canvas_offset: Point2::new(0.0, 0.0),
            canvas_size: Point2::new(800.0, 600.0),
            total_ticks: lumino_core::view_state::DEFAULT_TOTAL_TICKS,
            ppq: lumino_core::view_state::DEFAULT_PPQ,
            cached_max_tick_end: 0.0,
            cached_track_notes_gen: 0,
        }
    }
}

impl ArrangementViewport {
    /// 当前每轨显示高度（像素）
    #[inline]
    pub fn lane_height(&self) -> f32 {
        self.track_height * self.zoom_y
    }

    /// tick 转换为视图局部 x 坐标（不含滚动偏移）
    #[inline]
    pub fn tick_to_x(&self, tick: f64) -> f32 {
        tick as f32 * self.zoom_x
    }

    /// 视图局部 x 坐标转换为 tick
    #[inline]
    pub fn x_to_tick(&self, x: f32) -> f64 {
        x as f64 / self.zoom_x as f64
    }

    /// 指定音轨的视图局部 y 坐标（不含滚动偏移）
    #[inline]
    pub fn lane_y(&self, track_idx: usize) -> f32 {
        track_idx as f32 * self.lane_height()
    }

    /// 当前可见的音轨范围
    pub fn visible_track_range(&self, num_tracks: usize) -> (usize, usize) {
        if num_tracks == 0 {
            return (0, 0);
        }
        let lane_height = self.lane_height();
        // 取消最小缩放后 zoom_y 可以极小，极小泳道高会让除法溢出；
        // 用饱和加法保证范围仍然收敛在 [0, num_tracks]。
        if !lane_height.is_finite() || lane_height <= 0.0 {
            return (0, 0);
        }
        let first =
            ((self.scroll_y / lane_height).floor() as usize).min(num_tracks.saturating_sub(1));
        let visible_count = ((self.canvas_size.y / lane_height).ceil() as usize).saturating_add(1);
        let last = first.saturating_add(visible_count).min(num_tracks);
        (first, last)
    }

    /// 全部音轨刚好铺满视口所需的纵向缩放（`None` = 轨道数或几何无效）。
    ///
    /// 这不是固定最小缩放：轨道越多该值越小；仅在“缩小会让视口高度超过全部轨道
    /// 总高（下方露出空白）”时作为钳正基准。
    pub fn fit_zoom_y(&self, num_tracks: usize) -> Option<f32> {
        if num_tracks == 0
            || !self.track_height.is_finite()
            || self.track_height <= 0.0
            || !self.canvas_size.y.is_finite()
            || self.canvas_size.y <= 0.0
        {
            return None;
        }
        let fit = self.canvas_size.y / (num_tracks as f32 * self.track_height);
        (fit.is_finite() && fit > 0.0).then_some(fit)
    }

    /// 缩小方向钳正：禁止缩到“显示范围超轨道数量”（视口高超过全部轨道总高）。
    ///
    /// - 放大 / 不变：只受声明上限约束，不在这里改；
    /// - 当前内容已铺满视口（缩小会让下方出现空白）：下限为
    ///   [铺满缩放](Self::fit_zoom_y)，轨道越多允许缩得越小（可低于旧最小 0.2）；
    /// - 当前内容本来就小于视口（少量轨道默认留白）：以默认缩放 `1.0` 与当前
    ///   缩放的较小者为下限，既不继续压低、也不向上跳变；放大后缩回应能回到 `1.0`；
    /// - 非法目标值保持旧值。
    pub fn clamp_shrink_zoom_y(&self, target: f32, num_tracks: usize) -> f32 {
        if !target.is_finite() || target <= 0.0 {
            return self.zoom_y;
        }
        let target = target.min(MAX_ARRANGEMENT_ZOOM_Y);
        if !self.zoom_y.is_finite() || self.zoom_y <= 0.0 {
            return target;
        }
        if target >= self.zoom_y {
            return target;
        }
        let total_h = num_tracks as f32 * self.lane_height();
        let fills_viewport = total_h.is_finite()
            && self.canvas_size.y.is_finite()
            && total_h + 0.5 >= self.canvas_size.y;
        let floor = if fills_viewport {
            self.fit_zoom_y(num_tracks).unwrap_or(target)
        } else {
            1.0_f32.min(self.zoom_y)
        };
        target.max(floor).min(MAX_ARRANGEMENT_ZOOM_Y)
    }

    /// 把纵向滚动钳到当前轨道总高与视口允许的范围内。
    pub fn clamp_scroll_y(&mut self, num_tracks: usize) {
        let total_h = num_tracks as f32 * self.lane_height();
        let max_scroll_y = if total_h.is_finite() && self.canvas_size.y.is_finite() {
            (total_h - self.canvas_size.y).max(0.0)
        } else {
            0.0
        };
        if !self.scroll_y.is_finite() {
            self.scroll_y = 0.0;
            return;
        }
        self.scroll_y = self.scroll_y.clamp(0.0, max_scroll_y);
    }

    /// 限制滚动范围，避免视图超出内容边界
    pub fn clamp_scroll(&mut self, num_tracks: usize) {
        self.clamp_scroll_y(num_tracks);

        let effective_max_tick = self
            .cached_max_tick_end
            .max(self.total_ticks as f32)
            .max(crate::viewport::DEFAULT_MIN_TICKS);
        let max_scroll_x = (effective_max_tick * self.zoom_x - self.canvas_size.x).max(0.0);
        if !self.scroll_x.is_finite() || !max_scroll_x.is_finite() {
            self.scroll_x = 0.0;
            return;
        }
        self.scroll_x = self.scroll_x.clamp(0.0, max_scroll_x);
    }

    /// 以指针位置为中心水平缩放
    ///
    /// 仅钳制最大缩放；不设最小缩放（只拦截非正 / 非有限值）。
    pub fn zoom_around_x(&mut self, pointer_x: f32, factor: f32) {
        let old = self.zoom_x;
        if !old.is_finite() || old <= 0.0 {
            return;
        }
        let next = old * factor;
        if !next.is_finite() || next <= 0.0 {
            return;
        }
        let tick_at_pointer = (self.scroll_x + pointer_x) as f64 / old as f64;
        self.zoom_x = next.min(MAX_ARRANGEMENT_ZOOM_X);
        let raw = (tick_at_pointer * self.zoom_x as f64 - pointer_x as f64) as f32;
        self.scroll_x = if raw.is_finite() { raw.max(0.0) } else { 0.0 };
    }

    /// 以指针位置为中心垂直缩放
    ///
    /// 仅钳制最大缩放，不设最小缩放（只拦截非正 / 非有限值）。
    /// 需要按轨道数量钳正“显示范围超轨道数量”时用
    /// [`Self::zoom_lane_height_for_tracks`]。
    pub fn zoom_lane_height(&mut self, pointer_y: f32, factor: f32) {
        self.zoom_lane_height_impl(pointer_y, factor, None);
    }

    /// 以指针位置为中心垂直缩放，并按轨道数量钳正显示范围
    ///
    /// 仅钳制最大缩放，不设固定最小缩放；但缩小到“显示范围超轨道数量”时
    /// 按 [`Self::clamp_shrink_zoom_y`] 钳正（全部轨道刚好铺满视口），
    /// 缩放后同时钳正纵向滚动。
    pub fn zoom_lane_height_for_tracks(&mut self, pointer_y: f32, factor: f32, num_tracks: usize) {
        self.zoom_lane_height_impl(pointer_y, factor, Some(num_tracks));
    }

    /// 垂直缩放实现：`track_limit = Some(n)` 时启用轨道数量钳正。
    fn zoom_lane_height_impl(&mut self, pointer_y: f32, factor: f32, track_limit: Option<usize>) {
        let old_height = self.lane_height();
        if !old_height.is_finite() || old_height <= 0.0 {
            return;
        }
        let next = self.zoom_y * factor;
        if !next.is_finite() || next <= 0.0 {
            return;
        }
        let track_frac = (self.scroll_y + pointer_y) / old_height;
        let capped = next.min(MAX_ARRANGEMENT_ZOOM_Y);
        self.zoom_y = match track_limit {
            Some(num_tracks) => self.clamp_shrink_zoom_y(capped, num_tracks),
            None => capped,
        };
        let new_height = self.lane_height();
        let raw = track_frac * new_height - pointer_y;
        self.scroll_y = if raw.is_finite() { raw.max(0.0) } else { 0.0 };
        if let Some(num_tracks) = track_limit {
            self.clamp_scroll_y(num_tracks);
        }
    }
}

/// 工程走带视图（纯状态容器）
#[derive(Debug, Clone, Default)]
pub struct ArrangementView {
    /// 视口状态
    pub viewport: ArrangementViewport,
    /// 移动拖拽时 ghost 音符预览 `(tick_start, tick_end, 视觉轨, key)`，由 WGPU 渲染。
    ///
    /// `key` 供覆盖层按真实音符公式定位纵向位置；`视觉轨` 为侧边栏顺序索引
    /// （取色时由覆盖层经 `track_order` 映射回文档轨）。
    pub ghost_notes: Vec<(f64, f64, usize, u8)>,
    /// 拖拽中的框选矩形（tick_start, tick_end, track_lo, track_hi），由 WGPU 渲染。
    /// 覆盖 Pointer 框选、移动拖拽、Eraser 拖拽三种场景。
    pub drag_sel_rect: Option<(f64, f64, usize, usize)>,
}

impl ArrangementView {
    /// 创建默认的工程走带视图。
    ///
    /// # 返回
    /// 返回使用默认配置初始化的 `ArrangementView`。
    pub fn new() -> Self {
        Self::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// tick ↔ x 往返在默认缩放与自定义缩放下都应保持精度。
    #[test]
    fn tick_x_roundtrip() {
        let custom = ArrangementViewport {
            zoom_x: 0.25,
            ..Default::default()
        };

        for viewport in [ArrangementViewport::default(), custom] {
            for tick in [0.0_f64, 480.0, 1920.0, 1_000_000.0] {
                let x = viewport.tick_to_x(tick);
                let restored = viewport.x_to_tick(x);
                assert!(
                    (restored - tick).abs() < 0.01,
                    "tick {tick} 在 zoom_x={} 下往返误差过大: {restored}",
                    viewport.zoom_x
                );
            }
        }
    }

    /// 泳道高度与第 N 轨的局部 y 由缩放直接决定。
    #[test]
    fn lane_height_and_lane_y() {
        let viewport = ArrangementViewport {
            track_height: 48.0,
            zoom_y: 1.5,
            ..Default::default()
        };

        let lane_height = viewport.lane_height();
        assert!((lane_height - viewport.track_height * viewport.zoom_y).abs() < 1e-6);
        assert!((viewport.lane_y(3) - 3.0 * lane_height).abs() < 1e-6);
    }

    /// 可见轨道范围对零轨道与滚动越界都要收敛到合法区间。
    #[test]
    fn visible_track_range_clamps() {
        let viewport = ArrangementViewport::default();
        assert_eq!(
            viewport.visible_track_range(0),
            (0, 0),
            "零轨道不应 panic，也不应返回越界区间"
        );

        let (first, last) = viewport.visible_track_range(4);
        assert!(first <= 3, "first={first} 越界");
        assert!(last <= 4, "last={last} 越界");
        assert!(first <= last);

        let scrolled = ArrangementViewport {
            scroll_y: 200.0,
            ..Default::default()
        };
        let (first, last) = scrolled.visible_track_range(4);
        assert!(first <= 3, "滚动后 first={first} 越界");
        assert!(last <= 4, "滚动后 last={last} 越界");
    }

    /// 滚动钳制：负值归零、超大值压到上限，且缓存的 tick 终点参与横向上限。
    #[test]
    fn clamp_scroll_keeps_bounds() {
        let mut viewport = ArrangementViewport {
            scroll_x: -100.0,
            scroll_y: -50.0,
            ..Default::default()
        };
        viewport.clamp_scroll(4);
        assert_eq!(viewport.scroll_x, 0.0, "负横向滚动应归零");
        assert_eq!(viewport.scroll_y, 0.0, "负纵向滚动应归零");

        viewport.scroll_x = 1.0e9;
        viewport.scroll_y = 1.0e9;
        viewport.clamp_scroll(4);
        assert_eq!(viewport.scroll_y, 0.0, "四轨总高不足画布，纵向上限为 0");
        let max_x = viewport.total_ticks as f32 * viewport.zoom_x - viewport.canvas_size.x;
        assert!(
            (viewport.scroll_x - max_x).abs() < 0.01,
            "横向上限应来自总 tick"
        );

        // 缓存的音符终点大于总 tick 时，应改由它决定横向上限
        viewport.total_ticks = 0;
        viewport.zoom_x = 1.0;
        viewport.cached_max_tick_end = 2_000_000.0;
        viewport.scroll_x = 3_000_000.0;
        viewport.clamp_scroll(4);
        assert!(
            (viewport.scroll_x - (2_000_000.0 - 800.0)).abs() < 0.01,
            "cached_max_tick_end 应参与横向上限"
        );
    }

    /// 水平缩放后指针下的 tick 不应漂移。
    #[test]
    fn zoom_around_x_keeps_pointer_tick() {
        let mut viewport = ArrangementViewport::default();
        let pointer_x = 200.0_f32;
        let before = viewport.x_to_tick(viewport.scroll_x + pointer_x);

        viewport.zoom_around_x(pointer_x, 2.0);

        let after = viewport.x_to_tick(viewport.scroll_x + pointer_x);
        assert!(
            (after - before).abs() < 0.01,
            "指针下的 tick 应保持: {before} -> {after}"
        );
    }

    /// 垂直缩放后指针处的轨道小数位置不应漂移。
    #[test]
    fn zoom_lane_height_keeps_track_fraction() {
        let mut viewport = ArrangementViewport::default();
        let pointer_y = 100.0_f32;
        let before = (viewport.scroll_y + pointer_y) / viewport.lane_height();

        // 50 轨保证放大后内容仍高于视口，滚动钳制不干预锚点断言。
        viewport.zoom_lane_height_for_tracks(pointer_y, 2.0, 50);

        let after = (viewport.scroll_y + pointer_y) / viewport.lane_height();
        assert!(
            (after - before).abs() < 0.01,
            "指针处的轨道小数应保持: {before} -> {after}"
        );
    }

    /// 水平缩放：最大缩放钳到声明上限，且不设最小缩放（低于旧 0.01 仍生效）。
    #[test]
    fn zoom_around_x_caps_max_and_allows_shrink() {
        let mut viewport = ArrangementViewport::default();
        viewport.zoom_around_x(0.0, 1.0e6);
        assert!(
            (viewport.zoom_x - MAX_ARRANGEMENT_ZOOM_X).abs() < f32::EPSILON,
            "横向最大缩放应钳到 {MAX_ARRANGEMENT_ZOOM_X}，实际 {}",
            viewport.zoom_x
        );

        viewport.zoom_x = 0.02;
        viewport.zoom_around_x(0.0, 0.1);
        assert!(
            (viewport.zoom_x - 0.002).abs() < 1e-6,
            "横向应允许缩到旧最小缩放 0.01 以下，实际 {}",
            viewport.zoom_x
        );

        viewport.zoom_around_x(0.0, 0.0);
        assert!(
            (viewport.zoom_x - 0.002).abs() < 1e-6,
            "非正缩放因子应被忽略，实际 {}",
            viewport.zoom_x
        );
    }

    /// 垂直缩放：最大缩放钳到声明上限；轨道足够多时允许缩到旧最小 0.2 以下，
    /// 但缩到“显示范围超轨道数量”前会钳在全部轨道刚好铺满视口，避免下方留白。
    #[test]
    fn zoom_lane_height_caps_max_and_stops_at_track_fit() {
        let mut viewport = ArrangementViewport::default();
        viewport.zoom_lane_height_for_tracks(0.0, 1.0e6, 200);
        assert!(
            (viewport.zoom_y - MAX_ARRANGEMENT_ZOOM_Y).abs() < f32::EPSILON,
            "纵向最大缩放应钳到 {MAX_ARRANGEMENT_ZOOM_Y}，实际 {}",
            viewport.zoom_y
        );

        // 200 轨铺满视口的缩放 = 600 / (200 * 48) = 0.0625，低于旧最小缩放 0.2。
        viewport.zoom_y = 0.3;
        viewport.zoom_lane_height_for_tracks(0.0, 0.5, 200);
        assert!(
            (viewport.zoom_y - 0.15).abs() < 1e-6,
            "轨道未铺满前应允许缩到旧最小缩放 0.2 以下，实际 {}",
            viewport.zoom_y
        );

        viewport.zoom_lane_height_for_tracks(0.0, 0.1, 200);
        let fit = viewport.canvas_size.y / (200.0 * viewport.track_height);
        assert!(
            (viewport.zoom_y - fit).abs() < 1e-6,
            "继续缩小应钳在铺满缩放 {fit}，实际 {}",
            viewport.zoom_y
        );
        let total_h = 200.0 * viewport.track_height * viewport.zoom_y;
        assert!(
            total_h + 1e-3 >= viewport.canvas_size.y,
            "钳正后不得露出轨道下方空白：总高 {total_h} / 视口 {}",
            viewport.canvas_size.y
        );
        assert_eq!(viewport.scroll_y, 0.0, "铺满后纵向滚动应归零");
    }

    /// 少量轨道默认缩放下本就有留白：缩小方向不得继续压低，也不得向上跳变；
    /// 先放大再缩回应能回到默认缩放 1.0，而不是卡在当前放大值。
    #[test]
    fn zoom_lane_height_blocks_shrink_when_tracks_already_short() {
        let mut viewport = ArrangementViewport::default();
        let before = viewport.zoom_y;
        viewport.zoom_lane_height_for_tracks(100.0, 0.5, 2);
        assert!(
            (viewport.zoom_y - before).abs() < f32::EPSILON,
            "已小于铺满缩放时不得继续缩小（也不得跳升）：before={before}, after={}",
            viewport.zoom_y
        );

        viewport.zoom_y = 5.0;
        viewport.zoom_lane_height_for_tracks(0.0, 0.1, 2);
        assert!(
            (viewport.zoom_y - 1.0).abs() < 1e-6,
            "放大后缩回应能回到默认缩放 1.0，不得卡在放大值，实际 {}",
            viewport.zoom_y
        );
    }

    /// 纵向滚动钳正：滚动超过新轨道总高时应压回上限，且不产生 NaN。
    #[test]
    fn clamp_scroll_y_uses_track_count() {
        let mut viewport = ArrangementViewport {
            zoom_y: 1.0,
            scroll_y: 1000.0,
            ..Default::default()
        };
        // 25 轨 × 48px = 1200 > 600，可滚动上限 600。
        viewport.clamp_scroll_y(25);
        assert!((viewport.scroll_y - 600.0).abs() < 1e-3);
        // 缩到铺满：25 × 48 × 0.5 = 600，上限归零。
        viewport.zoom_y = 0.5;
        viewport.clamp_scroll_y(25);
        assert_eq!(viewport.scroll_y, 0.0);
        viewport.scroll_y = f32::NAN;
        viewport.clamp_scroll_y(25);
        assert_eq!(viewport.scroll_y, 0.0, "NaN 滚动应归零");
    }

    /// 取消最小缩放后 zoom_y 可极小；可见轨道范围仍需收敛，不能溢出或 panic。
    #[test]
    fn visible_track_range_survives_tiny_zoom() {
        let viewport = ArrangementViewport {
            zoom_y: 1.0e-30,
            ..Default::default()
        };
        let (first, last) = viewport.visible_track_range(4);
        assert!(first <= 3, "first={first} 越界");
        assert_eq!(last, 4, "极小缩放下可见范围应收敛到全部轨道");
    }
}
