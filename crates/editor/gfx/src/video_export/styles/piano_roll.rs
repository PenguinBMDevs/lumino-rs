//! 钢琴卷帘导出风格：离屏 2D 渲染 → 键色聚合 → 读回。
//!
//! 这是导出默认风格（`RenderMode::NoteRectangle` 落在 gfx 的卷帘路径）。
//! 与预览共用 `NoteRenderer` / `GridRenderer` 等渲染器，但使用
//! `Renderers::new_for_video_export` 的无 depth 管线；音符数据优先直绑
//! onion 常驻缓冲（零上传），未就绪时首帧上传回退。

use std::sync::Arc;

use crate::gpu_resource_tracker::TrackedTexture;
use crate::render_thread::params::RenderParams;
use crate::render_thread::render_loop::prepare::prepare_renderers;
use crate::render_thread::render_loop::render_pass::execute_render_pass;
use crate::render_thread::render_loop::runner::context::{RenderContext, RenderFrameState};
use crate::render_thread::render_loop::textures::{OffscreenTextureResources, ensure_textures};
use crate::video_export::common::{CopyDrainInput, copy_texture_and_drain};
use crate::video_export::context::ExportFrameState;
use crate::{CullActiveParams, CullWindow};

/// 导出帧收尾阶段入参（替代多个位置参数，保持调用点可读）。
struct VideoFrameOutput {
    width: u32,
    height: u32,
    encoder: wgpu::CommandEncoder,
    texture_arc: Arc<TrackedTexture>,
}

/// 钢琴卷帘单帧：准备纹理/数据源 → 渲染 → 键色与读回。
pub(in crate::video_export) fn handle_piano_roll_frame(
    ctx: &RenderContext,
    params: RenderParams,
    frame: &mut RenderFrameState<'_>,
    export: &mut ExportFrameState<'_>,
    width: u32,
    height: u32,
) {
    // 首帧诊断 tracing：定位音符缺失问题在哪一层
    // 使用静态原子计数器，只输出前 3 帧，避免日志嘈杂
    static DIAG_COUNTER: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let diag_idx = DIAG_COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    if diag_idx < 3 {
        tracing::info!(
            "视频帧诊断[{}]: note_instances={}, viewport={}x{}, scroll=({},{})",
            diag_idx,
            params.instances.notes.len(),
            params.viewport.size.0,
            params.viewport.size.1,
            params.viewport.scroll.0,
            params.viewport.scroll.1,
        );
    }

    // 准备阶段：离屏纹理 + 音符数据源（直绑/回退）→ 编码器与当前纹理
    let Some((mut encoder, texture_arc)) =
        prepare_video_frame(ctx, &params, frame, width, height, diag_idx)
    else {
        return;
    };

    // 渲染阶段：准备渲染器 + 执行渲染通道
    render_video_frame(ctx, &params, frame, &mut encoder);

    // 收尾阶段：键色聚合、背压、copy/submit 与读回
    finish_video_frame(
        ctx,
        &params,
        frame,
        export,
        VideoFrameOutput {
            width,
            height,
            encoder,
            texture_arc,
        },
    );
}

/// 准备离屏纹理与音符数据源，返回编码器与当前帧纹理。
///
/// 纹理未就绪时返回 `None`，主流程据此跳过本帧。
fn prepare_video_frame(
    ctx: &RenderContext,
    params: &RenderParams,
    frame: &mut RenderFrameState<'_>,
    width: u32,
    height: u32,
    diag_idx: u32,
) -> Option<(wgpu::CommandEncoder, Arc<TrackedTexture>)> {
    // 1. 确保离屏纹理已创建（视频导出为纯 2D，禁用 depth）
    let mut tex_resources = OffscreenTextureResources {
        device: &ctx.device,
        texture_format: ctx.texture_format,
        width,
        height,
        current_size: frame.current_size,
        current_texture: frame.current_texture,
        depth_texture: frame.depth_texture,
        depth_texture_view: frame.depth_texture_view,
        texture_view: frame.texture_view,
        latest_texture_clone: frame.latest_texture_clone,
        params,
    };
    ensure_textures(&mut tex_resources, false);

    // 2. 音符数据源（二选一，互斥，优先级：直绑 > 上传回退）：
    //    - 主缓冲就绪且尚未直绑 → 直绑 onion 常驻缓冲，零上传。含首帧竞态后的
    //      late-bind（首帧流式未完成则先回退，完成后切直绑；边框会从计算值变为
    //      1px，一次性）。
    //    - 未就绪 → 仅当导出缓冲全新且本帧带数据时回退上传（首帧全量）。
    //    直绑一旦落定不再切换；回退上传后仍可 late-bind（见上）。
    if !frame.renderers.note.is_external_bound() {
        if let Some((ref onion_buf, onion_count)) = frame.onion_source {
            frame.renderers.note.bind_external_source(
                &ctx.device,
                &ctx.queue,
                onion_buf,
                onion_count as usize,
            );
            // 常驻内容已变：活跃键聚合器下次重建桶（一次性 GPU 基数排序）
            if onion_count > 0 {
                frame.renderers.piano_key_cull.mark_resident_updated();
            }
        } else {
            let export_note_pristine = frame.renderers.note.gpu_instance_count() == 0
                && frame.renderers.note.last_upload_count() == 0;
            if export_note_pristine && !params.instances.notes.is_empty() {
                frame.renderers.note.upload_instances(
                    &params.instances.notes,
                    &ctx.device,
                    &ctx.queue,
                );
                frame.renderers.piano_key_cull.mark_resident_updated();
            }
        }
    }
    log_video_note_source(frame, diag_idx);

    // 3. 检查离屏纹理是否就绪（clone Arc 断开与 frame 的借用链，
    //    使后续 execute_render_pass 可以再借 &mut frame）。
    let texture_opt = frame.current_texture.as_ref().map(Arc::clone);
    let Some(texture_arc) = texture_opt else {
        tracing::warn!("视频帧渲染：离屏纹理未就绪，跳过");
        return None;
    };

    // 4. 创建编码器并执行渲染通道
    let encoder = ctx
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("video_export_render_encoder"),
        });

    Some((encoder, texture_arc))
}

