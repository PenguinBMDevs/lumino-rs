//! 视频导出的运行期状态与命令上下文。
//!
//! 导出读回管线、2D 导出渲染器与两种风格渲染器都收在 [`ExportState`] 内：
//! 预览路径（`PreviewUploadContext` / `PreviewPassContext`）不再被迫携带
//! `export_pipeline: &mut None` 这类占位字段，`FinishVideoExport` 也只需
//! 一个 `release()` 入口。

use std::sync::Arc;

use crate::gpu_resource_tracker::TrackedTexture;
use crate::render_thread::commands::FrameSender;
use crate::render_thread::params::RenderParams;
use crate::render_thread::render_loop::Renderers;
use crate::render_thread::render_loop::runner::context::{RenderContext, RenderThreadChannels};
use crate::{MiditrailRenderer, WaterfallRenderer};

use super::readback::ExportPipeline;
use super::styles::midi_console::MidiconsoleRenderer;

/// 视频导出的运行期状态（渲染线程跨帧复用）。
///
/// 生命周期由一个导出会话界定：`StartVideoExport` 装配，`FinishVideoExport`
/// 调用 [`ExportState::release`] 释放常驻（完成 / 取消双路径）。
#[derive(Default)]
pub(crate) struct ExportState {
    /// GPU→CPU 读回管线（四重缓冲 staging ring）
    pub(crate) pipeline: Option<ExportPipeline>,
    /// 帧数据发送端（渲染线程 → 导出线程）
    pub(crate) frame_tx: Option<FrameSender>,
    /// 无 depth attachment 的 2D 导出渲染器（钢琴卷帘风格）
    pub(crate) renderers: Option<Renderers>,
    /// 瀑布流风格渲染器（导出专用，legacy compute 管线）
    pub(crate) waterfall: Option<WaterfallRenderer>,
    /// MIDITrail 风格渲染器（导出专用，3D 管线）
    pub(crate) miditrail: Option<MiditrailRenderer>,
    /// MidiConsole 终端渲染器（共享 device；网格由导出线程构建后送入）
    pub(crate) midi_console: Option<MidiconsoleRenderer>,
}

impl ExportState {
    /// 拆分借用：2D 导出渲染器与其余导出状态互不重叠。
    ///
    /// 调用方用 `renderers` 作为 `RenderFrameState` 的渲染器来源
    /// （未初始化时回退到主渲染器），用 [`ExportFrameState`] 走读回与风格路径。
    pub(crate) fn split(&mut self) -> (Option<&mut Renderers>, ExportFrameState<'_>) {
        let Self {
            pipeline,
            frame_tx,
            renderers,
            waterfall,
            miditrail,
            midi_console: _,
        } = self;
        (
            renderers.as_mut(),
            ExportFrameState {
                pipeline,
                frame_tx,
                waterfall,
                miditrail,
            },
        )
    }

    /// 释放导出常驻资源（完成 / 取消后由 `FinishVideoExport` 调用）。
    ///
    /// 常驻缓冲与渲染线程同寿命会一直占显存（24M 文档约 700MB+），
    /// 因此两种风格渲染器都要在此显式释放；渲染器实例本身保留，
    /// 下次导出首帧按需重建常驻。
    pub(crate) fn release(&mut self) {
        if let Some(renderer) = self.miditrail.as_mut() {
            renderer.release_export_resources();
        }
        if let Some(renderer) = self.waterfall.as_mut() {
            renderer.release_export_resources();
        }
        self.pipeline = None;
        self.frame_tx = None;
        self.renderers = None;
        // MidiConsole 渲染器随导出结束释放（输出纹理/网格缓冲约 70KB + 图集）
        self.midi_console = None;
    }
}

/// 每帧导出所需的读回管线与风格渲染器引用。
///
/// 与 `RenderFrameState`（预览 / 导出共用的纹理与渲染器状态）分离：
/// 风格模块只从这里取读回通道，不再从共享帧状态里假设字段一定存在。
pub(crate) struct ExportFrameState<'a> {
    pub(crate) pipeline: &'a mut Option<ExportPipeline>,
    pub(crate) frame_tx: &'a mut Option<FrameSender>,
    pub(crate) waterfall: &'a mut Option<WaterfallRenderer>,
    pub(crate) miditrail: &'a mut Option<MiditrailRenderer>,
}

impl ExportFrameState<'_> {
    /// 读回管线与发送端是否都已装配（`StartVideoExport` 已处理）。
    pub(crate) fn is_ready(&self) -> bool {
        self.pipeline.is_some() && self.frame_tx.is_some()
    }
}

/// 视频导出启动阶段上下文。
pub(crate) struct VideoExportSetupContext<'a> {
    /// 不可变 GPU 基础设施
    pub(crate) ctx: &'a RenderContext,
    /// 导出帧宽度
    pub(crate) width: u32,
    /// 导出帧高度
    pub(crate) height: u32,
    /// 视频帧发送通道
    pub(crate) frame_tx: FrameSender,
    /// 像素缓冲回收通道
    pub(crate) recycle_rx: std::sync::mpsc::Receiver<Vec<u8>>,
    /// 导出运行期状态
    pub(crate) export: &'a mut ExportState,
}

/// 视频导出帧渲染上下文。
///
/// 聚合 `render_video_frame_command` 中每帧渲染所需参数；导出状态通过
/// [`ExportState`] 整体传入，预览上下文不再出现导出字段。
pub(crate) struct VideoExportFrameContext<'a> {
    /// 不可变 GPU 基础设施
    pub(crate) ctx: &'a RenderContext,
    /// 跨线程通信通道
    pub(crate) channels: &'a RenderThreadChannels,
    /// 当前帧渲染参数
    pub(crate) params: RenderParams,
    /// 导出运行期状态（读回管线 / 风格渲染器 / 2D 导出渲染器）
    pub(crate) export: &'a mut ExportState,
    /// 主渲染器集合（导出渲染器未装配时回退）
    pub(crate) renderers: &'a mut Renderers,
    /// 当前离屏纹理
    pub(crate) current_texture: &'a mut Option<Arc<TrackedTexture>>,
    /// 当前深度纹理
    pub(crate) depth_texture: &'a mut Option<TrackedTexture>,
    /// 当前深度纹理视图
    pub(crate) depth_texture_view: &'a mut Option<wgpu::TextureView>,
    /// 当前纹理视图
    pub(crate) texture_view: &'a mut Option<wgpu::TextureView>,
    /// 当前纹理尺寸
    pub(crate) current_size: &'a mut (u32, u32),
    /// 上次上传的音符版本
    pub(crate) last_note_version: &'a mut u64,
    /// 贴图瀑布流渲染器（钢琴卷帘导出绘制洋葱皮叠加层）
    pub(crate) texture_waterfall_renderer: &'a mut Option<crate::TextureWaterfallRenderer>,
    /// 贴图瀑布流元数据
    pub(crate) texture_waterfall_meta: &'a mut Option<crate::WaterfallMeta>,
    /// 贴图瀑布流配置
    pub(crate) texture_waterfall_config: &'a mut Option<crate::TextureWaterfallConfig>,
    /// onion 全量流式上传进行中（为真时禁止直绑，必须走上传回退）
    pub(crate) onion_streaming_in_progress: bool,
}
