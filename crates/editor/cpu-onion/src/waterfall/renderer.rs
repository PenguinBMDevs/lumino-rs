//! 瀑布流 CPU 渲染器：全屏/预览共用，支持 Exact / 覆盖 / 热力图三档与增量平移。
//!
//! 对外只产出透明背景的 RGBA8 帧（`CpuFrame`），不触碰 wgpu；纹理上传与 egui
//! 外部纹理注册由 Host 负责。帧内像素为透明背景 + 不透明音符/键盘。
//!
//! 坐标与外观以 `ui` 的 `KeyboardRenderer` 着色器为准（见 `geometry.rs` / `style.rs`）。
//! LOD 档位与钢琴卷帘 `DensityPyramid` 共用同一套阈值与数据规划（见 `lod.rs`）：
//! 覆盖优先（`bin_ticks × zoom_x ≤ 2px`）→ 覆盖不可用且可见小节数 ≥ 30 走热力图 →
//! 其余 Exact。每行像素只取决于该行 tick 与文档，因此三档都支持「整数像素竖直平移 +
//! 顶部窄条重绘」，与同 scroll 整帧重绘逐像素一致。

use lumino_midi_model::MidiDocument;

use super::{
    geometry::KeyLayout,
    keys::{ActiveKeys, NO_TRACK, compute_active_tracks, draw_keyboard},
    lod::{WaterfallLod, WaterfallLodMode},
    lod_render::{self, LodRenderCtx},
    render::{ExactRenderCtx, clear_rows, render_exact_rows, shift_note_rows},
    style::WaterfallStyle,
};
use crate::{TrackIndex, frame::CpuFrame, simd::SimdLevel};

/// 一次瀑布流渲染的输入参数（全部来自 Host 当前帧真值）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WaterfallParams {
    /// 目标纹理宽（逻辑像素，与 `KeyboardRenderer` 一致）。
    pub width: u32,
    /// 目标纹理高。
    pub height: u32,
    /// 键数（128 / 256）。
    pub key_count: u16,
    /// 横向缩放（像素 / tick；与卷帘一致，也是竖向瀑布流的时间尺度）。
    pub zoom_x: f32,
    /// 滚动偏移（像素）= 播放位置 × zoom_x；落点线 tick = scroll_x / zoom_x。
    pub scroll_x: f32,
    /// 当前主音轨（整轨染蓝）；越界不染色。
    pub current_track: usize,
    /// 当前调色板索引（变化时重建每轨颜色缓存）。
    pub palette_idx: u8,
    /// 文档音符代次（变化时整帧重建、索引/快照由 Host 更新）。
    pub document_gen: u64,
}

impl WaterfallParams {
    /// 便捷构造（测试/调用方填充其余字段时可链式改写）。
    #[must_use]
    pub const fn new(
        width: u32,
        height: u32,
        key_count: u16,
        zoom_x: f32,
        scroll_x: f32,
        current_track: usize,
    ) -> Self {
        Self {
            width,
            height,
            key_count,
            zoom_x,
            scroll_x,
            current_track,
            palette_idx: 0,
            document_gen: 0,
        }
    }
}

/// 强制整帧重建的帧键（不含随播放变化并由平移路径处理的整数滚动）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FrameKey {
    width: u32,
    height: u32,
    key_count: u16,
    zoom_x_bits: u32,
    current_track: usize,
    palette_idx: u8,
    document_gen: u64,
}

impl FrameKey {
    fn from_params(params: &WaterfallParams) -> Self {
        Self {
            width: params.width.max(1),
            height: params.height.max(1),
            key_count: params.key_count.max(1),
            zoom_x_bits: params.zoom_x.to_bits(),
            current_track: params.current_track,
            palette_idx: params.palette_idx,
            document_gen: params.document_gen,
        }
    }
}

/// 整帧/增量共用的外部输入（收敛参数，避免超长参数表）。
struct FullDrawInput<'a> {
    document: &'a MidiDocument,
    index: &'a TrackIndex,
    lod: Option<&'a WaterfallLod>,
    params: &'a WaterfallParams,
    layout: &'a KeyLayout,
    mode: WaterfallLodMode,
    target_scroll: i64,
}

