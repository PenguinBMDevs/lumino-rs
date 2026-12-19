//! cull 范围裁剪（`set_cull_ranges`）真实 GPU 契约测试。
//!
//! 验证：
//! 1. 候选区间覆盖全部可见实例时，与旧全量 cull **像素逐位一致**、放行计数一致；
//! 2. 多区间 dispatch 与单区间拼接语义一致；
//! 3. 区间外可见实例确实不进 visible list / indirect 计数（裁剪真正生效）；
//! 4. 空区间跳过整趟 cull（0 实例、零覆盖）且不残留上一帧 indirect 计数；
//! 5. 纵向 cull 走同一套区间 shader（转置版同口径）。

use crate::note_renderer::NoteRenderer;
use crate::note_renderer::types::CameraUniform;
use crate::{CullRange, NoteInstance};

use super::support::{
    NOTE_COLOR, color_attachment, covered_pixels, depth_attachment, encode, make_textures,
    read_cull_instance_count, read_pixels,
};

const W: u32 = 320;
const H: u32 = 240;
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

fn camera() -> CameraUniform {
    CameraUniform {
        scroll: [0.0, 0.0],
        zoom: [2.0, 10.0],
        viewport_size: [W as f32, H as f32],
        canvas_offset: [0.0, 0.0],
        canvas_size: [W as f32, H as f32],
        keyboard_width: 0.0,
        ruler_height: 0.0,
        max_key_index: 127.0,
        velocity_color_enabled: 0,
        _padding: [0.0; 2],
    }
}

/// 横向场景：3 个可见音符（索引 0/1/2）+ 1 个视口外（3）+ 1 个零长（4）。
fn horizontal_notes() -> Vec<NoteInstance> {
    vec![
        // 主轨（enc1），key120 → 行 70..80，tick10 可见
        NoteInstance::new(10.0, 120, 40.0, NOTE_COLOR, encode(1, 2)),
        // 主轨，key111 → 行 160..170，tick10 可见
        NoteInstance::new(10.0, 111, 40.0, NOTE_COLOR, encode(1, 2)),
        // 洋葱皮轨（enc2，未静音），key104 → 行 230..240，tick60 可见
        NoteInstance::new(60.0, 104, 40.0, NOTE_COLOR, encode(2, 2)),
        // 视口 tick 右界（160）之外：任何 cull 都不可见
        NoteInstance::new(500.0, 120, 40.0, NOTE_COLOR, encode(1, 2)),
        // length = 0：shader `length > 0` 剔除
        NoteInstance::new(10.0, 104, 0.0, NOTE_COLOR, encode(1, 2)),
    ]
}

/// 纵向场景：x 轴 = key（可见 0..32），y 轴 = tick。
fn vertical_notes() -> Vec<NoteInstance> {
    vec![
        NoteInstance::new(10.0, 5, 40.0, NOTE_COLOR, encode(1, 2)),
        NoteInstance::new(10.0, 10, 40.0, NOTE_COLOR, encode(1, 2)),
        NoteInstance::new(60.0, 20, 40.0, NOTE_COLOR, encode(2, 2)),
        NoteInstance::new(500.0, 10, 40.0, NOTE_COLOR, encode(1, 2)),
    ]
}

/// 渲染一帧并回读 `(像素, indirect.instance_count)`。
fn render_once(
    notes: &[NoteInstance],
    ranges: Option<Vec<CullRange>>,
    vertical: bool,
) -> (Vec<u8>, u32) {
    let (device, queue) = crate::test_gpu::shared_device();
    let mut renderer =
        NoteRenderer::new_onion_skin(&device, &queue, FORMAT, crate::GpuEpoch::INITIAL);
    renderer.set_view_state(&queue, 1, &[], true, (1, u32::MAX));
    renderer.set_cull_ranges(ranges);
    renderer.upload_instances(notes, &device, &queue);

    let label = if vertical {
        "cull_range_vertical"
    } else {
        "cull_range_horizontal"
    };
    let (color, _depth, color_view, depth_view) =
        make_textures(&device, label, "cull_range_depth", W, H, FORMAT);
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("cull_range_encoder"),
    });
    if vertical {
        renderer.prepare_vertical_pass(&mut encoder, camera(), &queue);
    } else {
        renderer.prepare_pass(&mut encoder, camera(), &queue);
    }
    {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("cull_range_pass"),
            color_attachments: &[Some(color_attachment(&color_view))],
            depth_stencil_attachment: Some(depth_attachment(&depth_view)),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        if vertical {
            renderer.draw_vertical(&mut pass, true, None);
        } else {
            renderer.draw(&mut pass, true, None);
        }
    }
    queue.submit(Some(encoder.finish()));
    let count = read_cull_instance_count(&device, &queue, &renderer);
    (read_pixels(&device, &queue, &color, W, H, label), count)
}