/// 首帧诊断：数据源（直绑/回退/空）＋上传/直绑后的 last_upload_count。
fn log_video_note_source(frame: &RenderFrameState<'_>, diag_idx: u32) {
    // 下次导出若怀疑"仍然上传"，看这三行：bound=直绑零上传，fallback=回退上传。
    if diag_idx < 3 {
        let source = if frame.renderers.note.is_external_bound() {
            "bound"
        } else if frame.onion_source.is_some() {
            "bound-empty"
        } else {
            "fallback"
        };
        tracing::info!(
            "视频帧诊断[{}]: 源={} last_upload_count={}",
            diag_idx,
            source,
            frame.renderers.note.last_upload_count(),
        );
    }
}

/// 执行渲染通道（准备渲染器 → 渲染 pass），调用顺序与主流程一致。
fn render_video_frame(
    ctx: &RenderContext,
    params: &RenderParams,
    frame: &mut RenderFrameState<'_>,
    encoder: &mut wgpu::CommandEncoder,
) {
    // 视频导出始终使用 Lumino卷帘渲染模式：不上传 贴图瀑布流
    let waterfall_visible_coords: Vec<crate::WaterfallTileCoord> = Vec::new();

    crate::profiling::tracy_zone!("gfx.export.prepare", {
        prepare_renderers(frame.renderers, params, &ctx.device, &ctx.queue);
    });

    crate::profiling::tracy_zone!("gfx.export.render_pass", {
        execute_render_pass(encoder, ctx, params, &waterfall_visible_coords, true, frame);
    });
}

/// 键色聚合 → 流水线背压 → copy/submit → 非阻塞读回。
fn finish_video_frame(
    ctx: &RenderContext,
    params: &RenderParams,
    frame: &mut RenderFrameState<'_>,
    export: &mut ExportFrameState<'_>,
    output: VideoFrameOutput,
) {
    let VideoFrameOutput {
        width,
        height,
        encoder,
        texture_arc,
    } = output;

    // 钢琴卷帘键色 GPU 聚合：COUNT 顺带推导 128 键色（1KB 回读），
    // 随帧同槽排队发送，导出线程零 CPU 扫描。
    let current_key_colors = crate::profiling::tracy_zone!("gfx.export.key_colors", {
        collect_piano_key_colors(ctx, params, frame)
    });
    // 可见实例数（钢琴卷帘直绑时 params.instances.notes 为 0，取常驻缓冲计数）
    let visible_notes = params
        .instances
        .notes
        .len()
        .max(frame.renderers.note.gpu_instance_count());
    crate::profiling::tracy_plot!("gfx.visible_notes", visible_notes);

    // 流水线背压、copy/submit 与非阻塞读回由公共收尾统一处理；
    // 键色随当前帧写入 staging 槽，保证乱序流水线不串帧。
    let pipeline = match export.pipeline.as_mut() {
        Some(p) => p,
        None => {
            debug_assert!(
                false,
                "pipeline 应已通过 is_ready 检查完成初始化，不应为 None"
            );
            return;
        }
    };
    let tx = match export.frame_tx.as_ref() {
        Some(t) => t,
        None => {
            debug_assert!(
                false,
                "frame_tx 应已通过 is_ready 检查完成初始化，不应为 None"
            );
            return;
        }
    };
    copy_texture_and_drain(CopyDrainInput {
        pipeline,
        tx,
        encoder,
        texture: texture_arc.inner(),
        queue: &ctx.queue,
        width,
        height,
        label: "钢琴卷帘",
        key_colors: current_key_colors,
    });
}

