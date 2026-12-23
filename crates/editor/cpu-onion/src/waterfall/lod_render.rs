//! 瀑布流 LOD 重采样：彩色覆盖（Exact 色彩近似）与蓝色密度热力图。
//!
//! 坐标口径：屏幕行 y 的中心 `y + 0.5` 映射到
//! `tick = (scroll_x + keyboard_y - (y + 0.5)) / zoom_x`（`NOTE_SHADER` 的逆变换）；
//! 屏幕列 x 通过 [`KeyLayout`] 的像素列键表映回白键 / 黑键列（黑键列与白键列可重叠，
//! 覆盖层取二者中轨下标更大者，与 Exact 后画覆盖一致）。
//!
//! 每行像素只取决于该行 tick 与文档，因此与 Exact 一样支持「竖直平移 + 顶部窄条」：
//! 增量结果必须与同 scroll 整帧逐像素一致（渲染器测试锁定）。
//!
//! 性能：
//! - 单个 LOD 层的 `bin_ticks × zoom_x ≤ 2px`，相邻若干行往往落在同一 bin；同一 bin
//!   的行像素完全相同，故先画进 `scratch` 行缓存，命中同一 bin 时直接整行拷贝；
//! - 黑键列按底层白键预切成段（`KeyLayout::black_overlays`），按轨序整段 SIMD 填充；
//! - 大行带（像素数 ≥ [`PARALLEL_MIN_PIXELS`]）按行用 rayon 并行渲染，每线程保留
//!   自己的行缓存；小行带/小画布走串行，避免线程调度开销。

use rayon::prelude::*;

use super::{
    geometry::{KeyLayout, NO_KEY},
    keys::NO_TRACK,
    lod::WaterfallLod,
    style::WaterfallStyle,
};
use crate::simd::{SimdLevel, fill_row};

/// 触发按行并行渲染的最小像素数（1872×700 窄条远高于此；小画布/小步滚动保持串行）。
const PARALLEL_MIN_PIXELS: usize = 256 * 1024;
/// 并行任务的行分组大小：一次任务顺序画若干行，摊薄 rayon 每任务的调度开销。
const ROWS_PER_TASK: usize = 32;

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

/// 覆盖 LOD 的行绘制器（每线程可持有一份 `scratch` 行缓存）。
struct CoverageRows<'a> {
    layout: &'a KeyLayout,
    lod: &'a WaterfallLod,
    style: &'a WaterfallStyle,
    level: usize,
    keys: usize,
    bins: usize,
    bin_ticks_u64: u64,
    keyboard_y: f32,
    zoom_x: f32,
    scroll_x: f32,
    total_ticks: u32,
    simd: SimdLevel,
}