/// 行带渲染输入（收敛 `draw_note_rows` 参数）。
struct RowDrawInput<'a> {
    document: &'a MidiDocument,
    index: &'a TrackIndex,
    lod: Option<&'a WaterfallLod>,
    layout: &'a KeyLayout,
    params: &'a WaterfallParams,
    mode: WaterfallLodMode,
    frame_scroll: f32,
    row_min: u32,
    row_max: u32,
}

/// 纯 CPU 瀑布流渲染器（内部持有内部 ARGB 帧与对外 RGBA8 帧）。
pub struct CpuWaterfallRenderer {
    frame: Vec<u32>,
    output: CpuFrame,
    width: u32,
    height: u32,
    layout: Option<KeyLayout>,
    layout_key: Option<(u32, u32, u16)>,
    style: WaterfallStyle,
    style_key: Option<(usize, u8, usize)>,
    simd: SimdLevel,
    last_frame_key: Option<FrameKey>,
    last_mode: Option<WaterfallLodMode>,
    last_scroll_px: Option<i64>,
    active_keys: ActiveKeys,
    active_scratch: Vec<u32>,
}

impl CpuWaterfallRenderer {
    /// 创建渲染器（首帧按需分配帧缓冲与布局）。
    #[must_use]
    pub fn new(force_scalar: bool) -> Self {
        Self {
            frame: Vec::new(),
            output: CpuFrame::default(),
            width: 0,
            height: 0,
            layout: None,
            layout_key: None,
            style: WaterfallStyle::new(0, usize::MAX),
            style_key: None,
            simd: SimdLevel::detect(force_scalar),
            last_frame_key: None,
            last_mode: None,
            last_scroll_px: None,
            active_keys: [NO_TRACK; 256],
            active_scratch: Vec::new(),
        }
    }

    /// 作废缓存：下一次 [`Self::update`] 必走整帧（Host 安装新索引 / LOD 后调用）。
    pub fn invalidate(&mut self) {
        self.last_frame_key = None;
        self.last_mode = None;
        self.last_scroll_px = None;
    }

    /// 强制颜色缓存重建（调色板内容切换但索引未变时由 Host 调用）。
    pub fn refresh_palette(&mut self) {
        self.style_key = None;
        self.last_frame_key = None;
    }

    /// 当前输出帧（像素改变后调用方负责上传纹理）。
    #[must_use]
    pub fn frame(&self) -> &CpuFrame {
        &self.output
    }

    /// 最近一次渲染使用的 LOD 档位（诊断/测试）。
    #[must_use]
    pub fn last_lod_mode(&self) -> Option<WaterfallLodMode> {
        self.last_mode
    }

    /// 推进/重绘一帧；返回 `true` 表示输出像素发生变化，调用方应重新上传纹理。
    ///
    /// `lod` 为 `None` 时退化为 Exact（Host 负责在需要 LOD 且尚未构建时暂缓调用）。
    pub fn update(
        &mut self,
        document: &MidiDocument,
        index: &TrackIndex,
        lod: Option<&WaterfallLod>,
        params: &WaterfallParams,
    ) -> bool {
        crate::profiling::tracy_span!("cpu_onion.waterfall.update");
        if !params.zoom_x.is_finite() || params.zoom_x <= 0.0 {
            return false;
        }
        let key = FrameKey::from_params(params);
        let width = key.width;
        let height = key.height;
        let mut full = self.last_frame_key != Some(key)
            || self.last_mode.is_none()
            || self.last_scroll_px.is_none();
        let mut layout_rebuilt = false;
        let layout_key = (width, height, key.key_count);
        if self.layout_key != Some(layout_key) {
            self.layout = Some(KeyLayout::new(width, height, key.key_count));
            self.layout_key = Some(layout_key);
            layout_rebuilt = true;
            full = true;
        }
        if self.width != width || self.height != height {
            self.width = width;
            self.height = height;
            let len = (width as usize).saturating_mul(height as usize);
            self.frame = vec![0; len];
            self.output = CpuFrame::new(width, height);
            full = true;
        }
        if self.output.width != width
            || self.output.height != height
            || self.output.pixels.len() != (width as usize).saturating_mul(height as usize) * 4
        {
            self.output = CpuFrame::new(width, height);
            full = true;
        }
        let track_count = document.track_count();
        let style_key = (track_count, key.palette_idx, key.current_track);
        if self.style_key != Some(style_key) {
            self.style.rebuild(track_count, key.current_track);
            self.style_key = Some(style_key);
            full = true;
        }
        if layout_rebuilt {
            self.last_mode = None;
        }
        // 布局从 self 中临时取出：避免与 `&mut self` 方法的借用冲突；函数末尾恢复。
        let Some(layout) = self.layout.take() else {
            return false;
        };
        let width = self.width;
        let height = self.height;
        let target_scroll = params.scroll_x.max(0.0).round() as i64;
        let frame_scroll = target_scroll as f32;
        let mode = crate::profiling::tracy_zone!("cpu_onion.waterfall.select_mode", {
            let visible_range =
                layout.tick_range_for_rows(0, layout.note_rows(), params.zoom_x, frame_scroll);
            match lod {
                Some(lod) => lod.select_mode(index, params.zoom_x, visible_range, key.key_count),
                None => WaterfallLodMode::Exact,
            }
        });
        if self.last_mode != Some(mode) {
            full = true;
        }
        crate::profiling::tracy_plot!(
            "cpu_onion.waterfall.lod_mode",
            match mode {
                WaterfallLodMode::Exact => 0.0,
                WaterfallLodMode::Coverage { .. } => 1.0,
                WaterfallLodMode::Overview { .. } => 2.0,
            }
        );

        let input = FullDrawInput {
            document,
            index,
            lod,
            params,
            layout: &layout,
            mode,
            target_scroll,
        };
        let changed = if full {
            self.render_full(input);
            true
        } else {
            self.advance_rows(input)
        };

        self.layout = Some(layout);
        if changed {
            crate::compose::write_output(
                &self.frame,
                width as usize,
                height as usize,
                &mut self.output,
                0,
                width,
                self.simd,
            );
        }
        changed
    }

