//! 视频导出命令入口与风格分发。
//!
//! 只做三件事：装配读回管线 / 推进 inflight 读回 / 按 `RenderParams` 的风格
//! 标志把一帧交给 `styles/*`。具体绘制路径不在这里，避免入口文件再长回
//! 「入口 + 钢琴卷帘内联 + 公共收尾」三合一。

use crate::midiconsole_renderer::{CellGpu, MidiconsoleRenderer};
use crate::render_thread::commands::VideoFrameMessage;
use crate::render_thread::params::{RenderParams, VideoExportStyle};
use crate::render_thread::render_loop::Renderers;
use crate::render_thread::render_loop::runner::context::{RenderContext, RenderFrameState};

use super::common::{CopyDrainInput, copy_texture_and_drain};
use super::context::{
    ExportFrameState, ExportState, VideoExportFrameContext, VideoExportSetupContext,
};
use super::readback::ExportPipeline;
use super::styles;

/// 启动视频导出：初始化 GPU→CPU 读回管线与专用 2D 渲染器。
pub(crate) fn start_video_export(context: VideoExportSetupContext<'_>) {
    tracing::info!(
        "视频导出开始: {}x{}, 初始化 GPU→CPU 读回管线",
        context.width,
        context.height
    );
    let mut pipeline = ExportPipeline::new(
        &context.ctx.device,
        context.width,
        context.height,
        context.ctx.epoch,
    );
    pipeline.set_recycle_receiver(context.recycle_rx);
    context.export.pipeline = Some(pipeline);
    context.export.frame_tx = Some(context.frame_tx);
    // 创建无 depth attachment 的视频导出专用渲染器
    context.export.renderers = Some(Renderers::new_for_video_export(
        &context.ctx.device,
        &context.ctx.queue,
        context.ctx.texture_format,
        context.ctx.epoch,
    ));
}

/// 推进视频导出 inflight 帧读回。
///
/// 即使没有新的 `RenderVideoFrame` 命令，也需要 `try_read` 已就绪的帧数据并发回 Runner，
/// 否则 inflight 满后 Runner 阻塞在 `frame_rx.recv()`，渲染线程也不再调用 `try_read`，形成死锁。
pub(crate) fn advance_export_inflight(export: &mut ExportState) {
    let (Some(pipeline), Some(tx)) = (export.pipeline.as_mut(), export.frame_tx.as_ref()) else {
        return;
    };
    while let Some((data, key_colors)) = pipeline.try_read() {
        if tx.0.send(VideoFrameMessage { data, key_colors }).is_err() {
            tracing::warn!("视频帧发送失败：Runner 通道已关闭");
            break;
        }
    }
}

/// MidiConsole 单帧渲染输入（参数结构体：网格缓冲、归还通道与帧几何）。
pub(crate) struct RenderMidiConsoleInput<'a> {
    /// 渲染上下文（device/queue）。
    pub(crate) ctx: &'a RenderContext,
    /// 视频导出运行期状态。
    pub(crate) export: &'a mut ExportState,
    /// 字符网格（148×40，顺序 row-major）。
    pub(crate) cells: Vec<CellGpu>,
    /// 网格缓冲归还通道（渲染线程 → 导出线程对象池）。
    pub(crate) cells_recycle_tx: std::sync::mpsc::Sender<Vec<CellGpu>>,
    /// 当前 tick（CRT 高亮带位置）。
    pub(crate) tick: u32,
    /// 输出帧宽度。
    pub(crate) width: u32,
    /// 输出帧高度。
    pub(crate) height: u32,
}

/// 渲染一帧 MidiConsole 终端网格：共享 device 着色 → 统一 ExportPipeline 读回。
///
/// 网格由导出线程构建（CPU 状态机），渲染线程只负责 GPU 字形/CRT 与读回；
/// 与另外三个 GPU 风格共用同一套四槽异步管线，不再自建 device。网格内容上传
/// （`render_submit`）后经 `cells_recycle_tx` 将缓冲归还导出线程复用，所有
/// 返回路径均归还网格缓冲。
pub(crate) fn render_midi_console_frame(input: RenderMidiConsoleInput<'_>) {
    let RenderMidiConsoleInput {
        ctx,
        export,
        cells,
        cells_recycle_tx,
        tick,
        width,
        height,
    } = input;

    let (Some(pipeline), Some(tx)) = (export.pipeline.as_mut(), export.frame_tx.as_ref()) else {
        tracing::warn!("RenderMidiConsoleFrame 收到但导出管线未初始化，忽略");
        let _ = cells_recycle_tx.send(cells);
        return;
    };

    // 与 RenderVideoFrame 同一条 TDR 防护：device 已丢失时不再提交死设备。
    if crate::device_status::device_lost() {
        tracing::warn!("RenderMidiConsoleFrame：device 已丢失（TDR），跳过本帧");
        let _ = tx.0.send(VideoFrameMessage {
            data: Vec::new(),
            key_colors: None,
        });
        let _ = cells_recycle_tx.send(cells);
        return;
    }

    // 尺寸变化才重建；导出期间尺寸通常不变。
    let need_rebuild = export
        .midi_console
        .as_ref()
        .is_none_or(|renderer| renderer.frame_size() != (width, height));
    if need_rebuild {
        export.midi_console = Some(MidiconsoleRenderer::new(
            &ctx.device,
            &ctx.queue,
            width,
            height,
        ));
    }
    let Some(renderer) = export.midi_console.as_mut() else {
        let _ = cells_recycle_tx.send(cells);
        debug_assert!(false, "midi_console 刚被重建，不应为 None");
        return;
    };

    if renderer
        .render_submit(&ctx.device, &ctx.queue, cells.as_slice(), tick)
        .is_none()
    {
        tracing::warn!("MidiConsole 网格数量不符（期望 148×40），本帧跳过");
        // 保持「一命令一帧」的 FIFO：发送空帧让导出线程跳过该帧而不是错位。
        let _ = tx.0.send(VideoFrameMessage {
            data: Vec::new(),
            key_colors: None,
        });
        let _ = cells_recycle_tx.send(cells);
        return;
    }

    // `render_submit` 内部已通过 `queue.write_buffer` 将网格内容同步复制到 GPU
    // 上传缓冲，后续编码与读回不再引用 `cells`，此处立即归还以便导出线程复用。
    let _ = cells_recycle_tx.send(cells);

    let encoder = ctx
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("midi_console_export_copy"),
        });
    copy_texture_and_drain(CopyDrainInput {
        pipeline,
        tx,
        encoder,
        texture: renderer.output_texture(),
        queue: &ctx.queue,
        width,
        height,
        label: "MidiConsole",
        key_colors: None,
    });
}

