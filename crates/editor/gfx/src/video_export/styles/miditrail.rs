//! Miditrail 3D 帧渲染：首帧全量常驻 + 每帧 GPU cull 窗口 → legacy 精确渲染。
//!
//! UI 首帧发送全量 `note_instances`（`collect_all`，一次上传自有常驻）；后续帧只发
//! uniforms，窗口由 cull 内核提取并回读（V×16B），走未经修改的 legacy
//! `render_from_instances`——像素与现状逐位一致（集合等价 harness 保证），
//! 2026-09-05 的 driven 视觉 veto 不触发。渲染侧 CPU 只剩 compact 换算与实例构建
//!（窗口级），UI 侧 collect/sort/pack 归零。
//! cull 不可用时回退所带音符（首帧全量/空帧黑帧 + 错误日志，属防御路径）。
//!
//! 注意：钢琴卷帘共享缓冲（`frame.renderers.note`）此处不碰——3D 管线自有实例缓冲，
//! 往共享缓冲上传是纯死工作（memcpy＋write_buffer＋cull bind group 重建）。

use crate::CullWindow;
use crate::MiditrailRenderer;
use crate::MiditrailUniformGpu;
use crate::miditrail_renderer::miditrail_viewport_span;
use crate::render_thread::params::RenderParams;
use crate::render_thread::render_loop::runner::context::RenderContext;
use crate::video_export::common::{CopyDrainInput, copy_texture_and_drain};
use crate::video_export::context::ExportFrameState;

/// 每帧准备结果：uniform + 几何标签 + cull 窗口。
struct MiditrailFrameSetup {
    uniform: MiditrailUniformGpu,
    geo_label: &'static str,
    window: CullWindow,
}

/// 单条渲染路径的规模与分段耗时统计。
type PathOutcome = (&'static str, usize, u64, u64, u64);

/// Miditrail 3D 帧渲染：使用 3D 渲染管线写入颜色纹理后读回。
pub(in crate::video_export) fn handle_miditrail_frame(
    ctx: &RenderContext,
    params: RenderParams,
    export: &mut ExportFrameState<'_>,
    width: u32,
    height: u32,
) {
    // 3D 管线自有实例缓冲，不经过钢琴共享缓冲（旧 `upload_instances` 是死工作，已删）。
    if export.miditrail.is_none() {
        *export.miditrail = Some(MiditrailRenderer::new(&ctx.device));
    }
    // 不变式：上面 is_none 判断后必然已创建；release 下若异常缺失则跳过本帧而非崩溃
    let renderer = match export.miditrail.as_mut() {
        Some(r) => r,
        None => {
            debug_assert!(false, "miditrail_renderer 应已初始化（is_none 分支已创建）");
            return;
        }
    };

    let MiditrailFrameSetup {
        uniform,
        geo_label,
        window,
    } = prepare_miditrail_frame(ctx, &params, renderer, width, height);

    let t_work = std::time::Instant::now();
    let mut encoder = ctx
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("miditrail_encoder"),
        });

    let (path_label, note_total, count_us, fill_us, tail_us) =
        render_miditrail_path(ctx, &params, renderer, &uniform, window, &mut encoder);
    let work_us = t_work.elapsed().as_micros() as u64;
    // 渲染侧分段打点（首 3 帧 + 每 300 帧）：work 含 cull 两次提交 + 回读/聚合 +
    // 渲染调度；count/fill/tail 三段拆开，下次诊断不再盲人摸象。
    {
        static RENDER_DIAG: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = RENDER_DIAG.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        if n < 3 || n.is_multiple_of(300) {
            tracing::info!(
                "miditrail渲染打点[{n}]: path={path_label} geo={geo_label} work={work_us}us notes={note_total} count={count_us}us fill_readback={fill_us}us tail={tail_us}us"
            );
        }
    }

    let pipeline = match export.pipeline.as_mut() {
        Some(p) => p,
        None => {
            debug_assert!(false, "pipeline 应已初始化（is_ready 已保证）");
            return;
        }
    };
    let tx = match export.frame_tx.as_ref() {
        Some(t) => t,
        None => {
            debug_assert!(false, "frame_tx 应已初始化（is_ready 已保证）");
            return;
        }
    };

    if let Some(tex) = renderer.output_texture() {
        copy_texture_and_drain(CopyDrainInput {
            pipeline,
            tx,
            encoder,
            texture: tex,
            queue: &ctx.queue,
            width,
            height,
            label: "Miditrail",
            key_colors: None,
        });
    } else {
        tracing::warn!("Miditrail 输出纹理未就绪");
        ctx.queue.submit(std::iter::once(encoder.finish()));
    }
}

