//! 洋葱皮 CPU 渲染器：tokio 多 band 并行 + 水平滚动增量。
//!
//! 设计要点：
//! - 每帧只把 `Arc<MidiDocument>` / `Arc<TrackIndex>` 分给 tokio task，渲染期间
//!   **不复制任何音符数据**；
//! - band 之间互不重叠，结果按 band 索引回填；
//! - 全量渲染前清空帧为全透明；窄条渲染只覆盖 `[x0, x1)`，由调用方先
//!   [`CpuOnionRenderer::shift_frame`]；
//! - 输出始终是透明背景的 sRGB RGBA8 帧，背景 alpha = 0、音符 alpha = 255。
//!
//! # 滚动约定
//!
//! `shift_frame(dx)` 的 `dx` 与相机滚动增量同向：`dx > 0` 表示视口向右滚动
//! （`scroll_x` 增大），画面内容向左移动。小数滚动时调用方必须：
//! 1. `dx_int = (new_scroll - frame_scroll).round()`；
//! 2. `shift_frame(dx_int)`；
//! 3. 用 `scroll_x = frame_scroll + dx_int` 的相机调用 `render_strip`；
//! 4. `frame_scroll += dx_int`。
//!
//! 窄条使用帧实际滚动值（整数），不能直接用小数 `camera.scroll_x`，否则主区域
//! 与窄条会出现亚像素错位。

use std::sync::Arc;

use lumino_midi_model::MidiDocument;

use crate::{
    band::{BandJob, BandStats, render_band},
    buffer::BandBuffer,
    camera::CanvasCamera,
    color::NoteStyle,
    compose,
    density::DensityPyramid,
    frame::CpuFrame,
    index::TrackIndex,
    simd::SimdLevel,
    slot::{BandSlot, put_buffer, take_buffer},
};

mod output;
mod overview;
mod region;
mod strip;

pub use crate::CpuOnionRect;

/// 纯 CPU 洋葱皮渲染器。
pub struct CpuOnionRenderer {
    runtime: Option<tokio::runtime::Runtime>,
    band_count: usize,
    slots: Vec<Arc<BandSlot>>,
    strip_slot: Arc<BandSlot>,
    style: Arc<NoteStyle>,
    /// 内部 `0xAARRGGBB` 合成帧。
    frame: Vec<u32>,
    /// 区域重绘的局部合成帧（复用缓冲，避免每次脏区重绘都分配）。
    region_frame: Vec<u32>,
    /// 对外 RGBA8 输出帧。
    output: CpuFrame,
    width: u32,
    height: u32,
    simd: SimdLevel,
    visible_notes: u64,
    overview_scratch: crate::density::OverviewScratch,
    /// 上一帧是否总览档；跨档时丢弃旧输出缓冲，杜绝热力图残影。
    last_overview: Option<bool>,
    /// 上一帧是否走彩色覆盖光栅；与 Exact/热力图切换时同样换新缓冲。
    last_coverage: Option<bool>,
}

impl CpuOnionRenderer {
    /// 创建渲染器。
    ///
    /// `worker_threads` 至少为 1；`track_count` 用于预建调色板颜色缓存，
    /// 文档轨数超出缓存时查询路径会即时计算，不会漏画。
    /// tokio runtime 构建失败时自动退化为调用线程顺序渲染（不 panic）。
    #[must_use]
    pub fn new(worker_threads: usize, track_count: usize) -> Self {
        crate::profiling::tracy_span!("cpu_onion.renderer.new");
        let band_count = worker_threads.max(1);
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(band_count)
            .enable_all()
            .build()
            .ok();
        let slots = (0..band_count).map(|_| Arc::new(BandSlot::new())).collect();
        Self {
            runtime,
            band_count,
            slots,
            strip_slot: Arc::new(BandSlot::new()),
            style: Arc::new(NoteStyle::new(track_count)),
            frame: Vec::new(),
            region_frame: Vec::new(),
            output: CpuFrame::default(),
            width: 0,
            height: 0,
            simd: SimdLevel::detect(false),
            visible_notes: 0,
            overview_scratch: crate::density::OverviewScratch::default(),
            last_overview: None,
            last_coverage: None,
        }
    }

