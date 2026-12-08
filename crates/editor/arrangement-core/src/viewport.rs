//! 工程走带视口（框架无关）。
//!
//! 从 `lumino-ui-editor/src/arrangement.rs` 抽出：原实现用 `Point` 表示
//! canvas 偏移/尺寸，替换成中立的 `Point2` 后由编辑内核与 egui 共用。

use lumino_message::types::geometry::Point2;

/// 走带视图 X 轴最小缩放。
pub const MIN_ARRANGEMENT_ZOOM_X: f32 = 0.01;
/// 走带视图 X 轴最大缩放。
pub const MAX_ARRANGEMENT_ZOOM_X: f32 = 10.0;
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
        let lane_height = self.lane_height();
        let first =
            ((self.scroll_y / lane_height).floor() as usize).min(num_tracks.saturating_sub(1));
        let visible_count = (self.canvas_size.y / lane_height).ceil() as usize + 1;
        let last = (first + visible_count).min(num_tracks);
        (first, last)
    }

    /// 限制滚动范围，避免视图超出内容边界
    pub fn clamp_scroll(&mut self, num_tracks: usize) {
        let lane_height = self.lane_height();
        let max_scroll_y = (num_tracks as f32 * lane_height - self.canvas_size.y).max(0.0);
        self.scroll_y = self.scroll_y.clamp(0.0, max_scroll_y);

        let effective_max_tick = self
            .cached_max_tick_end
            .max(self.total_ticks as f32)
            .max(crate::viewport::DEFAULT_MIN_TICKS);
        let max_scroll_x = (effective_max_tick * self.zoom_x - self.canvas_size.x).max(0.0);
        self.scroll_x = self.scroll_x.clamp(0.0, max_scroll_x);
    }

    /// 以指针位置为中心水平缩放
    pub fn zoom_around_x(&mut self, pointer_x: f32, factor: f32) {
        let tick_at_pointer = (self.scroll_x + pointer_x) as f64 / self.zoom_x as f64;
        self.zoom_x = (self.zoom_x * factor).clamp(MIN_ARRANGEMENT_ZOOM_X, MAX_ARRANGEMENT_ZOOM_X);
        self.scroll_x = (tick_at_pointer * self.zoom_x as f64 - pointer_x as f64) as f32;
        self.scroll_x = self.scroll_x.max(0.0);
    }

    /// 以指针位置为中心垂直缩放
    pub fn zoom_lane_height(&mut self, pointer_y: f32, factor: f32) {
        let old_height = self.lane_height();
        self.zoom_y = (self.zoom_y * factor).clamp(0.2, 5.0);
        let new_height = self.lane_height();
        let track_frac = (self.scroll_y + pointer_y) / old_height;
        self.scroll_y = track_frac * new_height - pointer_y;
        self.scroll_y = self.scroll_y.max(0.0);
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

        viewport.zoom_lane_height(pointer_y, 2.0);

        let after = (viewport.scroll_y + pointer_y) / viewport.lane_height();
        assert!(
            (after - before).abs() < 0.01,
            "指针处的轨道小数应保持: {before} -> {after}"
        );
    }
}
