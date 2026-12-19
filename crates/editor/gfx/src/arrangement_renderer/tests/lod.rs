//! 走带 LOD GPU 像素/覆盖契约测试。
//!
//! 真机验证：LOD cell-mask 聚合与精确逐音符渲染在像素域一致（对齐几何）、
//! 亚像素音符至少 1px 覆盖（硬约束）、静音/视口外/length≤0 不出现、越界 key 不丢。

use super::super::{
    ARRANGEMENT_NOTE_HEIGHT, ArrangementNoteUniform, ArrangementRenderer, ArrangementUniform,
};
use super::{CLEAR, FORMAT, H, NOTE_COLOR, W, covered_pixels, encode, read_pixels};
use crate::{ArrangementLodPlan, CullRange, NoteInstance};

fn lod_note_uniform(zoom_x: f32) -> ArrangementNoteUniform {
    ArrangementNoteUniform {
        scroll: [0.0, 0.0],
        zoom: [zoom_x, 1.0],
        viewport_size: [W as f32, H as f32],
        canvas_offset: [0.0, 0.0],
        lane_height: 9.6,
        note_height: ARRANGEMENT_NOTE_HEIGHT,
        _pad: [0.0, 0.0],
    }
}

fn packed_lane_color() -> u32 {
    // 与运行期一致：从 NoteInstance 的 key_color 高 24 位取色（r<<16|g<<8|b）
    NoteInstance::new(0.0, 0, 1.0, NOTE_COLOR, encode(1, 2)).key_color >> 8
}

/// 渲染一帧（可切换 LOD / cull 区间），返回 `(全部像素, indirect.instance_count)`。
fn render(
    notes: &[NoteInstance],
    lane_index: &[f32],
    note_uniform: ArrangementNoteUniform,
    ranges: Option<Vec<CullRange>>,
    lod: Option<ArrangementLodPlan>,
) -> (Vec<u8>, u32) {
    let (device, queue) = crate::test_gpu::shared_device();
    let source = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("lod_test_source"),
        size: std::mem::size_of_val(notes) as u64,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    queue.write_buffer(&source, 0, bytemuck::cast_slice(notes));
    let mut renderer = ArrangementRenderer::new(&device, FORMAT);
    renderer.set_cull_ranges(ranges);
    renderer.set_lod_plan(lod);
    renderer.prepare(
        &device,
        &queue,
        ArrangementUniform::default(),
        &[],
        0,
        &source,
        notes.len() as u32,
        note_uniform,
        lane_index,
    );

    let size = wgpu::Extent3d {
        width: W,
        height: H,
        depth_or_array_layers: 1,
    };
    let color = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("lod_test_color"),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let depth = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("lod_test_depth"),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: crate::constants::rendering::DEPTH_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    let color_view = color.create_view(&wgpu::TextureViewDescriptor::default());
    let depth_view = depth.create_view(&wgpu::TextureViewDescriptor::default());
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("lod_test_encoder"),
    });
    renderer.run_note_pass(&mut encoder);
    {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("lod_test_pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &color_view,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(CLEAR),
                    store: wgpu::StoreOp::Store,
                },
                depth_slice: None,
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &depth_view,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(1.0),
                    store: wgpu::StoreOp::Discard,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        renderer.draw(&mut pass);
    }
    queue.submit(Some(encoder.finish()));
    let count = super::read_u32(&device, &queue, renderer.note_indirect_buffer.inner(), 4);
    let pixels = read_pixels(&device, &queue, &color, "lod_test_staging");
    (pixels, count)
}

fn lod_plan(lanes: u32, columns: u32) -> ArrangementLodPlan {
    ArrangementLodPlan {
        first_lane: 0,
        lane_count: lanes,
        columns,
        cell_px: 1.0,
        lane_colors: vec![packed_lane_color(); lanes as usize],
    }
}

fn aligned_scene() -> (Vec<NoteInstance>, Vec<f32>) {
    let notes = vec![
        // 泳道 0（文档轨 0）：x=20..60，key 60
        NoteInstance::new(10.0, 60, 20.0, NOTE_COLOR, encode(1, 2)),
        // 泳道 1（文档轨 1）：x=100..160，key 80
        NoteInstance::new(50.0, 80, 30.0, NOTE_COLOR, encode(2, 2)),
        // 泳道 2（文档轨 2）：x=40..50，key 127
        NoteInstance::new(20.0, 127, 5.0, NOTE_COLOR, encode(3, 2)),
    ];
    (notes, vec![0.0, 1.0, 2.0])
}

