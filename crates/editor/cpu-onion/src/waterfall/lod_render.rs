//! 瀑布流 LOD 重采样：彩色覆盖（Exact 色彩近似）与蓝色密度热力图。
//!
//! 坐标口径：屏幕行 y 的中心 `y + 0.5` 映射到
//! `tick = (scroll_x + keyboard_y - (y + 0.5)) / zoom_x`（`NOTE_SHADER` 的逆变换）；
//! 屏幕列 x 通过 [`KeyLayout`] 的像素列键表映回白键 / 黑键列（黑键列与白键列可重叠，
//! 覆盖层取二者中轨下标更大者，与 Exact 后画覆盖一致）。
//!
//! 每行像素只取决于该行 tick 与文档，因此与 Exact 一样支持「竖直平移 + 顶部窄条」：
//! 增量结果必须与同 scroll 整帧逐像素一致（渲染器测试锁定）。

use super::{
    geometry::{KeyLayout, NO_KEY},
    keys::NO_TRACK,
    lod::WaterfallLod,
    style::WaterfallStyle,
};
use crate::simd::{SimdLevel, fill_row};

/// 一次 LOD 行带渲染的上下文（收敛参数，避免超长参数表）。
pub(crate) struct LodRenderCtx<'a> {
    pub(crate) frame: &'a mut [u32],
    pub(crate) layout: &'a KeyLayout,
    pub(crate) lod: &'a WaterfallLod,
    pub(crate) style: &'a WaterfallStyle,
    pub(crate) zoom_x: f32,
    pub(crate) scroll_x: f32,
    pub(crate) row_min: u32,
    pub(crate) row_max: u32,
    pub(crate) simd: SimdLevel,
}

/// 某行像素对应的 tick；越界（负 / 超出 total_ticks / 非有限）返回 `None`。
///
/// 用 f64 求和：`scroll_x - y - 0.5 + keyboard_y` 在平移前后数值严格相等，
/// 保证「竖直平移 + 顶部窄条」与整帧重采样逐像素一致。
#[inline]
fn row_tick(
    y: usize,
    keyboard_y: f32,
    scroll_x: f32,
    zoom_x: f32,
    total_ticks: u32,
) -> Option<u32> {
    let tick = (f64::from(scroll_x) - y as f64 - 0.5 + f64::from(keyboard_y)) / f64::from(zoom_x);
    if !tick.is_finite() || tick < 0.0 || tick > f64::from(total_ticks) {
        return None;
    }
    Some(tick as u32)
}

/// 彩色覆盖光栅：每 key × tick 单元取顶部轨道颜色。
///
/// 优化：白键列铺满整行（SIMD 行填充），黑键列只在顶部轨道下标大于底层白键轨道时
/// 覆盖重叠像素（与 Exact「后画覆盖」一致），避免逐像素双查表。
pub(crate) fn render_coverage(ctx: &mut LodRenderCtx<'_>, level: usize) {
    crate::profiling::tracy_span!("cpu_onion.waterfall.render_coverage");
    let Some((bin_ticks, bins)) = ctx.lod.coverage_shape(level) else {
        return;
    };
    let width = ctx.layout.width() as usize;
    let height = ctx.layout.height() as usize;
    let row_min = (ctx.row_min as usize).min(height);
    let row_max = (ctx.row_max as usize).min(height);
    let columns = ctx.layout.columns();
    let keys = usize::from(ctx.layout.key_count()).min(columns.len());
    if width == 0
        || row_max <= row_min
        || ctx.frame.len() != width.saturating_mul(height)
        || row_max > ctx.layout.note_rows() as usize
    {
        return;
    }
    let mut key_tracks = [NO_TRACK; super::geometry::MAX_NOTE_KEYS];
    let mut key_colors = [0u32; super::geometry::MAX_NOTE_KEYS];
    let white_keys = ctx.layout.white_keys();
    let bin_ticks_u64 = u64::from(bin_ticks);
    let keyboard_y = ctx.layout.keyboard_y();
    for y in row_min..row_max {
        let Some(row) = ctx.frame.get_mut(y * width..(y + 1) * width) else {
            continue;
        };
        row.fill(0);
        let Some(tick) = row_tick(
            y,
            keyboard_y,
            ctx.scroll_x,
            ctx.zoom_x,
            ctx.lod.total_ticks(),
        ) else {
            continue;
        };
        let bin = ((tick as u64) / bin_ticks_u64) as usize;
        let bin = bin.min(bins.saturating_sub(1));
        key_tracks.fill(NO_TRACK);
        key_colors.fill(0);
        for key in 0..keys {
            if let Some(track) = ctx.lod.coverage_track(level, bin, key) {
                key_tracks[key] = track as u32;
                key_colors[key] = ctx.style.color_argb(track);
            }
        }
        for (key, column) in columns.iter().enumerate().take(keys) {
            if column.is_black {
                continue;
            }
            let x0 = column.px0.clamp(0, width as i32);
            let x1 = column.px1.clamp(0, width as i32);
            if x1 > x0 {
                fill_row(row, x0, x1, key_colors[key], ctx.simd);
            }
        }
        for (key, column) in columns.iter().enumerate().take(keys) {
            if !column.is_black {
                continue;
            }
            let black_track = key_tracks[key];
            if black_track == NO_TRACK {
                continue;
            }
            let color = key_colors[key];
            let x0 = column.px0.clamp(0, width as i32);
            let x1 = column.px1.clamp(0, width as i32);
            for x in x0.max(0)..x1 {
                let white = white_keys.get(x as usize).copied().unwrap_or(NO_KEY);
                let white_track = if white == NO_KEY {
                    NO_TRACK
                } else {
                    key_tracks[usize::from(white)]
                };
                if white_track == NO_TRACK || black_track > white_track {
                    row[x as usize] = color;
                }
            }
        }
    }
}

