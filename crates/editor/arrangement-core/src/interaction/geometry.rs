//! 工程走带交互几何工具函数

use lumino_message::types::geometry::{Point2, Rect2};

use lumino_core::SnapSpec;

use crate::viewport::ArrangementViewport;

/// 将屏幕坐标转换为 Canvas 局部坐标。
#[inline]
pub fn local_pos(pos: Point2, bounds: Rect2) -> Point2 {
    Point2::new(pos.x - bounds.x, pos.y - bounds.y)
}

/// 将屏幕坐标限制在 Canvas 边界内后转换为局部坐标。
#[inline]
pub fn clamped_local(pos: Point2, bounds: Rect2) -> Point2 {
    Point2::new(
        pos.x.clamp(bounds.x, bounds.x + bounds.width) - bounds.x,
        pos.y.clamp(bounds.y, bounds.y + bounds.height) - bounds.y,
    )
}

/// 判断局部坐标是否落在给定选择矩形内。
pub fn inside_selection_rect(
    local: Point2,
    arr_sel_rect: Option<(f64, f64, usize, usize)>,
    viewport: &ArrangementViewport,
) -> bool {
    let Some((t_start, t_end, track_lo, track_hi)) = arr_sel_rect else {
        return false;
    };
    let lh = viewport.lane_height();
    let scroll_y = viewport.scroll_y;
    let scroll_x = viewport.scroll_x;
    let sy = track_lo as f32 * lh - scroll_y;
    let ey = (track_hi as f32 + 1.0) * lh - scroll_y;
    let sx = viewport.tick_to_x(t_start) - scroll_x;
    let ex = viewport.tick_to_x(t_end) - scroll_x;
    let min_x = sx.min(ex);
    let max_x = sx.max(ex);
    let min_y = sy.min(ey);
    let max_y = sy.max(ey);
    local.x >= min_x && local.x <= max_x && local.y >= min_y && local.y <= max_y
}

/// 将 tick 对齐到当前精度网格。
///
/// 支持拍号变化：吸附间隔在拍号段内按段内拍长计算，且从段起点对齐，
/// 保证框选/移动结果与按拍号绘制的网格线一致（避免"框选框错位"）。
/// `time_signatures` 为空时回退到旧行为（固定 ppq 间隔）。
pub fn snap_tick(tick: f64, spec: SnapSpec, ppq: u16, time_signatures: &[(u32, u8, u8)]) -> f64 {
    let (seg_start, numerator, denominator) = if time_signatures.is_empty() {
        (0_u32, 4_u8, 4_u8)
    } else {
        ts_segment_at(tick, time_signatures)
    };
    let interval = spec.ticks_in_measure(ppq, numerator, denominator) as f64;
    if interval <= 0.0 {
        return tick;
    }
    let offset = tick - seg_start as f64;
    seg_start as f64 + (offset / interval).round() * interval
}

/// 返回 tick 所在拍号段 (段起点 tick, 分子, 分母)；空列表回退 4/4（起点 0）。
fn ts_segment_at(tick: f64, time_signatures: &[(u32, u8, u8)]) -> (u32, u8, u8) {
    let mut active = (0_u32, 4_u8, 4_u8);
    for &(ts_tick, num, den) in time_signatures {
        if tick >= ts_tick as f64 {
            active = (ts_tick, num, den);
        } else {
            break;
        }
    }
    active
}

/// 计算框选/橡皮擦的对齐边界。
/// 返回 `(view_sx, view_ex, view_sy, view_ey, t_start, t_end, track_lo, track_hi)`。
#[allow(clippy::too_many_arguments)]
pub fn arrange_snapped_bounds(
    start: Point2,
    end: Point2,
    viewport: &ArrangementViewport,
    precision: SnapSpec,
    ppq: u16,
    time_signatures: &[(u32, u8, u8)],
) -> (f32, f32, f32, f32, f64, f64, usize, usize) {
    let sx = start.x.min(end.x);
    let ex = start.x.max(end.x);
    let sy = start.y.min(end.y);
    let ey = start.y.max(end.y);

    let tick_s = viewport.x_to_tick(sx + viewport.scroll_x);
    let tick_e = viewport.x_to_tick(ex + viewport.scroll_x);
    let snapped_s = snap_tick(tick_s, precision, ppq, time_signatures);
    let snapped_e = snap_tick(tick_e, precision, ppq, time_signatures);
    let t_start = snapped_s.min(snapped_e);
    let mut t_end = snapped_s.max(snapped_e);

    let interval = snap_interval(precision, ppq, time_signatures);
    if t_end <= t_start {
        t_end = t_start + interval.max(1.0);
    }

    let lh = viewport.lane_height();
    let scroll_y = viewport.scroll_y;
    let track_lo = ((scroll_y + sy) / lh).floor().max(0.0) as usize;
    let track_hi = ((scroll_y + ey) / lh).floor().max(0.0) as usize;

    let view_sy = track_lo as f32 * lh - scroll_y;
    let view_ey = (track_hi as f32 + 1.0) * lh - scroll_y;

    let view_sx = viewport.tick_to_x(t_start);
    let view_ex = viewport.tick_to_x(t_end);

    (
        view_sx, view_ex, view_sy, view_ey, t_start, t_end, track_lo, track_hi,
    )
}