    /// 窗口尺寸变化（重建内部帧缓冲）。
    pub fn resize(&mut self, width: u32, height: u32) {
        crate::profiling::tracy_span!("cpu_onion.renderer.resize");
        let expected_pixels = (width as usize).checked_mul(height as usize);
        if self.width == width && self.height == height && expected_pixels == Some(self.frame.len())
        {
            // 输出帧可能因跨档/尺寸变化失效；尺寸没变时**不能**清内部帧，
            // 否则下一次窄条/区域重绘会从空帧重建。
            return;
        }
        self.width = width;
        self.height = height;
        self.frame = vec![0; expected_pixels.unwrap_or(0)];
        self.output = CpuFrame::default();
        self.visible_notes = 0;
        self.last_overview = None;
        self.last_coverage = None;
    }

    /// 调色板切换后重建每轨颜色缓存。
    ///
    /// 与 GPU 洋葱皮流在 `palette_idx` 变化时重建实例颜色同口径；不重建
    /// runtime / 帧缓冲，下一次 `render_full` 生效。
    pub fn refresh_palette(&mut self, track_count: usize) {
        crate::profiling::tracy_span!("cpu_onion.renderer.refresh_palette");
        self.style = Arc::new(NoteStyle::new(track_count));
    }

    /// 全量渲染一帧：清空为全透明后重画所有可见洋葱皮音符。
    ///
    /// `camera.width` / `height` 应与 [`Self::resize`] 的帧尺寸一致；高度不一致
    /// 时 band 合成会因尺寸校验被跳过（输出保持透明，不 panic）。
    /// `current_track` 越界或 `muted` 长度不足时按「非当前 / 未静音」处理。
    ///
    /// 本入口恒走 Exact；总览 LOD 用 [`Self::render_full_with_density`]。
    pub fn render_full(
        &mut self,
        document: Arc<MidiDocument>,
        index: Arc<TrackIndex>,
        camera: &CanvasCamera,
        current_track: usize,
        muted: &[bool],
    ) -> &CpuFrame {
        self.render_full_with_density(document, index, camera, current_track, muted, None)
    }

    /// 全量渲染一帧，按缩放选择 Exact / 彩色覆盖 / 热力图。
    ///
    /// 优先级：
    /// 1. `density.can_render_coverage(camera)` → 彩色覆盖光栅（真实轨道色，
    ///    单元 ≤2px；当前轨/静音轨走单元内第一、第二候选）；
    /// 2. 同屏小节数 ≥30 且覆盖不可用 → 蓝色密度热力图（兜底）；
    /// 3. 其余 → 与 [`Self::render_full`] 逐像素一致的 Exact。
    ///
    /// 两条简化层都是**整帧**输出（透明背景），调用方不得按区域/窄条复用：
    /// 覆盖/密度会随相机整屏重采样。
    #[allow(clippy::too_many_arguments)]
    pub fn render_full_with_density(
        &mut self,
        document: Arc<MidiDocument>,
        index: Arc<TrackIndex>,
        camera: &CanvasCamera,
        current_track: usize,
        muted: &[bool],
        density: Option<&DensityPyramid>,
    ) -> &CpuFrame {
        crate::profiling::tracy_span!("cpu_onion.render_full");
        self.ensure_frame_size();

        let width = self.width;
        let height = self.height;
        crate::profiling::tracy_plot!("cpu_onion.frame.width", width);
        crate::profiling::tracy_plot!("cpu_onion.frame.height", height);
        if width == 0 || height == 0 {
            return &self.output;
        }

        if self.try_render_simplified(&index, camera, density, current_track, muted) {
            return &self.output;
        }

        crate::profiling::tracy_zone!("cpu_onion.clear_frame", { self.clear_frame() });
        let (ranges, jobs) = crate::profiling::tracy_zone!("cpu_onion.build_band_jobs", {
            self.build_band_jobs(width, camera, current_track, muted, &index, &document)
        });

        let results = self.run_band_jobs(jobs);
        crate::profiling::tracy_zone!("cpu_onion.compose_bands", {
            for (band_index, buffer, stats) in results {
                if let Some(&(x0, x1)) = ranges.get(band_index) {
                    compose::compose_band(
                        &mut self.frame,
                        self.width as usize,
                        self.height as usize,
                        x0,
                        x1,
                        &buffer,
                    );
                }
                self.visible_notes = self.visible_notes.saturating_add(stats.visible_notes);
                if let Some(slot) = self.slots.get(band_index) {
                    put_buffer(slot, buffer);
                }
            }
        });
        compose::write_output(
            &self.frame,
            self.width as usize,
            self.height as usize,
            &mut self.output,
            0,
            width,
            self.simd,
        );
        crate::profiling::tracy_plot!("cpu_onion.visible_notes", self.visible_notes);
        &self.output
    }