impl CoverageRows<'_> {
    /// 绘制某 bin 的整行像素（行首清零，白键列按调色板铺满，黑键列按轨序整段覆盖）。
    ///
    /// 白键列几何用 `x + white_w` 取右界，与相邻白键的 `(k+1)*white_w` 在浮点舍入下
    /// 可能留 1px 缝隙，故行首统一清零（仅每个 bin 一次，不由命中行重复）。
    fn paint_row(&self, row: &mut [u32], bin: usize) {
        let width = row.len();
        row.fill(0);
        let columns = self.layout.columns();
        let mut key_tracks = [NO_TRACK; super::geometry::MAX_NOTE_KEYS];
        let mut key_colors = [0u32; super::geometry::MAX_NOTE_KEYS];
        if let Some(cells) = self.lod.coverage_cells(self.level, bin) {
            for (key, cell) in cells.iter().enumerate().take(self.keys) {
                if let Some(track) = cell.track() {
                    key_tracks[key] = track as u32;
                    key_colors[key] = self.style.color_argb(track);
                }
            }
        }
        for (key, column) in columns.iter().enumerate().take(self.keys) {
            if column.is_black {
                continue;
            }
            let color = key_colors[key];
            if color == 0 {
                continue;
            }
            let x0 = column.px0.clamp(0, width as i32);
            let x1 = column.px1.clamp(0, width as i32);
            if x1 > x0 {
                fill_row(row, x0, x1, color, self.simd);
            }
        }
        for (key, column) in columns.iter().enumerate().take(self.keys) {
            if !column.is_black {
                continue;
            }
            let black_track = key_tracks[key];
            if black_track == NO_TRACK {
                continue;
            }
            let color = key_colors[key];
            for span in self.layout.black_overlays(key) {
                let white_track = if span.white_key == NO_KEY {
                    NO_TRACK
                } else {
                    key_tracks[usize::from(span.white_key)]
                };
                if white_track == NO_TRACK || black_track > white_track {
                    fill_row(row, span.x0, span.x1, color, self.simd);
                }
            }
        }
    }

    /// 画一行并返回 `(新绘制 bin 数, 行缓存命中数)`。
    fn draw_row(
        &self,
        y: usize,
        row: &mut [u32],
        scratch: &mut [u32],
        last_bin: &mut Option<usize>,
    ) -> (u64, u64) {
        let Some(tick) = row_tick(
            y,
            self.keyboard_y,
            self.scroll_x,
            self.zoom_x,
            self.total_ticks,
        ) else {
            row.fill(0);
            *last_bin = None;
            return (0, 0);
        };
        let bin = ((tick as u64) / self.bin_ticks_u64) as usize;
        let bin = bin.min(self.bins.saturating_sub(1));
        if *last_bin != Some(bin) {
            self.paint_row(row, bin);
            scratch.copy_from_slice(row);
            *last_bin = Some(bin);
            (1, 0)
        } else {
            row.copy_from_slice(scratch);
            (0, 1)
        }
    }
}

/// 彩色覆盖光栅（行带 `[row_min, row_max)`，同一 bin 复用行缓存）。
pub(crate) fn render_coverage(ctx: &mut LodRenderCtx<'_>, level: usize) {
    crate::profiling::tracy_span!("cpu_onion.waterfall.render_coverage");
    let Some((bin_ticks, bins)) = ctx.lod.coverage_shape(level) else {
        return;
    };
    crate::profiling::tracy_plot!("cpu_onion.waterfall.coverage_level", level as f64);
    crate::profiling::tracy_plot!("cpu_onion.waterfall.coverage_bin_ticks", bin_ticks as f64);
    crate::profiling::tracy_plot!(
        "cpu_onion.waterfall.coverage_rows",
        ctx.row_max.saturating_sub(ctx.row_min) as f64
    );
    let width = ctx.layout.width() as usize;
    let height = ctx.layout.height() as usize;
    let row_min = (ctx.row_min as usize).min(height);
    let row_max = (ctx.row_max as usize).min(height);
    let keys = usize::from(ctx.layout.key_count()).min(ctx.layout.columns().len());
    if width == 0
        || row_max <= row_min
        || ctx.frame.len() != width.saturating_mul(height)
        || row_max > ctx.layout.note_rows() as usize
    {
        return;
    }
    let rows = CoverageRows {
        layout: ctx.layout,
        lod: ctx.lod,
        style: ctx.style,
        level,
        keys,
        bins,
        bin_ticks_u64: u64::from(bin_ticks),
        keyboard_y: ctx.layout.keyboard_y(),
        zoom_x: ctx.zoom_x,
        scroll_x: ctx.scroll_x,
        total_ticks: ctx.lod.total_ticks(),
        simd: ctx.simd,
    };
    let row_count = row_max - row_min;
    let frame = &mut *ctx.frame;
    let band = &mut frame[row_min * width..row_max * width];
    let parallel =
        row_count.saturating_mul(width) >= PARALLEL_MIN_PIXELS && rayon::current_num_threads() > 1;
    crate::profiling::tracy_plot!(
        "cpu_onion.waterfall.coverage_parallel",
        if parallel { 1.0 } else { 0.0 }
    );
    let (painted, copied) = if parallel {
        band.par_chunks_mut(width * ROWS_PER_TASK)
            .enumerate()
            .map_init(
                || (vec![0u32; width], None::<usize>),
                |(scratch, last_bin), (group, chunk)| {
                    let mut totals = (0u64, 0u64);
                    let base_row = row_min + group * ROWS_PER_TASK;
                    for (offset, row) in chunk.chunks_mut(width).enumerate() {
                        let (paint, copy) =
                            rows.draw_row(base_row + offset, row, scratch, last_bin);
                        totals.0 += paint;
                        totals.1 += copy;
                    }
                    totals
                },
            )
            .reduce(
                || (0u64, 0u64),
                |left, right| (left.0 + right.0, left.1 + right.1),
            )
    } else {
        let mut scratch = vec![0u32; width];
        let mut last_bin = None;
        let mut totals = (0u64, 0u64);
        for (offset, row) in band.chunks_mut(width).enumerate() {
            let (paint, copy) = rows.draw_row(row_min + offset, row, &mut scratch, &mut last_bin);
            totals.0 += paint;
            totals.1 += copy;
        }
        totals
    };
    crate::profiling::tracy_plot!("cpu_onion.waterfall.coverage_rows_painted", painted as f64);
    crate::profiling::tracy_plot!("cpu_onion.waterfall.coverage_rows_copied", copied as f64);
}