/// 计算当前拍号段下的吸附间隔（snap_tick 内部逻辑的复刻，用于最小宽度兜底）
fn snap_interval(spec: SnapSpec, ppq: u16, time_signatures: &[(u32, u8, u8)]) -> f64 {
    // 以 tick 0 所在段为准即可（框选起点一般接近 0；段变化时最小宽度略保守无害）
    let (_, numerator, denominator) = if time_signatures.is_empty() {
        (0_u32, 4_u8, 4_u8)
    } else {
        ts_segment_at(0.0, time_signatures)
    };
    spec.ticks_in_measure(ppq, numerator, denominator) as f64
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 局部坐标减去偏移；越界点被钳到最近的边。
    #[test]
    fn local_and_clamped_pos() {
        let bounds = Rect2::new(10.0, 20.0, 100.0, 80.0);

        let local = local_pos(Point2::new(30.0, 50.0), bounds);
        assert!((local.x - 20.0).abs() < 1e-6);
        assert!((local.y - 30.0).abs() < 1e-6);

        let left_bottom = clamped_local(Point2::new(-5.0, 200.0), bounds);
        assert!(left_bottom.x.abs() < 1e-6, "左越界应钳到 0");
        assert!((left_bottom.y - 80.0).abs() < 1e-6, "下越界应钳到高度");

        let right = clamped_local(Point2::new(500.0, 50.0), bounds);
        assert!((right.x - 100.0).abs() < 1e-6, "右越界应钳到宽度");

        let top = clamped_local(Point2::new(50.0, -10.0), bounds);
        assert!(top.y.abs() < 1e-6, "上越界应钳到 0");
    }

    /// 选区内部命中，右侧外部不命中，无选区恒不命中。
    #[test]
    fn inside_selection_rect_edges() {
        let viewport = ArrangementViewport {
            zoom_x: 1.0,
            track_height: 48.0,
            ..Default::default()
        };
        let rect = Some((0.0_f64, 100.0_f64, 0_usize, 1_usize));

        assert!(inside_selection_rect(
            Point2::new(50.0, 50.0),
            rect,
            &viewport
        ));
        assert!(!inside_selection_rect(
            Point2::new(150.0, 50.0),
            rect,
            &viewport
        ));
        assert!(!inside_selection_rect(
            Point2::new(50.0, 50.0),
            None,
            &viewport
        ));
    }

    /// 四分音符吸附按最近的 480 tick 网格取整。
    #[test]
    fn snap_tick_quarters() {
        // 4/4、ppq=480 下 QUARTER 的间隔是 480（见 snap.rs::ticks_in_measure）
        let no_ts: &[(u32, u8, u8)] = &[];
        assert!((snap_tick(470.0, SnapSpec::QUARTER, 480, no_ts) - 480.0).abs() < 1e-6);
        // 700 / 480 = 1.458，round 后为 1，实际落回 480（而非 960）
        assert!((snap_tick(700.0, SnapSpec::QUARTER, 480, no_ts) - 480.0).abs() < 1e-6);
        // 720 / 480 = 1.5，round 远离零得 2，落到 960
        assert!((snap_tick(720.0, SnapSpec::QUARTER, 480, no_ts) - 960.0).abs() < 1e-6);
    }

    /// 反向拖拽被归一化为正向区间。
    #[test]
    fn arrange_snapped_bounds_normalizes_reverse_drag() {
        let viewport = ArrangementViewport {
            zoom_x: 1.0,
            track_height: 48.0,
            ..Default::default()
        };
        let no_ts: &[(u32, u8, u8)] = &[];

        let (_, _, _, _, t_start, t_end, track_lo, track_hi) = arrange_snapped_bounds(
            Point2::new(1000.0, 150.0),
            Point2::new(50.0, 20.0),
            &viewport,
            SnapSpec::QUARTER,
            480,
            no_ts,
        );

        assert!(t_start < t_end, "反向拖拽必须归一化: {t_start} .. {t_end}");
        assert!(t_end > t_start, "区间不能为空");
        assert!(track_lo <= track_hi, "反向拖拽的轨道必须归一化");
    }
}
