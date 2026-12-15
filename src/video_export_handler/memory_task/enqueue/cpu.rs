//! CPU 渲染路径：计数器 / 数据曲线 / MidiConsole 绕过 GPU 直接生成 BGRA 帧。
//!
//! 本模块内的「终止」统一用 `bool` 返回（`true` = 终止渲染循环），由入口
//! `render_cpu_frame` 向上传递到 `enqueue_memory_frame`，不再重复入队帧参数。

use lumino_core::tr;

use super::*;

/// CPU 渲染单帧并送入编码通道；返回 `true` 表示应终止渲染循环。
///
/// 计数器/数据曲线/MidiConsole 模式（CPU 端渲染）：绕过 GPU 开销，BGRA 直出。
/// 注：瀑布流走 GPU compute 管线（见 RenderMode::Waterfall 的 GPU 分支），此处无 CPU 分支。
pub(super) fn render_cpu_frame(ctx: &mut MemoryEnqueueCtx, tick: u32) -> bool {
    let frame_len = (ctx.width as usize) * (ctx.height as usize) * 4;
    let is_counter = matches!(&ctx.style.kind, StyleKind::Counter(_));
    // EXP-008 #160：整帧缓冲跨帧复用（写线程编码完成后归还缓冲池）。
    // 数据曲线 / MidiConsole 按旧 `vec![0; len]` 语义清零；计数器保留带外黑底，
    // 由行带清除处理旧文本（首帧 / 新缓冲由 full_clear 整帧清黑一次）。
    let (mut frame_data, first_use) = match ctx.frame_pool {
        Some(pool) => pool.take_frame(frame_len, !is_counter),
        None => (vec![0u8; frame_len], true),
    };
    let failed = crate::profiling::tracy_zone!("app.cpu_render", {
        if is_counter {
            render_note_counter(ctx, tick, &mut frame_data, first_use)
        } else if matches!(&ctx.style.kind, StyleKind::DataCurve(_)) {
            render_data_curve(ctx, tick, &mut frame_data)
        } else if matches!(&ctx.style.kind, StyleKind::MidiConsole(_)) {
            render_midi_console(ctx, tick, &mut frame_data)
        } else {
            send_export_error(
                ctx.progress_tx,
                tr!("导出失败：当前渲染模式不应进入 CPU 渲染分支（内部错误）"),
            );
            true
        }
    });
    if failed {
        return true;
    }

    // 帧数据直接送入编码通道，跳过渲染线程的 GPU 路径（CPU 渲染无键色）
    if ctx
        .frame_tx_waterfall
        .send(VideoFrameMessage {
            data: frame_data,
            key_colors: None,
        })
        .is_err()
    {
        tracing::error!("CPU 渲染帧发送失败：通道已关闭");
        send_export_error(ctx.progress_tx, tr!("导出失败：帧通道通信错误"));
        return true;
    }
    false
}

/// 计数器帧：统计推进 + 文本模板渲染；返回 `true` 表示状态不一致需终止。
fn render_note_counter(
    ctx: &mut MemoryEnqueueCtx,
    tick: u32,
    frame_data: &mut [u8],
    first_use: bool,
) -> bool {
    // 配置与渲染器必须成对出现；任何一侧缺失都是内部状态不一致。
    let (
        StyleKind::Counter(cfg),
        StyleRenderers::Counter {
            stats,
            renderer,
            csv_writer,
        },
    ) = (&ctx.style.kind, &mut *ctx.renderers)
    else {
        send_export_error(
            ctx.progress_tx,
            tr!("导出失败：计数器配置与渲染器不一致（内部错误）"),
        );
        return true;
    };
    let Some(renderer) = renderer.as_mut() else {
        send_export_error(
            ctx.progress_tx,
            tr!("导出失败：计数器模式缺少字体渲染器（内部错误）"),
        );
        return true;
    };
    let out = crate::profiling::tracy_zone!("app.counter_frame", {
        video_export::render_counter_frame(video_export::CounterFrameInput {
            frame: frame_data,
            frame_width: ctx.width,
            frame_height: ctx.height,
            document: ctx.document,
            tick,
            ppq: ctx.ppq,
            fps: ctx.fps_f64 as u32,
            duration_secs: ctx.duration_secs,
            config: cfg,
            stats,
            renderer,
            full_clear: first_use,
        })
    });
    // CSV 行写入（失败仅告警，不中断渲染）
    if let (Some(line), Some(writer)) = (out.csv_line, csv_writer.as_mut()) {
        use std::io::Write;
        if let Err(e) = writeln!(writer, "{line}") {
            tracing::warn!("计数器 CSV 写入失败: {e}");
        }
    }
    // 首帧诊断：确认模板渲染内容（与流式模式诊断风格一致）
    static COUNTER_DIAG: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let diag_idx = COUNTER_DIAG.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    if diag_idx < 3 {
        tracing::info!(
            "计数器模式诊断[{diag_idx}]: tick={tick} stats=({},poly {},nps {}) text=\"{}\"",
            stats.note_count,
            stats.polyphony,
            stats.nps,
            out.text.replace('\n', "\\n"),
        );
    }
    false
}