/// 渲染一帧视频导出：构造每帧状态并交给对应渲染模式。
pub(crate) fn render_video_frame_command(context: VideoExportFrameContext<'_>) {
    let VideoExportFrameContext {
        ctx,
        channels,
        params,
        export,
        renderers,
        current_texture,
        depth_texture,
        depth_texture_view,
        texture_view,
        current_size,
        last_note_version,
        texture_waterfall_renderer,
        texture_waterfall_meta,
        texture_waterfall_config,
        onion_streaming_in_progress,
    } = context;

    // 主缓冲直绑源：onion 流式上传完成后，主 onion 缓冲即全文档权威数据，
    // 钢琴模式直接绑定它，零上传。进行中则为 None，调用方走上传回退路径。
    // 瀑布流索引路径同样需要（全局桶建在常驻缓冲上）；MIDITrail 忽略本字段。
    let want_onion = params.video_export.style != VideoExportStyle::Miditrail;
    let onion_source = if want_onion && !onion_streaming_in_progress {
        Some(renderers.onion_skin.gpu_note_buffer_for_sharing())
    } else {
        None
    };
    // 世代与 onion_source 同快照：先拷贝（u64 Copy），再可变借用渲染器。
    let onion_epoch = renderers.onion_epoch;

    // 导出状态拆分借用：2D 导出渲染器优先，未装配时回退主渲染器。
    let (export_renderers, mut export_frame) = export.split();
    let video_renderers = export_renderers.unwrap_or(&mut *renderers);
    let mut frame = RenderFrameState {
        renderers: video_renderers,
        onion_source,
        // 与 onion_source 同快照的世代计数（全局桶重建判定用）。
        onion_epoch,
        current_texture,
        depth_texture,
        depth_texture_view,
        texture_view,
        current_size,
        last_note_version,
        latest_texture_clone: &channels.latest_texture_clone,
        texture_waterfall_renderer,
        texture_waterfall_meta,
        texture_waterfall_config,
    };
    handle_video_frame(ctx, params, &mut frame, &mut export_frame);
}

/// 单帧导出入口：剖面包裹 + 风格分发。
fn handle_video_frame(
    ctx: &RenderContext,
    params: RenderParams,
    frame: &mut RenderFrameState<'_>,
    export: &mut ExportFrameState<'_>,
) {
    crate::profiling::tracy_zone!("gfx.export.frame", {
        handle_video_frame_inner(ctx, params, frame, export);
    });
    // Tracy 帧视图：导出帧率 = 渲染线程每帧耗时（含等待/读回），编码速度不计入。
    crate::profiling::frame_mark();
}

/// `handle_video_frame` 本体（剖面包裹层只负责 zone + frame mark）。
fn handle_video_frame_inner(
    ctx: &RenderContext,
    params: RenderParams,
    frame: &mut RenderFrameState<'_>,
    export: &mut ExportFrameState<'_>,
) {
    // 提前检查导出管线是否已初始化，避免后续重复判断
    if !export.is_ready() {
        tracing::warn!("RenderVideoFrame 收到但导出管线未初始化，忽略");
        return;
    }

    // REND-019 PR-D（R5-b：TDR 快速放弃）——device 已丢失时不再对死设备提交
    // 导出帧（离屏渲染 / copy / submit / map 均无意义且会毒化映射状态）；
    // 导出由 Runner 侧 cancel 标志以明确错误收场。
    if crate::device_status::device_lost() {
        tracing::warn!("RenderVideoFrame：device 已丢失（TDR），跳过本帧（导出将由 cancel 收场）");
        return;
    }

    let width = params.viewport.size.0.max(1);
    let height = params.viewport.size.1.max(1);

    // 瀑布流 / MIDITrail / 钢琴卷帘三选一（替代原来的双布尔，排除同时为真）
    match params.video_export.style {
        VideoExportStyle::Waterfall => {
            styles::waterfall::handle_waterfall_frame(ctx, params, frame, export, width, height);
        }
        VideoExportStyle::Miditrail => {
            // 3D 管线自有实例缓冲，不读共享帧状态
            styles::miditrail::handle_miditrail_frame(ctx, params, export, width, height);
        }
        VideoExportStyle::PianoRoll => {
            styles::piano_roll::handle_piano_roll_frame(ctx, params, frame, export, width, height);
        }
    }
}