    /// 当前对外帧。
    #[must_use]
    pub fn frame(&self) -> &CpuFrame {
        &self.output
    }

    /// 最近一次 `render_full` / `render_strip` 实际绘制的音符数（诊断用）。
    #[must_use]
    pub fn visible_notes(&self) -> u64 {
        self.visible_notes
    }

    fn ensure_frame_size(&mut self) {
        let width = self.width as usize;
        let height = self.height as usize;
        let len = width.saturating_mul(height);
        if self.frame.len() != len {
            self.frame = vec![0; len];
        }
        let bytes = len.saturating_mul(4);
        if self.output.width != self.width
            || self.output.height != self.height
            || self.output.pixels.len() != bytes
        {
            self.output = CpuFrame::new(self.width, self.height);
        }
    }

    fn clear_frame(&mut self) {
        self.frame.fill(0);
        self.visible_notes = 0;
    }

    /// 简化层整帧出口：彩色覆盖光栅优先于热力图。
    ///
    /// 命中任一简化层时整帧已画完并返回 `true`；返回 `false` 表示本帧该走 Exact。
    fn try_render_simplified(
        &mut self,
        index: &TrackIndex,
        camera: &CanvasCamera,
        density: Option<&DensityPyramid>,
        current_track: usize,
        muted: &[bool],
    ) -> bool {
        crate::profiling::tracy_span!("cpu_onion.try_simplified");
        let width = self.width;
        let height = self.height;
        // 总览分支自己覆盖整帧（每一行都写入，无密度处写透明），不必先清两次
        // （`clear_frame` 会同时清内部帧 + 输出帧，1080p 白付 ~16MB 写入）。
        //
        // 跨档（Overview ↔ Exact）必须换一块全新输出缓冲：旧帧可能仍被 UI /
        // GPU 上传侧持有，共享 Arc 时只靠 COW 也可能让下游拿错一帧。换缓冲 +
        // 版本递增是纹理刷新的双保险。
        let overview = density.is_some_and(|density| {
            density.key_count() == camera.key_count && crate::density::uses_overview(index, camera)
        });
        // 彩色覆盖光栅优先于热力图：只要覆盖金字塔能保证 1px 精度就按真实
        // 轨道颜色出图。它同样适用于 `<30` 小节——那正是 Exact 在密集谱面
        // 下扫上亿音符的区间；显示语义仍是「原始音符的像素覆盖」，不是密度热力。
        let coverage = density.is_some_and(|density| {
            density.key_count() == camera.key_count && density.can_render_coverage(camera)
        });
        if self.last_overview != Some(overview) || self.last_coverage != Some(coverage) {
            self.output = CpuFrame::new(width, height);
            self.last_overview = Some(overview);
            self.last_coverage = Some(coverage);
        }
        if coverage && let Some(density) = density {
            let estimate = crate::profiling::tracy_zone!("cpu_onion.overview_estimate", {
                crate::density::overview_note_estimate(index, camera)
            });
            self.render_coverage_full(camera, density, estimate, current_track, muted);
            return true;
        }
        if overview && let Some(density) = density {
            let estimate = crate::profiling::tracy_zone!("cpu_onion.overview_estimate", {
                crate::density::overview_note_estimate(index, camera)
            });
            self.render_overview_full(camera, density, estimate);
            return true;
        }
        false
    }