/// 热力图 LOD 的行绘制器（每线程可持有一份 `scratch` 行缓存）。
struct OverviewRows<'a> {
    layout: &'a KeyLayout,
    lod: &'a WaterfallLod,
    level: usize,
    keys: usize,
    bins: usize,
    max_count: u16,
    bin_ticks_u64: u64,
    keyboard_y: f32,
    zoom_x: f32,
    scroll_x: f32,
    total_ticks: u32,
    simd: SimdLevel,
}

impl OverviewRows<'_> {
    /// 绘制某 bin 的整行像素（行首清零；白键有计数才铺，黑键有计数才覆盖）。
    fn paint_row(&self, row: &mut [u32], bin: usize) {
        let width = row.len();
        row.fill(0);
        let columns = self.layout.columns();
        for (key, column) in columns.iter().enumerate().take(self.keys) {
            if column.is_black {
                continue;
            }
            let count = self.lod.heat_count(self.level, bin, key);
            if count == 0 {
                continue;
            }
            let color = WaterfallLod::heat_argb(count, self.max_count);
            let x0 = column.px0.clamp(0, width as i32);
            let x1 = column.px1.clamp(0, width as i32);
            if x1 > x0 {
                fill_row(row, x0, x1, color, self.simd);
            }
        }
        for (key, column) in columns.iter().enumerate().take(self.keys) {
            if !column.is_black {
                continue;
            }
            let count = self.lod.heat_count(self.level, bin, key);
            if count == 0 {
                continue;
            }
            let color = WaterfallLod::heat_argb(count, self.max_count);
            let x0 = column.px0.clamp(0, width as i32);
            let x1 = column.px1.clamp(0, width as i32);
            if x1 > x0 {
                fill_row(row, x0, x1, color, self.simd);
            }
        }
    }

    /// 画一行并返回 `(新绘制 bin 数, 行缓存命中数)`。
    fn draw_row(
        &self,
        y: usize,
        row: &mut [u32],
        scratch: &mut [u32],
        last_bin: &mut Option<usize>,
    ) -> (u64, u64) {
        let Some(tick) = row_tick(
            y,
            self.keyboard_y,
            self.scroll_x,
            self.zoom_x,
            self.total_ticks,
        ) else {
            row.fill(0);
            *last_bin = None;
            return (0, 0);
        };
        let bin = ((tick as u64) / self.bin_ticks_u64) as usize;
        let bin = bin.min(self.bins.saturating_sub(1));
        if *last_bin != Some(bin) {
            self.paint_row(row, bin);
            scratch.copy_from_slice(row);
            *last_bin = Some(bin);
            (1, 0)
        } else {
            row.copy_from_slice(scratch);
            (0, 1)
        }
    }
}

