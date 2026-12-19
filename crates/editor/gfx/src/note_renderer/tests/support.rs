//! `note_renderer` 测试共享夹具：纹理/附件构造与 GPU 像素回读。
//!
//! `direct`（直绘与 cull 路径逐位一致）与 `point`（点图元亚像素覆盖）两组用例
//! 需要完全相同的离屏纹理创建、渲染附件填写与有界回读流程；此前两份代码逐字
//! 重复了这些 helper。这里把画布尺寸、资源标签、纹理格式全部参数化后集中放置，
//! 各调用点仍传入自己原有的标签，GPU 资源语义保持不变。

/// 音符颜色（与清屏色差异极大，便于覆盖判定）
pub(super) const NOTE_COLOR: [f32; 4] = [1.0, 0.2, 0.2, 1.0];

/// 清屏色（深灰，覆盖判定的基准）
pub(super) const CLEAR: wgpu::Color = wgpu::Color {
    r: 0.02,
    g: 0.02,
    b: 0.02,
    a: 1.0,
};

/// 轨道编码（高 16 位）+ 描边像素宽（低 16 位）
pub(super) fn encode(track_enc: u32, border: u32) -> u32 {
    (track_enc << 16) | border
}

/// 创建颜色 + 深度纹理及各自默认视图。
///
/// 颜色纹理带 `COPY_SRC` 以便回读，深度纹理仅作渲染附件；深度格式固定为管线
/// 约定的 `DEPTH_FORMAT`。颜色/深度两个标签都由调用方传入，保证各测试原有的
/// GPU 资源标签不变。
pub(super) fn make_textures(
    device: &wgpu::Device,
    label: &str,
    depth_label: &str,
    width: u32,
    height: u32,
    format: wgpu::TextureFormat,
) -> (
    wgpu::Texture,
    wgpu::Texture,
    wgpu::TextureView,
    wgpu::TextureView,
) {
    let size = wgpu::Extent3d {
        width,
        height,
        depth_or_array_layers: 1,
    };
    let color = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let depth = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(depth_label),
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
    (color, depth, color_view, depth_view)
}

/// 颜色 attachment（清屏色固定；depth attachment 用 `depth_attachment`，由调用点
/// 构造，因为 `RenderPassDescriptor` 的附件切片必须比调用存活）。
pub(super) fn color_attachment(view: &wgpu::TextureView) -> wgpu::RenderPassColorAttachment<'_> {
    wgpu::RenderPassColorAttachment {
        view,
        resolve_target: None,
        ops: wgpu::Operations {
            load: wgpu::LoadOp::Clear(CLEAR),
            store: wgpu::StoreOp::Store,
        },
        depth_slice: None,
    }
}

/// 深度 attachment（清深度为 1.0、写深度，无模板操作）。
pub(super) fn depth_attachment(
    view: &wgpu::TextureView,
) -> wgpu::RenderPassDepthStencilAttachment<'_> {
    wgpu::RenderPassDepthStencilAttachment {
        view,
        depth_ops: Some(wgpu::Operations {
            load: wgpu::LoadOp::Clear(1.0),
            store: wgpu::StoreOp::Store,
        }),
        stencil_ops: None,
    }
}

/// 回读整张 RGBA8 纹理（非阻塞轮询 + 有界等待，禁止无限 poll）。
///
/// `label` 是资源名前缀，staging 缓冲与回读编码器的标签由此派生
/// （`{label}_staging` / `{label}_readback`），与各测试原有标签逐字一致。
pub(super) fn read_pixels(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    texture: &wgpu::Texture,
    width: u32,
    height: u32,
    label: &str,
) -> Vec<u8> {
    let bytes_per_row = width * 4;
    let staging_label = format!("{label}_staging");
    let staging = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(staging_label.as_str()),
        size: (bytes_per_row * height) as u64,
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let readback_label = format!("{label}_readback");
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some(readback_label.as_str()),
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
                rows_per_image: Some(height),
            },
        },
        wgpu::Extent3d {
            width,
            height,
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
            Ok(Err(e)) => panic!("回读 map 失败: {e:?}"),
            Err(std::sync::mpsc::TryRecvError::Empty) => {
                assert!(std::time::Instant::now() < deadline, "回读 30s 未就绪");
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => panic!("回读回调丢失"),
        }
    }
    let data = slice.get_mapped_range().expect("映射范围应有效").to_vec();
    staging.unmap();
    data
}

/// 回读 renderer 的 indirect buffer 槽位 0 的 `instance_count`（cull 真正放行数）。
///
/// 槽位布局 `{ vertex_count, instance_count, first_vertex, first_instance }`
/// ⇒ `instance_count` 位于字节偏移 4。
pub(super) fn read_cull_instance_count(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    renderer: &crate::note_renderer::NoteRenderer,
) -> u32 {
    let staging = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("cull_count_staging"),
        size: 16,
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("cull_count_copy"),
    });
    encoder.copy_buffer_to_buffer(renderer.indirect_buffer.inner(), 0, &staging, 0, 16);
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
            Ok(Err(e)) => panic!("cull 计数回读失败: {e:?}"),
            Err(std::sync::mpsc::TryRecvError::Empty) => {
                assert!(
                    std::time::Instant::now() < deadline,
                    "cull 计数回读 30s 未就绪"
                );
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => panic!("cull 计数回调丢失"),
        }
    }
    let data = slice.get_mapped_range().expect("映射范围应有效").to_vec();
    staging.unmap();
    u32::from_le_bytes([data[4], data[5], data[6], data[7]])
}

/// 被音符覆盖（非清屏色）的像素数
pub(super) fn covered_pixels(pixels: &[u8]) -> usize {
    pixels
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|px| px[0] > 8 || px[1] > 8 || px[2] > 8)
        .count()
}