    /// 整帧重绘（按档位选择 Exact / 覆盖 / 热力图），然后叠键盘与活跃键。
    fn render_full(&mut self, input: FullDrawInput<'_>) {
        crate::profiling::tracy_span!("cpu_onion.waterfall.render_full");
        let FullDrawInput {
            document,
            index,
            lod,
            params,
            layout,
            mode,
            target_scroll,
        } = input;
        let frame_scroll = target_scroll as f32;
        // 覆盖/热力档按列铺满整行（白键列先铺满全宽）并把无效 tick 行清零，
        // 整帧零填充只有 Exact 逐音符光栅需要（省约 7.5MB/次写入）。
        if matches!(mode, WaterfallLodMode::Exact) {
            crate::profiling::tracy_zone!("cpu_onion.waterfall.full.clear", {
                self.frame.fill(0);
            });
        }
        let note_rows = layout.note_rows().min(layout.height());
        crate::profiling::tracy_zone!("cpu_onion.waterfall.draw_note_rows", {
            self.draw_note_rows(RowDrawInput {
                document,
                index,
                lod,
                layout,
                params,
                mode,
                frame_scroll,
                row_min: 0,
                row_max: note_rows,
            });
        });
        let tk = frame_scroll / params.zoom_x;
        compute_active_tracks(
            document,
            index,
            tk,
            params.key_count.max(1),
            &mut self.active_scratch,
            &mut self.active_keys,
        );
        draw_keyboard(
            &mut self.frame,
            layout,
            &self.style,
            &self.active_keys,
            self.simd,
        );
        self.last_frame_key = Some(FrameKey::from_params(params));
        self.last_mode = Some(mode);
        self.last_scroll_px = Some(target_scroll);
        crate::profiling::tracy_plot!("cpu_onion.waterfall.full_redraw", 1.0);
        crate::profiling::tracy_plot!("cpu_onion.waterfall.dy", 0.0);
        crate::profiling::tracy_plot!("cpu_onion.waterfall.rows_drawn", note_rows as f64);
    }