/// 构建 uniform、播种常驻音符并计算 cull 窗口，全部在计时起点之前完成。
fn prepare_miditrail_frame(
    ctx: &RenderContext,
    params: &RenderParams,
    renderer: &mut MiditrailRenderer,
    width: u32,
    height: u32,
) -> MiditrailFrameSetup {
    let kb_height = ((height as f64) * 0.12).round() as u32;
    let kb_height = kb_height.max(20).min(height / 3);

    // 光晕环动画时间基准：导出参数已按当前 BPM 计算；
    // 0（未知，如默认参数）回退到 120 BPM（ppq × 2）。
    let ticks_per_second = if params.video_export.miditrail_ticks_per_second > 0.0 {
        params.video_export.miditrail_ticks_per_second
    } else {
        params.time_base.ppq.max(1.0) * 2.0
    };

    let uniform = MiditrailUniformGpu {
        tick: params.video_export.miditrail_current_tick,
        ppq: params.time_base.ppq as u32,
        key_count: (params.viewport.max_key_index + 1.0) as u32,
        frame_width: width,
        frame_height: height,
        kb_height,
        _reserved: 0,
        speed: params.video_export.miditrail_speed.max(0.1),
        // param1 为保留字段（shader 未消费）：历史实现透传 waterfall_speed 默认值 1.0
        param1: params.video_export.waterfall_speed.max(0.1),
        param2: 0.0,
        fps: params.video_export.fps.max(1.0),
        z_far_distance: params.video_export.miditrail_z_far.max(0.1),
        view_mode: params.video_export.miditrail_view_mode,
        ticks_per_second,
        _padding1: 0,
    };

    // 常驻：非空帧播种（首帧全量；后续帧为空，跳过零上传）。
    if !params.instances.notes.is_empty() {
        renderer.seed_resident(&ctx.device, &ctx.queue, &params.instances.notes);
    }
    // 3D 音符开关（默认关 = 平面）：只切换音符 draw 的索引缓冲，实例/顺序/管线不动。
    renderer.flat_notes = !params.video_export.miditrail_3d_notes;
    let geo_label = if renderer.flat_notes { "quad" } else { "box" };
    // cull 窗口与 UI 收集同公式（`miditrail_viewport_span` 共享，保证谓词一致）。
    let tick = params.video_export.miditrail_current_tick;
    let key_count = (params.viewport.max_key_index + 1.0).max(1.0) as usize;
    let tick_end = tick.saturating_add(miditrail_viewport_span(
        params.time_base.ppq as u32,
        params.video_export.miditrail_speed,
        params.video_export.miditrail_z_far,
    ));

    let window = CullWindow {
        tick_start: tick,
        tick_end,
        key_count,
    };
    MiditrailFrameSetup {
        uniform,
        geo_label,
        window,
    }
}

/// 出口选择：Normal 先试 driven，Top 与任一步失败回退 legacy 回读路径。
fn render_miditrail_path(
    ctx: &RenderContext,
    params: &RenderParams,
    renderer: &mut MiditrailRenderer,
    uniform: &MiditrailUniformGpu,
    window: CullWindow,
    encoder: &mut wgpu::CommandEncoder,
) -> PathOutcome {
    // 出口选择：Normal 走 driven（零音符回读：COUNT 顺带活跃键聚合 + FILL 直写
    // compact 交 driven 顶点管线直绑）；Top 与任一步失败回退 legacy 回读路径
    //（Top 逐音时间量化仍在 CPU，见 quantize.rs）。失败回退所带音符（首帧全量
    // 已排序，回退正确；空帧黑帧 + 错误日志），属防御路径。
    let driven_outcome = if !uniform.view_mode.is_top() {
        try_driven_render(ctx, renderer, uniform, window, encoder)
    } else {
        None
    };
    match driven_outcome {
        Some(x) => x,
        None => render_legacy_path(ctx, params, renderer, uniform, window, encoder),
    }
}

/// driven 路径：cull 准备成功后直接由 compact 缓冲驱动顶点管线，失败返回 None 让调用方回退。
fn try_driven_render(
    ctx: &RenderContext,
    renderer: &mut MiditrailRenderer,
    uniform: &MiditrailUniformGpu,
    window: CullWindow,
    encoder: &mut wgpu::CommandEncoder,
) -> Option<PathOutcome> {
    match renderer.cull_prepare(
        &ctx.device,
        &ctx.queue,
        window,
        crate::CullActiveParams {
            ticks_per_second: uniform.ticks_per_second,
            fps: uniform.fps,
        },
    ) {
        Ok(prepared) => {
            let compact = renderer.cull_compact_buffer().cloned();
            if let Some(compact) = compact {
                let t_tail = std::time::Instant::now();
                renderer.render_gpu_driven_from_compact(
                    &ctx.device,
                    &ctx.queue,
                    encoder,
                    uniform,
                    &compact,
                    prepared.total,
                    &prepared.active,
                );
                let tail_us = t_tail.elapsed().as_micros() as u64;
                Some((
                    "cull-driven",
                    prepared.total,
                    prepared.timing.count_us,
                    prepared.timing.fill_readback_us,
                    tail_us,
                ))
            } else {
                tracing::error!("Miditrail driven 缺 compact 缓冲，回退 legacy 回读路径");
                None
            }
        }
        Err(e) => {
            tracing::error!("Miditrail cull_prepare 失败，回退 legacy 回读路径: {e}");
            None
        }
    }
}

/// legacy 路径：cull 回读窗口后直绘；cull 失败时回退到本帧所带音符。
fn render_legacy_path(
    ctx: &RenderContext,
    params: &RenderParams,
    renderer: &mut MiditrailRenderer,
    uniform: &MiditrailUniformGpu,
    window: CullWindow,
    encoder: &mut wgpu::CommandEncoder,
) -> PathOutcome {
    match renderer.cull_window(&ctx.device, &ctx.queue, window) {
        Ok((window, timing)) => {
            let n = window.len();
            let t_tail = std::time::Instant::now();
            renderer.render_from_instances(&ctx.device, &ctx.queue, encoder, uniform, &window);
            let tail_us = t_tail.elapsed().as_micros() as u64;
            renderer.restore_window(window);
            (
                "cull-legacy",
                n,
                timing.count_us,
                timing.fill_readback_us,
                tail_us,
            )
        }
        Err(e) => {
            tracing::error!("Miditrail cull 失败，回退所带音符: {e}");
            let n = params.instances.notes.len();
            let t_tail = std::time::Instant::now();
            renderer.render_from_instances(
                &ctx.device,
                &ctx.queue,
                encoder,
                uniform,
                &params.instances.notes,
            );
            let tail_us = t_tail.elapsed().as_micros() as u64;
            ("legacy-fallback", n, 0, 0, tail_us)
        }
    }
}