fn diff_summary(a: &[u8], b: &[u8]) -> String {
    let (pa, _) = a.as_chunks::<4>();
    let (pb, _) = b.as_chunks::<4>();
    let diff = pa.iter().zip(pb).filter(|(x, y)| x != y).count();
    let covered = |p: &[[u8; 4]]| {
        p.iter()
            .filter(|px| px[0] > 8 || px[1] > 8 || px[2] > 8)
            .count()
    };
    let sample: Vec<(usize, [u8; 4])> = pa
        .iter()
        .zip(pb)
        .enumerate()
        .filter(|(_, (x, y))| x != y)
        .take(3)
        .map(|(i, (_, y))| (i, *y))
        .collect();
    format!(
        "diff_px={diff} covered_a={} covered_b={} first_diffs={sample:?}",
        covered(pa),
        covered(pb)
    )
}

#[test]
fn lod_matches_exact_pixels_for_aligned_scene() {
    let (notes, lane_index) = aligned_scene();
    let ranges = Some(vec![CullRange {
        start: 0,
        end: notes.len() as u32,
    }]);
    let (exact, exact_count) = render(
        &notes,
        &lane_index,
        lod_note_uniform(2.0),
        ranges.clone(),
        None,
    );
    let (lod, _) = render(
        &notes,
        &lane_index,
        lod_note_uniform(2.0),
        ranges,
        Some(lod_plan(3, W)),
    );
    assert_eq!(exact_count, 3, "精确路径应放行 3 个可见音符");
    assert!(covered_pixels(&exact) > 0, "反假绿：精确渲染必须有覆盖像素");
    assert!(
        lod == exact,
        "对齐几何下 LOD cell 掩码必须与精确渲染逐像素一致 ({})",
        diff_summary(&lod, &exact)
    );
}

#[test]
fn lod_keeps_subpixel_note_with_at_least_one_pixel() {
    // zoom_x=0.25 × len=1 → 0.25px，按最小宽度 1px 绘制；x=1.25 分数像素
    let notes = vec![NoteInstance::new(5.0, 64, 1.0, NOTE_COLOR, encode(1, 2))];
    let lane_index = [0.0_f32];
    let ranges = Some(vec![CullRange { start: 0, end: 1 }]);
    let (exact, _) = render(
        &notes,
        &lane_index,
        lod_note_uniform(0.25),
        ranges.clone(),
        None,
    );
    let (lod, _) = render(
        &notes,
        &lane_index,
        lod_note_uniform(0.25),
        ranges,
        Some(lod_plan(1, W)),
    );
    assert!(covered_pixels(&exact) > 0, "精确路径必须画出亚像素音符");
    assert!(
        covered_pixels(&lod) > 0,
        "硬约束：LOD 不得剔除亚像素音符（至少保留 1px 覆盖）"
    );
    assert!(
        lod == exact,
        "亚像素档（分数 x + 1px 最小宽）LOD 覆盖必须与精确渲染一致 ({})",
        diff_summary(&lod, &exact)
    );
}

#[test]
fn lod_excludes_muted_lane_and_offscreen_note() {
    // 文档轨 0 静音（lane_index = MAX）→ 不入 cell；第二条轨道无泳道映射；
    // 第三条在横向视口外。
    let notes = vec![
        NoteInstance::new(10.0, 60, 20.0, NOTE_COLOR, encode(1, 2)),
        NoteInstance::new(10.0, 60, 20.0, NOTE_COLOR, encode(2, 2)),
        NoteInstance::new(500.0, 60, 20.0, NOTE_COLOR, encode(1, 2)),
    ];
    let lane_index = [f32::MAX, f32::MAX];
    let ranges = Some(vec![CullRange { start: 0, end: 3 }]);
    let (lod, _) = render(
        &notes,
        &lane_index,
        lod_note_uniform(2.0),
        ranges,
        Some(lod_plan(1, W)),
    );
    assert_eq!(
        covered_pixels(&lod),
        0,
        "静音轨与视口外音符都不得进入 LOD cell"
    );
}

