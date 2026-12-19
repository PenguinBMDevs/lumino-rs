//! 走带渲染器测试：cull 区间规划纯逻辑 + 真机 GPU 像素等价。

mod lod;

use super::prepare::plan_cull_dispatches;
use super::types::ArrangementCullDispatch;
use super::{
    ARRANGEMENT_NOTE_HEIGHT, ArrangementNoteUniform, ArrangementRenderer, ArrangementUniform,
};
use crate::{CullRange, NoteInstance};

const W: u32 = 320;
const H: u32 = 240;
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
const NOTE_COLOR: [f32; 4] = [1.0, 0.2, 0.2, 1.0];
const CLEAR: wgpu::Color = wgpu::Color {
    r: 0.02,
    g: 0.02,
    b: 0.02,
    a: 1.0,
};

fn encode(track_enc: u32, border: u32) -> u32 {
    (track_enc << 16) | border
}

fn full_dispatch(instance_count: u32) -> Vec<ArrangementCullDispatch> {
    let mut out = Vec::new();
    plan_cull_dispatches(
        &mut out,
        None,
        instance_count,
        super::MAX_CULL_RANGE_SLOTS,
        0,
    );
    out
}

#[test]
fn plan_dispatches_none_and_empty_cases() {
    let full = full_dispatch(1000);
    assert_eq!(
        full,
        vec![ArrangementCullDispatch {
            start: 0,
            len: 1000,
            slot: 0,
            dispatch_cols: 4
        }],
        "无计划 = 单次全量 dispatch（覆盖整个缓冲）"
    );

    let mut out = Vec::new();
    plan_cull_dispatches(&mut out, Some(&[]), 1000, super::MAX_CULL_RANGE_SLOTS, 0);
    assert!(out.is_empty(), "空区间列表 = 本帧不扫描任何实例");

    plan_cull_dispatches(&mut out, None, 0, super::MAX_CULL_RANGE_SLOTS, 0);
    assert!(out.is_empty(), "0 实例不得产生 dispatch");
}

#[test]
fn plan_dispatches_clips_ranges_and_assigns_slots() {
    let ranges = [
        CullRange { start: 0, end: 10 },
        CullRange {
            start: 95,
            end: 130,
        },
        CullRange {
            start: 200,
            end: 260,
        },
        CullRange {
            start: 300,
            end: 400,
        },
        CullRange {
            start: 150,
            end: 120,
        },
    ];
    let mut out = Vec::new();
    plan_cull_dispatches(&mut out, Some(&ranges), 100, super::MAX_CULL_RANGE_SLOTS, 0);
    assert_eq!(
        out,
        vec![
            ArrangementCullDispatch {
                start: 0,
                len: 10,
                slot: 0,
                dispatch_cols: 1
            },
            ArrangementCullDispatch {
                start: 95,
                len: 5,
                slot: 1,
                dispatch_cols: 1
            },
        ],
        "越界区间裁剪到实例总数、空区间丢弃、槽位按有效区间连续编号"
    );
}

#[test]
fn plan_dispatches_coalesces_nearby_ranges_within_gap_budget() {
    let ranges = [
        CullRange { start: 0, end: 10 },
        CullRange { start: 50, end: 60 },
        CullRange {
            start: 200,
            end: 260,
        },
    ];
    let mut out = Vec::new();
    plan_cull_dispatches(
        &mut out,
        Some(&ranges),
        300,
        super::MAX_CULL_RANGE_SLOTS,
        100,
    );
    assert_eq!(
        out,
        vec![
            ArrangementCullDispatch {
                start: 0,
                len: 60,
                slot: 0,
                dispatch_cols: 1
            },
            ArrangementCullDispatch {
                start: 200,
                len: 60,
                slot: 1,
                dispatch_cols: 1
            },
        ],
        "间隙 ≤ coalesce_gap 的相邻区间必须合并为一次 dispatch（扫描超集）"
    );
}