/// 蓝色密度热力图（与钢琴卷帘 `render_overview_with_scratch` 同色带/同选层）。
pub(crate) fn render_overview(ctx: &mut LodRenderCtx<'_>, level: usize) {
    crate::profiling::tracy_span!("cpu_onion.waterfall.render_overview");
    let Some((bin_ticks, bins, max_count)) = ctx.lod.heat_shape(level) else {
        return;
    };
    crate::profiling::tracy_plot!("cpu_onion.waterfall.overview_level", level as f64);
    crate::profiling::tracy_plot!("cpu_onion.waterfall.overview_bin_ticks", bin_ticks as f64);
    crate::profiling::tracy_plot!(
        "cpu_onion.waterfall.overview_rows",
        ctx.row_max.saturating_sub(ctx.row_min) as f64
    );
    let width = ctx.layout.width() as usize;
    let height = ctx.layout.height() as usize;
    let row_min = (ctx.row_min as usize).min(height);
    let row_max = (ctx.row_max as usize).min(height);
    let keys = usize::from(ctx.layout.key_count()).min(ctx.layout.columns().len());
    if width == 0
        || row_max <= row_min
        || ctx.frame.len() != width.saturating_mul(height)
        || row_max > ctx.layout.note_rows() as usize
    {
        return;
    }
    let rows = OverviewRows {
        layout: ctx.layout,
        lod: ctx.lod,
        level,
        keys,
        bins,
        max_count,
        bin_ticks_u64: u64::from(bin_ticks),
        keyboard_y: ctx.layout.keyboard_y(),
        zoom_x: ctx.zoom_x,
        scroll_x: ctx.scroll_x,
        total_ticks: ctx.lod.total_ticks(),
        simd: ctx.simd,
    };
    let row_count = row_max - row_min;
    let frame = &mut *ctx.frame;
    let band = &mut frame[row_min * width..row_max * width];
    let parallel =
        row_count.saturating_mul(width) >= PARALLEL_MIN_PIXELS && rayon::current_num_threads() > 1;
    crate::profiling::tracy_plot!(
        "cpu_onion.waterfall.overview_parallel",
        if parallel { 1.0 } else { 0.0 }
    );
    let (painted, copied) = if parallel {
        band.par_chunks_mut(width * ROWS_PER_TASK)
            .enumerate()
            .map_init(
                || (vec![0u32; width], None::<usize>),
                |(scratch, last_bin), (group, chunk)| {
                    let mut totals = (0u64, 0u64);
                    let base_row = row_min + group * ROWS_PER_TASK;
                    for (offset, row) in chunk.chunks_mut(width).enumerate() {
                        let (paint, copy) =
                            rows.draw_row(base_row + offset, row, scratch, last_bin);
                        totals.0 += paint;
                        totals.1 += copy;
                    }
                    totals
                },
            )
            .reduce(
                || (0u64, 0u64),
                |left, right| (left.0 + right.0, left.1 + right.1),
            )
    } else {
        let mut scratch = vec![0u32; width];
        let mut last_bin = None;
        let mut totals = (0u64, 0u64);
        for (offset, row) in band.chunks_mut(width).enumerate() {
            let (paint, copy) = rows.draw_row(row_min + offset, row, &mut scratch, &mut last_bin);
            totals.0 += paint;
            totals.1 += copy;
        }
        totals
    };
    crate::profiling::tracy_plot!("cpu_onion.waterfall.overview_rows_painted", painted as f64);
    crate::profiling::tracy_plot!("cpu_onion.waterfall.overview_rows_copied", copied as f64);
}