#[test]
fn full_covered_range_matches_full_cull_pixels_and_count() {
    let notes = horizontal_notes();
    let (full_pixels, full_count) = render_once(&notes, None, false);
    let (range_pixels, range_count) =
        render_once(&notes, Some(vec![CullRange { start: 0, end: 3 }]), false);
    assert_eq!(full_count, 3, "全量 cull 应放行 3 个可见音符");
    assert_eq!(
        range_count, full_count,
        "区间覆盖全部可见实例时放行数必须一致"
    );
    assert_eq!(
        range_pixels, full_pixels,
        "区间裁剪覆盖全部可见实例时必须与全量 cull 逐像素一致"
    );
}

#[test]
fn multiple_ranges_are_dispatched_and_union_covers_visible() {
    let notes = horizontal_notes();
    let (full_pixels, full_count) = render_once(&notes, None, false);
    // 两个不相邻区间：索引 0 与 1..3，并集 = [0,3) 覆盖全部可见实例。
    let (pixels, count) = render_once(
        &notes,
        Some(vec![
            CullRange { start: 0, end: 1 },
            CullRange { start: 1, end: 3 },
        ]),
        false,
    );
    assert_eq!(count, full_count);
    assert_eq!(pixels, full_pixels);

    // 缺索引 2（洋葱皮音符）→ 放行数少 1、像素出现差异
    let (partial_pixels, partial_count) = render_once(
        &notes,
        Some(vec![
            CullRange { start: 0, end: 1 },
            CullRange { start: 1, end: 2 },
        ]),
        false,
    );
    assert_eq!(partial_count, 2, "区间外实例不得进入可见列表");
    assert_ne!(
        partial_pixels, full_pixels,
        "排除可见实例后画面必须变化（证明推导非空转）"
    );
}

#[test]
fn empty_ranges_skip_all_cull_and_clear_indirect_count() {
    let notes = horizontal_notes();
    let (pixels, count) = render_once(&notes, Some(Vec::new()), false);
    assert_eq!(count, 0, "空区间计划不得放行任何实例");
    assert_eq!(covered_pixels(&pixels), 0, "空区间计划应渲染为空画面");
}

#[test]
fn out_of_bounds_range_is_clipped_safely() {
    let notes = horizontal_notes();
    let (full_pixels, full_count) = render_once(&notes, None, false);
    let (pixels, count) = render_once(
        &notes,
        Some(vec![CullRange {
            start: 0,
            end: 9999,
        }]),
        false,
    );
    assert_eq!(count, full_count);
    assert_eq!(pixels, full_pixels);
}

#[test]
fn vertical_cull_uses_range_shader_equivalently() {
    let notes = vertical_notes();
    let (full_pixels, full_count) = render_once(&notes, None, true);
    let (range_pixels, range_count) =
        render_once(&notes, Some(vec![CullRange { start: 0, end: 3 }]), true);
    assert_eq!(full_count, 3, "纵向全量 cull 应放行 3 个可见音符");
    assert_eq!(range_count, full_count);
    assert_eq!(
        range_pixels, full_pixels,
        "纵向区间 cull 必须与全量逐像素一致"
    );

    let (_, narrowed) = render_once(&notes, Some(vec![CullRange { start: 0, end: 2 }]), true);
    assert_eq!(narrowed, 2, "纵向区间外可见实例同样不得放行");
}