/// 钢琴卷帘当前帧活跃键色：GPU COUNT 顺带聚合 128 键色（1KB 回读）。
///
/// 返回 `None` 表示无键色可传（空常驻/聚合失败），导出侧按全 0 处理。
fn collect_piano_key_colors(
    ctx: &RenderContext,
    params: &RenderParams,
    frame: &mut RenderFrameState<'_>,
) -> Option<[u8; 1024]> {
    let zoom_x = params.viewport.zoom.0.max(f32::EPSILON);
    let tick = (params.viewport.scroll.0 / zoom_x).max(0.0) as u32;
    // 可见内容区宽度扣除键盘条带（与渲染视口同源；active 谓词只看 tick_start，
    // 此处让 counts/total 也同源，便于将来 FILL 复用同一 CullWindow）。
    let content_width = (params.viewport.size.0 as f32 - params.viewport.keyboard_width).max(1.0);
    let tick_span = (content_width / zoom_x).max(1.0) as u32;
    let key_count = (params.viewport.max_key_index + 1.0).max(1.0) as usize;
    // 直绑 onion 缓冲：注入其内容世代（识别等长原地改写，见 BucketSource::epoch 契约）；
    // 上传回退路径：清除外部世代，回落到内部 seq（上传时 mark_resident_updated）。
    let onion = frame.onion_source.clone();
    let (resident_buf, resident_count) = match onion {
        Some((buf, count)) => {
            frame
                .renderers
                .piano_key_cull
                .set_external_epoch(frame.onion_epoch);
            (buf, count)
        }
        None => {
            frame.renderers.piano_key_cull.clear_external_epoch();
            frame.renderers.note.gpu_note_buffer_for_sharing()
        }
    };
    if resident_count == 0 || key_count == 0 {
        return None;
    }
    let window = CullWindow {
        tick_start: tick,
        tick_end: tick.saturating_add(tick_span),
        key_count,
    };
    // 钢琴卷帘不使用光晕（`[128,256)` 段），仅传合理值避免除零/NaN
    let active_params = CullActiveParams {
        ticks_per_second: params.time_base.ppq.max(1.0) * 2.0,
        fps: params.video_export.fps.max(1.0),
    };
    match frame.renderers.piano_key_cull.extract_count(
        &ctx.device,
        &ctx.queue,
        &resident_buf,
        resident_count as usize,
        window,
        Some(active_params),
    ) {
        Ok(extract) => extract.active.map(|active| active_to_key_colors(&active)),
        Err(e) => {
            tracing::warn!("钢琴卷帘活跃键 GPU 聚合失败，本帧键色回退为空: {e}");
            None
        }
    }
}

/// 活跃键内核输出（`[0,128)` = `0xRRGGBBAA`）→ 128 键 RGBA 字节。
///
/// 与主 crate `composite_keyboard` 期望布局一致：每键 4 字节 RGBA，
/// alpha=0xFF 表示激活（`composite_keyboard` 再乘全局 overlay 透明度）。
fn active_to_key_colors(active: &[u32; crate::KEY_BUCKETS]) -> [u8; 1024] {
    let mut out = [0u8; 1024];
    for (index, &packed) in active.iter().take(128).enumerate() {
        let offset = index * 4;
        out[offset] = ((packed >> 24) & 0xFF) as u8;
        out[offset + 1] = ((packed >> 16) & 0xFF) as u8;
        out[offset + 2] = ((packed >> 8) & 0xFF) as u8;
        out[offset + 3] = (packed & 0xFF) as u8;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_active_to_key_colors_unpacks_rgba() {
        let mut active = [0u32; crate::KEY_BUCKETS];
        // key 60 激活：0xRRGGBBAA = 0x112233FF
        active[60] = 0x1122_33FF;
        let colors = active_to_key_colors(&active);
        assert_eq!(&colors[60 * 4..60 * 4 + 4], &[0x11, 0x22, 0x33, 0xFF]);
    }

    #[test]
    fn test_active_to_key_colors_ignores_aura_half() {
        let mut active = [0u32; crate::KEY_BUCKETS];
        // 光晕段 [128,256) 不应影响键色输出
        active[200] = 0xFFFF_FFFF;
        let colors = active_to_key_colors(&active);
        assert!(colors.iter().all(|&byte| byte == 0));
    }

    #[test]
    fn test_active_to_key_colors_zero_is_transparent() {
        let active = [0u32; crate::KEY_BUCKETS];
        let colors = active_to_key_colors(&active);
        assert_eq!(colors, [0u8; 1024]);
    }
}