#[test]
fn plan_dispatches_splits_2d_dispatch_columns_and_falls_back_on_overflow() {
    // 单区间 > 65535 个 workgroup：dispatch_cols 封顶 65535（y 行由 run_cull 计算）。
    let large_len = 65535 * 256 + 1;
    let ranges = [CullRange {
        start: 0,
        end: large_len,
    }];
    let mut out = Vec::new();
    plan_cull_dispatches(
        &mut out,
        Some(&ranges),
        large_len + 10,
        super::MAX_CULL_RANGE_SLOTS,
        0,
    );
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].dispatch_cols, super::MAX_DISPATCH_X);
    assert_eq!(out[0].len, large_len);

    // 有效区间数超过槽位上限（且间隙 > 0 不合并）→ 整帧回退全量（不得截断丢区间）。
    let ranges = [
        CullRange { start: 0, end: 2 },
        CullRange { start: 10, end: 12 },
        CullRange { start: 20, end: 22 },
    ];
    plan_cull_dispatches(&mut out, Some(&ranges), 30, 2, 0);
    assert_eq!(
        out,
        vec![ArrangementCullDispatch {
            start: 0,
            len: 30,
            slot: 0,
            dispatch_cols: 1
        }],
        "超槽位必须保留正确性：回退全量单区间"
    );
}

/// 走带测试场景：4 条文档轨 ↔ 泳道 [0,1,2,8]；6 个实例中仅索引 0/1/2 可见。
fn arrangement_notes() -> Vec<NoteInstance> {
    vec![
        // 泳道 0：tick 10，key 60 → 屏幕 (20+10*2, 6) 附近可见
        NoteInstance::new(10.0, 60, 40.0, NOTE_COLOR, encode(1, 2)),
        // 泳道 1：tick 20，key 70
        NoteInstance::new(20.0, 70, 40.0, NOTE_COLOR, encode(2, 2)),
        // 泳道 2：tick 30，key 80
        NoteInstance::new(30.0, 80, 40.0, NOTE_COLOR, encode(3, 2)),
        // 横向视口外：tick 500
        NoteInstance::new(500.0, 60, 40.0, NOTE_COLOR, encode(1, 2)),
        // 纵向视口外：文档轨 3 映射到泳道 8
        NoteInstance::new(10.0, 60, 40.0, NOTE_COLOR, encode(4, 2)),
        // 零长度：cull `length > 0` 剔除
        NoteInstance::new(10.0, 60, 0.0, NOTE_COLOR, encode(1, 2)),
    ]
}

fn note_uniform() -> ArrangementNoteUniform {
    ArrangementNoteUniform {
        scroll: [0.0, 0.0],
        zoom: [2.0, 1.0],
        viewport_size: [W as f32, H as f32],
        canvas_offset: [0.0, 0.0],
        lane_height: 48.0,
        note_height: ARRANGEMENT_NOTE_HEIGHT,
        _pad: [0.0, 0.0],
    }
}

fn read_u32(device: &wgpu::Device, queue: &wgpu::Queue, buffer: &wgpu::Buffer, offset: u64) -> u32 {
    let staging = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("arrangement_test_readback"),
        size: 4,
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("arrangement_test_readback_copy"),
    });
    encoder.copy_buffer_to_buffer(buffer, offset, &staging, 0, 4);
    queue.submit(Some(encoder.finish()));
    let slice = staging.slice(..);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |result| {
        let _ = tx.send(result);
    });
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    loop {
        let _ = device.poll(wgpu::PollType::Poll);
        match rx.try_recv() {
            Ok(Ok(())) => break,
            Ok(Err(e)) => panic!("回读 map 失败: {e:?}"),
            Err(std::sync::mpsc::TryRecvError::Empty) => {
                assert!(std::time::Instant::now() < deadline, "回读 30s 未就绪");
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => panic!("回读回调丢失"),
        }
    }
    let value = {
        let data = slice.get_mapped_range().expect("映射范围应有效");
        u32::from_le_bytes([data[0], data[1], data[2], data[3]])
    };
    staging.unmap();
    value
}