    /// 绘制行带 `[row_min, row_max)`（Exact / 覆盖 / 热力图共用入口）。
    fn draw_note_rows(&mut self, input: RowDrawInput<'_>) {
        match input.mode {
            WaterfallLodMode::Exact => {
                render_exact_rows(ExactRenderCtx {
                    frame: &mut self.frame,
                    layout: input.layout,
                    document: input.document,
                    index: input.index,
                    style: &self.style,
                    zoom_x: input.params.zoom_x,
                    scroll_x: input.frame_scroll,
                    row_min: input.row_min,
                    row_max: input.row_max,
                    simd: self.simd,
                });
            }
            WaterfallLodMode::Coverage { level } => {
                if let Some(lod) = input.lod {
                    let mut ctx = LodRenderCtx {
                        frame: &mut self.frame,
                        layout: input.layout,
                        lod,
                        style: &self.style,
                        zoom_x: input.params.zoom_x,
                        scroll_x: input.frame_scroll,
                        row_min: input.row_min,
                        row_max: input.row_max,
                        simd: self.simd,
                    };
                    lod_render::render_coverage(&mut ctx, level);
                }
            }
            WaterfallLodMode::Overview { level } => {
                if let Some(lod) = input.lod {
                    let mut ctx = LodRenderCtx {
                        frame: &mut self.frame,
                        layout: input.layout,
                        lod,
                        style: &self.style,
                        zoom_x: input.params.zoom_x,
                        scroll_x: input.frame_scroll,
                        row_min: input.row_min,
                        row_max: input.row_max,
                        simd: self.simd,
                    };
                    lod_render::render_overview(&mut ctx, level);
                }
            }
        }
    }

    /// 稳态：竖直平移已有 note 区 + 顶部窄条重绘；保留键盘行。
    ///
    /// Exact 与 LOD 档位同样适用（每行像素只取决于该行 tick，整像素滚动平移成立）；
    /// 反向滚动 / 跨屏跳变退回整帧。
    fn advance_rows(&mut self, input: FullDrawInput<'_>) -> bool {
        let FullDrawInput {
            document,
            index,
            lod,
            params,
            layout,
            mode,
            target_scroll,
        } = input;
        let Some(prev_scroll) = self.last_scroll_px else {
            return false;
        };
        let dy = target_scroll - prev_scroll;
        if dy == 0 {
            return false;
        }
        let note_rows = layout.note_rows().min(layout.height());
        if dy < 0 || dy >= i64::from(note_rows) {
            self.render_full(FullDrawInput {
                document,
                index,
                lod,
                params,
                layout,
                mode,
                target_scroll,
            });
            return true;
        }
        crate::profiling::tracy_span!("cpu_onion.waterfall.advance_rows");
        let dy_px = dy as u32;
        crate::profiling::tracy_zone!("cpu_onion.waterfall.shift_rows", {
            shift_note_rows(&mut self.frame, layout, dy_px);
            // 覆盖/热力档会整行重写顶部行（无效 tick 行自行清零），只有 Exact 需要显式清屏。
            if matches!(mode, WaterfallLodMode::Exact) {
                clear_rows(&mut self.frame, layout, 0, dy_px);
            }
        });
        let frame_scroll = target_scroll as f32;
        crate::profiling::tracy_zone!("cpu_onion.waterfall.draw_note_rows", {
            self.draw_note_rows(RowDrawInput {
                document,
                index,
                lod,
                layout,
                params,
                mode,
                frame_scroll,
                row_min: 0,
                row_max: dy_px,
            });
        });
        let tk = frame_scroll / params.zoom_x;
        let mut next_active = [NO_TRACK; 256];
        let mut scratch = std::mem::take(&mut self.active_scratch);
        compute_active_tracks(
            document,
            index,
            tk,
            params.key_count.max(1),
            &mut scratch,
            &mut next_active,
        );
        self.active_scratch = scratch;
        let keyboard_redrawn = next_active != self.active_keys;
        if keyboard_redrawn {
            self.active_keys = next_active;
            draw_keyboard(
                &mut self.frame,
                layout,
                &self.style,
                &self.active_keys,
                self.simd,
            );
        }
        self.last_scroll_px = Some(target_scroll);
        self.last_frame_key = Some(FrameKey::from_params(params));
        self.last_mode = Some(mode);
        crate::profiling::tracy_plot!("cpu_onion.waterfall.full_redraw", 0.0);
        crate::profiling::tracy_plot!("cpu_onion.waterfall.dy", dy as f64);
        crate::profiling::tracy_plot!("cpu_onion.waterfall.rows_drawn", dy_px as f64);
        crate::profiling::tracy_plot!(
            "cpu_onion.waterfall.keyboard_redraw",
            if keyboard_redrawn { 1.0 } else { 0.0 }
        );
        true
    }
}

impl std::fmt::Debug for CpuWaterfallRenderer {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("CpuWaterfallRenderer")
            .field("width", &self.width)
            .field("height", &self.height)
            .field("last_mode", &self.last_mode)
            .field("last_scroll_px", &self.last_scroll_px)
            .field("simd", &self.simd.name())
            .finish()
    }
}