#[test]
fn invalid_lod_plan_falls_back_to_exact_path() {
    let (notes, lane_index) = aligned_scene();
    let ranges = Some(vec![CullRange {
        start: 0,
        end: notes.len() as u32,
    }]);
    let (exact, exact_count) = render(
        &notes,
        &lane_index,
        lod_note_uniform(2.0),
        ranges.clone(),
        None,
    );
    // 颜色表长度与泳道数不一致 → 渲染器校验失败，必须回落精确路径
    let bad = ArrangementLodPlan {
        first_lane: 0,
        lane_count: 3,
        columns: W,
        cell_px: 1.0,
        lane_colors: vec![packed_lane_color(); 2],
    };
    let (fallback, fallback_count) = render(
        &notes,
        &lane_index,
        lod_note_uniform(2.0),
        ranges,
        Some(bad),
    );
    assert_eq!(fallback_count, exact_count, "回落精确路径放行数必须一致");
    assert!(
        fallback == exact,
        "非法 LOD 计划必须保守回落精确渲染 ({})",
        diff_summary(&fallback, &exact)
    );
}

fn key_boundary_notes() -> Vec<NoteInstance> {
    vec![
        // key 0 位于泳道底部（向下出血 2px）；key 128 位于上界之外（向上溢入 2px）
        NoteInstance::new(10.0, 0, 20.0, NOTE_COLOR, encode(1, 2)),
        NoteInstance::new(10.0, 128, 20.0, NOTE_COLOR, encode(1, 2)),
    ]
}

#[test]
fn lod_matches_exact_for_key_boundaries() {
    let notes = key_boundary_notes();
    let lane_index = [0.0_f32];
    let ranges = Some(vec![CullRange { start: 0, end: 2 }]);
    let (exact, _) = render(
        &notes,
        &lane_index,
        lod_note_uniform(2.0),
        ranges.clone(),
        None,
    );
    let (lod, _) = render(
        &notes,
        &lane_index,
        lod_note_uniform(2.0),
        ranges,
        Some(lod_plan(1, W)),
    );
    assert!(
        lod == exact,
        "key 0/128 边界组合下 LOD 与精确渲染像素一致 ({})",
        diff_summary(&lod, &exact)
    );
}

#[test]
fn lod_respects_cull_range_subset() {
    let notes = key_boundary_notes();
    let lane_index = [0.0_f32];
    let subset = Some(vec![CullRange { start: 0, end: 1 }]);
    let (partial_lod, _) = render(
        &notes,
        &lane_index,
        lod_note_uniform(2.0),
        subset.clone(),
        Some(lod_plan(1, W)),
    );
    let only_key0 = vec![notes[0]];
    let (exact_key0, _) = render(&only_key0, &lane_index, lod_note_uniform(2.0), subset, None);
    assert!(
        partial_lod == exact_key0,
        "区间裁剪排除的 key 128 不得出现在 LOD 画面 ({})",
        diff_summary(&partial_lod, &exact_key0)
    );
}

/// 窄泳道（`zoom_y` 拉满、单泳道仅 9.6px）+ 多泳道的 FS 边界回归。
///
/// 2026-12-19 真机定位：旧 FS 在 `discard` 后继续执行，`hi_i < 0` 时负值转 u32
/// 回绕成 `0xFFFFFFFF`，`for (w = w_start; w <= w_end)` 跑约 43 亿次 → GPU TDR /
/// device lost。该场景必须在 GPU 上正常完成且绘制出覆盖像素。
#[test]
fn lod_narrow_lane_height_multi_lane_terminates_and_draws() {
    let notes = vec![
        NoteInstance::new(10.0, 60, 20.0, NOTE_COLOR, encode(1, 2)),
        NoteInstance::new(50.0, 60, 20.0, NOTE_COLOR, encode(2, 2)),
    ];
    let lane_index = [0.0_f32, 1.0];
    let uniform = ArrangementNoteUniform {
        scroll: [0.0, 0.0],
        zoom: [2.0, 1.0],
        viewport_size: [W as f32, H as f32],
        canvas_offset: [208.0, 130.0],
        lane_height: 9.6,
        note_height: ARRANGEMENT_NOTE_HEIGHT,
        _pad: [0.0, 0.0],
    };
    let ranges = Some(vec![CullRange { start: 0, end: 2 }]);
    let (lod, _) = render(
        &notes,
        &lane_index,
        uniform,
        ranges,
        Some(lod_plan(2, W - 208)),
    );
    assert!(
        covered_pixels(&lod) > 0,
        "窄泳道 LOD 必须完成绘制并保留覆盖像素（不得因 FS 边界循环卡死）"
    );
}