    /// 按 band 数切分 `[0, width)`，为每条 band 构造渲染任务。
    ///
    /// 返回的 `ranges[i]` 是第 `i` 条 band 的 `[x0, x1)`，与 `jobs[i]` 一一对应，
    /// 供合成阶段按 band 索引回填。
    fn build_band_jobs(
        &self,
        width: u32,
        camera: &CanvasCamera,
        current_track: usize,
        muted: &[bool],
        index: &Arc<TrackIndex>,
        document: &Arc<MidiDocument>,
    ) -> (Vec<(u32, u32)>, Vec<BandJob>) {
        crate::profiling::tracy_span!("cpu_onion.build_band_jobs");
        let (key_min, key_max) = camera.visible_key_range();
        let bands = self.band_count.min(width as usize).max(1);
        let band_width = width.div_ceil(bands as u32);
        let muted: Arc<[bool]> = Arc::from(muted);
        let mut ranges = Vec::with_capacity(bands);
        let mut jobs = Vec::with_capacity(bands);
        for band_index in 0..bands {
            let x0 = band_index as u32 * band_width;
            if x0 >= width {
                break;
            }
            let x1 = x0.saturating_add(band_width).min(width);
            let (tick_lo, tick_hi) = camera.tick_range_for_x(x0 as f32, x1 as f32);
            ranges.push((x0, x1));
            jobs.push(BandJob {
                x0,
                x1,
                camera: *camera,
                tick_lo,
                tick_hi,
                key_min,
                key_max,
                current_track,
                muted: Arc::clone(&muted),
                style: Arc::clone(&self.style),
                index: Arc::clone(index),
                document: Arc::clone(document),
                simd: self.simd,
                early_coverage: true,
            });
        }
        (ranges, jobs)
    }

    fn run_band_jobs(&self, jobs: Vec<BandJob>) -> Vec<(usize, BandBuffer, BandStats)> {
        crate::profiling::tracy_span!("cpu_onion.run_band_jobs");
        let Some(runtime) = self.runtime.as_ref() else {
            return self.run_sequential(jobs);
        };
        // 不能用 `Runtime::block_on`：桌面主线程整段生命周期都进入着 app 的 tokio
        // runtime 上下文（`src/lib.rs` 的 `runtime.enter()`），`Handle::try_current()`
        // 恒为 `Ok`，旧实现因此在生产里永远退化为顺序渲染（12 band 全帧 206 ms）。
        // 这里把 band 任务 `spawn` 到渲染器自己的 runtime，再用标准库通道阻塞等待，
        // 调用线程不需要任何 runtime 上下文，调度照常并行。
        let (sender, receiver) = std::sync::mpsc::channel();
        let mut expected = 0usize;
        for (band_index, job) in jobs.into_iter().enumerate() {
            let Some(slot) = self.slots.get(band_index).cloned() else {
                continue;
            };
            expected += 1;
            let sender = sender.clone();
            runtime.spawn(async move {
                crate::profiling::tracy_span!("cpu_onion.band_task");
                let mut buffer = take_buffer(&slot);
                let stats = render_band(&job, &mut buffer);
                let _ = sender.send((band_index, buffer, stats));
            });
        }
        drop(sender);
        let mut results = Vec::with_capacity(expected);
        for _ in 0..expected {
            match receiver.recv() {
                Ok(item) => results.push(item),
                Err(_) => break,
            }
        }
        results.sort_unstable_by_key(|(band_index, _, _)| *band_index);
        results
    }

    fn run_sequential(&self, jobs: Vec<BandJob>) -> Vec<(usize, BandBuffer, BandStats)> {
        crate::profiling::tracy_span!("cpu_onion.run_sequential");
        let mut results = Vec::with_capacity(jobs.len());
        for (band_index, job) in jobs.into_iter().enumerate() {
            let Some(slot) = self.slots.get(band_index) else {
                continue;
            };
            let mut buffer = take_buffer(slot);
            let stats = render_band(&job, &mut buffer);
            results.push((band_index, buffer, stats));
        }
        results
    }
}

impl std::fmt::Debug for CpuOnionRenderer {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("CpuOnionRenderer")
            .field("band_count", &self.band_count)
            .field("width", &self.width)
            .field("height", &self.height)
            .field("simd", &self.simd.name())
            .field("visible_notes", &self.visible_notes)
            .finish()
    }
}

impl Drop for CpuOnionRenderer {
    fn drop(&mut self) {
        // 在 tokio runtime 上下文中直接 drop Runtime 会 panic；后台 shutdown
        // 不等待任务结束，安全且不会阻塞 UI 线程。
        if let Some(runtime) = self.runtime.take() {
            runtime.shutdown_background();
        }
    }
}