/// 蓝色密度热力图（与钢琴卷帘 `render_overview_with_scratch` 同色带/同选层）。
pub(crate) fn render_overview(ctx: &mut LodRenderCtx<'_>, level: usize) {
    crate::profiling::tracy_span!("cpu_onion.waterfall.render_overview");
    let Some((bin_ticks, bins, max_count)) = ctx.lod.heat_shape(level) else {
        return;
    };
    let width = ctx.layout.width() as usize;
    let height = ctx.layout.height() as usize;
    let row_min = (ctx.row_min as usize).min(height);
    let row_max = (ctx.row_max as usize).min(height);
    let columns = ctx.layout.columns();
    let keys = usize::from(ctx.layout.key_count()).min(columns.len());
    if width == 0
        || row_max <= row_min
        || ctx.frame.len() != width.saturating_mul(height)
        || row_max > ctx.layout.note_rows() as usize
    {
        return;
    }
    let bin_ticks_u64 = u64::from(bin_ticks);
    let keyboard_y = ctx.layout.keyboard_y();
    for y in row_min..row_max {
        let Some(row) = ctx.frame.get_mut(y * width..(y + 1) * width) else {
            continue;
        };
        row.fill(0);
        let Some(tick) = row_tick(
            y,
            keyboard_y,
            ctx.scroll_x,
            ctx.zoom_x,
            ctx.lod.total_ticks(),
        ) else {
            continue;
        };
        let bin = ((tick as u64) / bin_ticks_u64) as usize;
        let bin = bin.min(bins.saturating_sub(1));
        // 白键列先铺（覆盖整个宽度分区），黑键列只在有计数时覆盖其上。
        for (key, column) in columns.iter().enumerate().take(keys) {
            if column.is_black {
                continue;
            }
            let count = ctx.lod.heat_count(level, bin, key);
            let color = if count == 0 {
                0
            } else {
                WaterfallLod::heat_argb(count, max_count)
            };
            let x0 = column.px0.clamp(0, width as i32);
            let x1 = column.px1.clamp(0, width as i32);
            if x1 > x0 {
                fill_row(row, x0, x1, color, ctx.simd);
            }
        }
        for (key, column) in columns.iter().enumerate().take(keys) {
            if !column.is_black {
                continue;
            }
            let count = ctx.lod.heat_count(level, bin, key);
            if count == 0 {
                continue;
            }
            let color = WaterfallLod::heat_argb(count, max_count);
            let x0 = column.px0.clamp(0, width as i32);
            let x1 = column.px1.clamp(0, width as i32);
            if x1 > x0 {
                fill_row(row, x0, x1, color, ctx.simd);
            }
        }
    }
}
