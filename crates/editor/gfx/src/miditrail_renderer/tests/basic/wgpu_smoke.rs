use super::*;

/// 烟雾测试输出边长（32×32，行距 128B 天然对齐）。
const SMOKE_SIZE: u32 = 32;

/// 烟雾测试目标：输出纹理 + 视图 + 行对齐 staging。
struct SmokeTarget {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    staging: wgpu::Buffer,
    bytes_per_row: u32,
}

impl SmokeTarget {
    fn new(device: &wgpu::Device) -> Self {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("basic_test_output"),
            size: wgpu::Extent3d {
                width: SMOKE_SIZE,
                height: SMOKE_SIZE,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let bytes_per_row = (SMOKE_SIZE * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let staging = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("basic_test_staging"),
            contents: &vec![0u8; (bytes_per_row * SMOKE_SIZE) as usize],
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        });
        Self {
            texture,
            view,
            staging,
            bytes_per_row,
        }
    }
}

/// 全屏红三角管线：顶点位置硬编码在着色器内，片元恒红。
fn build_red_triangle_pipeline(device: &wgpu::Device) -> wgpu::RenderPipeline {
    let shader = crate::shader::create_shader_module(
        device,
        "basic_test_shader",
        r#"
            @vertex
            fn vs_main(@builtin(vertex_index) idx: u32) -> @builtin(position) vec4<f32> {
                var pos = array<vec2<f32>, 3>(
                    vec2(-1.0, -1.0),
                    vec2(3.0, -1.0),
                    vec2(-1.0, 3.0),
                );
                return vec4(pos[idx], 0.0, 1.0);
            }
            @fragment
            fn fs_main() -> @location(0) vec4<f32> {
                return vec4(1.0, 0.0, 0.0, 1.0);
            }
        "#,
    );
    crate::pipeline::RenderPipelineBuilder::new(device, "basic_test_pipeline", &shader)
        .opaque_target(wgpu::TextureFormat::Rgba8Unorm)
        .build()
}

/// 渲染一帧并拷贝到 staging（同一 encoder，一次 submit）。
fn render_and_copy(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    target: &SmokeTarget,
    pipeline: &wgpu::RenderPipeline,
) {
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("basic_test_encoder"),
    });
    {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("basic_test_pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &target.view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(pipeline);
        pass.draw(0..3, 0..1);
    }
    encoder.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture: &target.texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &target.staging,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(target.bytes_per_row),
                rows_per_image: Some(SMOKE_SIZE),
            },
        },
        wgpu::Extent3d {
            width: SMOKE_SIZE,
            height: SMOKE_SIZE,
            depth_or_array_layers: 1,
        },
    );
    queue.submit(std::iter::once(encoder.finish()));
}

/// 回读 staging 并统计纯红像素（R=255、G=B=0）。
fn count_red_pixels(device: &wgpu::Device, _queue: &wgpu::Queue, target: &SmokeTarget) -> usize {
    let slice = target.staging.slice(..);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |r| {
        tx.send(r).expect("map_async 回调发送失败");
    });
    // 有界等待（禁止 timeout: None 无限阻塞）：超时由 recv_timeout 明确失败
    let _ = device.poll(wgpu::PollType::Wait {
        submission_index: None,
        timeout: Some(std::time::Duration::from_secs(30)),
    });
    rx.recv_timeout(std::time::Duration::from_secs(30))
        .expect("map_async 回调未收到")
        .expect("map_async 失败");
    let data = slice.get_mapped_range().expect("映射范围应有效");
    let mut red_count = 0usize;
    for row in 0..SMOKE_SIZE {
        let row_start = (row * target.bytes_per_row) as usize;
        for col in 0..SMOKE_SIZE {
            let idx = row_start + col as usize * 4;
            if data[idx] == 255 && data[idx + 1] == 0 && data[idx + 2] == 0 {
                red_count += 1;
            }
        }
    }
    drop(data);
    target.staging.unmap();
    red_count
}

/// 验证 wgpu 设备/提交/读回链路可用（与 Miditrail 无关的烟雾测试）。
#[test]
fn test_wgpu_basic_red_triangle() {
    let (device, queue) = crate::test_gpu::shared_device();

    let target = SmokeTarget::new(&device);
    let pipeline = build_red_triangle_pipeline(&device);
    render_and_copy(&device, &queue, &target, &pipeline);

    let red_count = count_red_pixels(&device, &queue, &target);
    assert!(
        red_count > 100,
        "基础全屏红三角测试失败：红像素数 {red_count}"
    );
}