fn read_pixels(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    texture: &wgpu::Texture,
    label: &str,
) -> Vec<u8> {
    let bytes_per_row = W * 4;
    let staging = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size: (bytes_per_row * H) as u64,
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("arrangement_test_pixels_copy"),
    });
    encoder.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &staging,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(bytes_per_row),
                rows_per_image: Some(H),
            },
        },
        wgpu::Extent3d {
            width: W,
            height: H,
            depth_or_array_layers: 1,
        },
    );
    queue.submit(Some(encoder.finish()));
    let slice = staging.slice(..);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |result| {
        let _ = tx.send(result);
    });
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    loop {
        let _ = device.poll(wgpu::PollType::Poll);
        match rx.try_recv() {
            Ok(Ok(())) => break,
            Ok(Err(e)) => panic!("像素回读失败: {e:?}"),
            Err(std::sync::mpsc::TryRecvError::Empty) => {
                assert!(std::time::Instant::now() < deadline, "像素回读 30s 未就绪");
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => panic!("像素回读回调丢失"),
        }
    }
    let data = slice.get_mapped_range().expect("映射范围应有效").to_vec();
    staging.unmap();
    data
}

fn covered_pixels(pixels: &[u8]) -> usize {
    pixels
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|px| px[0] > 8 || px[1] > 8 || px[2] > 8)
        .count()
}

/// 渲染一帧走带音符并回读 `(像素, indirect.instance_count)`。
fn render_once(ranges: Option<Vec<CullRange>>) -> (Vec<u8>, u32) {
    let (device, queue) = crate::test_gpu::shared_device();
    let notes = arrangement_notes();
    let source = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("arrangement_test_source"),
        size: (notes.len() * std::mem::size_of::<NoteInstance>()) as u64,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    queue.write_buffer(&source, 0, bytemuck::cast_slice(&notes));
    let lane_index = [0.0_f32, 1.0, 2.0, 8.0];
    let mut renderer = ArrangementRenderer::new(&device, FORMAT);
    renderer.set_cull_ranges(ranges);
    renderer.prepare(
        &device,
        &queue,
        ArrangementUniform::default(),
        &[],
        0,
        &source,
        notes.len() as u32,
        note_uniform(),
        &lane_index,
    );

    let size = wgpu::Extent3d {
        width: W,
        height: H,
        depth_or_array_layers: 1,
    };
    let color = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("arrangement_test_color"),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let depth = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("arrangement_test_depth"),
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
        label: Some("arrangement_test_encoder"),
    });
    renderer.run_cull(&mut encoder);
    {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("arrangement_test_pass"),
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
    let count = read_u32(&device, &queue, renderer.note_indirect_buffer.inner(), 4);
    let pixels = read_pixels(&device, &queue, &color, "arrangement_test_staging");
    (pixels, count)
}

#[test]
fn covered_range_matches_full_cull_pixels_and_count() {
    let (full_pixels, full_count) = render_once(None);
    assert_eq!(full_count, 3, "全量 cull 应放行 3 个可见走带音符");
    assert!(
        covered_pixels(&full_pixels) > 0,
        "反假绿：全量渲染必须有覆盖像素"
    );
    let (range_pixels, range_count) = render_once(Some(vec![CullRange { start: 0, end: 3 }]));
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
fn multiple_ranges_union_matches_full_and_partial_range_changes_pixels() {
    let (full_pixels, full_count) = render_once(None);
    let (pixels, count) = render_once(Some(vec![
        CullRange { start: 0, end: 1 },
        CullRange { start: 1, end: 3 },
    ]));
    assert_eq!(count, full_count);
    assert_eq!(pixels, full_pixels);

    let (partial_pixels, partial_count) = render_once(Some(vec![CullRange { start: 0, end: 2 }]));
    assert_eq!(partial_count, 2, "区间外可见实例（索引 2）不得进入可见列表");
    assert_ne!(
        partial_pixels, full_pixels,
        "排除可见实例后画面必须变化（证明区间裁剪真正生效）"
    );
}

#[test]
fn empty_ranges_skip_all_cull_and_out_of_bounds_are_clipped() {
    let (empty_pixels, empty_count) = render_once(Some(Vec::new()));
    assert_eq!(empty_count, 0, "空区间计划不得放行任何实例");
    assert_eq!(covered_pixels(&empty_pixels), 0, "空区间计划应渲染为空画面");

    let (full_pixels, full_count) = render_once(None);
    let (clipped_pixels, clipped_count) = render_once(Some(vec![CullRange {
        start: 0,
        end: 9999,
    }]));
    assert_eq!(clipped_count, full_count);
    assert_eq!(clipped_pixels, full_pixels, "越界区间应安全裁剪到实例总数");
}