/// 数据曲线帧：统计推进 → 取指标值 → 环形窗口 → 帧渲染；返回 `true` 表示终止。
fn render_data_curve(ctx: &mut MemoryEnqueueCtx, tick: u32, frame_data: &mut [u8]) -> bool {
    // 配置与渲染器必须成对出现；任何一侧缺失都是内部状态不一致。
    let (StyleKind::DataCurve(cfg), StyleRenderers::DataCurve { stats, renderer }) =
        (&ctx.style.kind, &mut *ctx.renderers)
    else {
        send_export_error(
            ctx.progress_tx,
            tr!("导出失败：数据曲线配置与渲染器不一致（内部错误）"),
        );
        return true;
    };
    let Some(renderer) = renderer.as_mut() else {
        send_export_error(
            ctx.progress_tx,
            tr!("导出失败：数据曲线模式缺少渲染器（内部错误）"),
        );
        return true;
    };
    // 关键：推进统计到当前 tick（与计数器分支一致）。
    // 缺失此调用会导致 NPS/复音数/音符数永远停留在 0 → 曲线为 0 值直线。
    stats.advance(ctx.document, tick, ctx.fps_f64 as u32);
    let value = match cfg.metric {
        lumino_message::events::window::video::DataCurveMetric::Nps => stats.nps as f64,
        lumino_message::events::window::video::DataCurveMetric::Polyphony => stats.polyphony as f64,
        lumino_message::events::window::video::DataCurveMetric::NoteCount => {
            stats.note_count as f64
        }
        lumino_message::events::window::video::DataCurveMetric::Bpm => {
            video_export::current_bpm(&ctx.document.tempo_changes, tick)
        }
    };
    renderer.push_value(value);
    let out = crate::profiling::tracy_zone!("app.data_curve_frame", {
        video_export::render_data_curve_frame(frame_data, ctx.width, ctx.height, renderer, cfg)
    });
    // 首帧诊断：确认指标值与缩放状态
    static DATA_CURVE_DIAG: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let diag_idx = DATA_CURVE_DIAG.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    if diag_idx < 3 {
        tracing::info!(
            "数据曲线模式诊断[{diag_idx}]: tick={tick} value={} zoom=({}, {})",
            out.value,
            out.min,
            out.max,
        );
    }
    false
}

/// MidiConsole 帧：CPU 栅格化直出 BGRA；返回 `true` 表示终止。
///
/// GPU 后端已改走渲染线程 + `ExportPipeline`（`FrameProducer::RenderThreadMidiConsole`），
/// 本函数只服务 CPU 后端；若分类错误地把 GPU 放进这里，降级为 CPU 栅格化。
fn render_midi_console(ctx: &mut MemoryEnqueueCtx, tick: u32, frame_data: &mut [u8]) -> bool {
    let (StyleKind::MidiConsole(cfg), StyleRenderers::MidiConsole(renderer)) =
        (&ctx.style.kind, &mut *ctx.renderers)
    else {
        send_export_error(
            ctx.progress_tx,
            tr!("导出失败：MidiConsole 配置与渲染器不一致（内部错误）"),
        );
        return true;
    };
    if cfg.render_backend == MidiConsoleBackend::Gpu {
        tracing::warn!("MidiConsole GPU 后端误入导出线程 CPU 分支，按 CPU 栅格化继续");
    }
    crate::profiling::tracy_zone!("app.midi_console_frame", {
        video_export::render_midicomsole_frame(video_export::MidiConsoleFrameArgs {
            renderer,
            frame: frame_data,
            frame_width: ctx.width,
            frame_height: ctx.height,
            document: ctx.document,
            tick,
            ppq: ctx.ppq,
            fps: ctx.fps_f64 as u32,
        });
    });
    false
}
