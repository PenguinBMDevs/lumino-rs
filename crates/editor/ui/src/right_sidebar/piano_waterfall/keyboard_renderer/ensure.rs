use std::sync::Arc;

use wgpu;

use super::KeyboardRenderer;

impl KeyboardRenderer {
    /// 确保离屏纹理尺寸匹配（跨帧复用，仅在尺寸变化时重建）；其视图交给 上一代 shader 图元采样。
    ///
    /// 同时重建同尺寸深度纹理：两趟键层渲染各自清 1.0，音符按 `start_tick / 2^33`
    /// 写深度（见 `shaders::NOTE_SHADER`），每一趟内同起点由轨升序后画覆盖。
    pub(super) fn ensure_targets(&mut self, device: &wgpu::Device, width: u32, height: u32) {
        if self.last_w == width
            && self.last_h == height
            && self.tex.is_some()
            && self.depth_view.is_some()
        {
            return;
        }
        let size = wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        };
        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("piano_waterfall_tex"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            // RENDER_ATTACHMENT：离屏渲染目标；TEXTURE_BINDING：上一代 shader 图元采样合成。
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let tex_view = Arc::new(tex.create_view(&wgpu::TextureViewDescriptor::default()));
        let depth_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("piano_waterfall_depth"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Depth32Float,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let depth_view = depth_tex.create_view(&wgpu::TextureViewDescriptor::default());
        self.tex = Some(tex);
        self.tex_view = Some(tex_view);
        self.depth_tex = Some(depth_tex);
        self.depth_view = Some(depth_view);
        self.last_w = width;
        self.last_h = height;
    }

    /// 确保可见索引缓冲容量不小于音符数（容量只增不减，避免逐帧重建）。
    pub(super) fn ensure_visible_indices(&mut self, device: &wgpu::Device, count: u32) {
        let needed = count.max(1);
        if self.last_count >= needed {
            return;
        }
        let buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("piano_waterfall_visible_indices"),
            size: u64::from(needed) * 4,
            usage: wgpu::BufferUsages::STORAGE,
            mapped_at_creation: false,
        });
        self.buffers.visible_indices = buf;
        self.last_count = needed;
    }
}
