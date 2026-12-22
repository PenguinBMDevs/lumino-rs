//! CPU 洋葱皮叠加层渲染器：`prepare`（纹理 / uniform 上传）+ `draw`（四边形绘制）。

use crate::gpu_resource_tracker::TrackedBuffer;

use super::{
    frame::CpuOnionFrame,
    pipeline::{self, CpuOnionUniform},
    texture::CpuOnionTexture,
    upload::{UploadPlan, UploadState},
};

/// 单个 quad 的顶点数（2 个三角形，顶点由 `vertex_index` 生成）。
const QUAD_VERTICES: u32 = 6;

/// CPU 洋葱皮透明叠加层渲染器。
///
/// 生命周期与 [`crate::Renderers`] 一致；默认不参与任何绘制——只有
/// `RenderParams::onion.frame` 为 `Some` 时渲染线程才会调用
/// [`CpuOnionRenderer::prepare`] / [`CpuOnionRenderer::draw`]。
pub struct CpuOnionRenderer {
    /// 设备句柄：`prepare` 只拿得到 `queue`，尺寸变化重建纹理时仍需 device
    device: wgpu::Device,
    /// 叠加层渲染管线（alpha 混合 + 只读 depth-stencil 状态）
    pipeline: wgpu::RenderPipeline,
    /// bind group layout（uniform + 纹理 + 采样器）
    bind_group_layout: wgpu::BindGroupLayout,
    /// 最近邻采样器（1:1 贴合，不做插值）
    sampler: wgpu::Sampler,
    /// 物理视口 / 物理矩形 uniform
    uniform_buffer: TrackedBuffer,
    /// 上次写入 GPU 的 uniform 内容（相同则跳过写入）
    uniform: Option<CpuOnionUniform>,
    /// 驻留纹理（尺寸变化时重建）
    texture: Option<CpuOnionTexture>,
    /// 上传决策状态（尺寸 + 内容版本）
    upload: UploadState,
    /// 目标物理视口尺寸（由渲染线程在绘制前设置）
    viewport: (u32, u32),
}

impl CpuOnionRenderer {
    /// 创建渲染器：采样器 / bind group layout / 管线 / uniform 缓冲。
    ///
    /// `format` 为主渲染目标格式（sRGB 或线性均可；纹理本身恒为 sRGB）。
    /// 管线携带与 [`crate::constants::rendering::DEPTH_FORMAT`] 匹配的只读
    /// depth-stencil 状态，供带 depth attachment 的 UI 通道使用。
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue, format: wgpu::TextureFormat) -> Self {
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("cpu_onion_sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Nearest,
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            ..Default::default()
        });
        let bind_group_layout = pipeline::create_bind_group_layout(device);
        let pipeline = pipeline::create_pipeline(device, &bind_group_layout, format);
        let uniform_buffer = pipeline::create_uniform_buffer(device);
        // 占位内容：全零 uniform（viewport = 0 时 draw 侧直接跳过，不会被采样）
        queue.write_buffer(
            uniform_buffer.inner(),
            0,
            bytemuck::bytes_of(&CpuOnionUniform::zeroed()),
        );

        Self {
            device: device.clone(),
            pipeline,
            bind_group_layout,
            sampler,
            uniform_buffer,
            uniform: None,
            texture: None,
            upload: UploadState::default(),
            viewport: (0, 0),
        }
    }

    /// 设置目标物理视口尺寸（像素）。
    ///
    /// 渲染线程在绘制前按离屏纹理尺寸设置；`(0, 0)` 时 `draw` 直接跳过。
    pub fn set_viewport(&mut self, width: u32, height: u32) {
        self.viewport = (width, height);
    }

    /// 准备一帧：按 `UploadPlan` 全量或**局部**上传纹理。
    ///
    /// - 帧无效（尺寸为 0 / 像素长度不匹配）→ 不上传、不 panic，`draw` 亦跳过；
    /// - 首次 / 尺寸变化 → 重建纹理并全量上传（脏区无意义）；
    /// - 尺寸与 `version` 都未变化 → 不上传（直接复用驻留纹理）；
    /// - 版本变化、帧带**合法脏区**且与驻留版本**紧邻**（`resident + 1`）→ 只重写
    ///   该子矩形，其余像素保留上一版；
    /// - 版本变化但无脏区 / 脏区不可信 / 版本跳号 → 全量上传。
    ///
    /// 局部写入失败（矩形与像素自相矛盾）时复位上传状态且**不写 uniform**：
    /// 下一帧自动退化为全量重建，本帧 `draw` 因版本不匹配而跳过（不会画旧内容）。
    ///
    /// 注：渲染线程只在 `RenderParams::onion.frame` 为 `Some` 时调用本函数，
    /// 「帧变 `None`」不会经过这里；此时纹理与上传状态原样保留，恢复绘制时靠
    /// `version` 变化（CPU 侧版本严格单调）走全量上传，不会误判复用。
    pub fn prepare(&mut self, queue: &wgpu::Queue, frame: &CpuOnionFrame) {
        crate::profiling::tracy_span!("gfx.cpu_onion.prepare");
        let plan = crate::profiling::tracy_zone!("gfx.cpu_onion.plan", { self.upload.plan(frame) });
        crate::profiling::tracy_plot!("gfx.cpu_onion.plan_code", plan_code(plan));
        if matches!(plan, UploadPlan::Skip) {
            return;
        }

        match plan {
            UploadPlan::RecreateAndUpload => {
                crate::profiling::tracy_plot!(
                    "gfx.cpu_onion.upload_bytes",
                    (frame.width as f64) * (frame.height as f64) * 4.0
                );
                crate::profiling::tracy_zone!("gfx.cpu_onion.recreate_texture", {
                    let texture = CpuOnionTexture::create(
                        &self.device,
                        &self.bind_group_layout,
                        &self.sampler,
                        self.uniform_buffer.inner(),
                        frame.width,
                        frame.height,
                    );
                    texture.upload(queue, frame);
                    self.texture = Some(texture);
                });
                self.upload.record(frame);
            }
            UploadPlan::Upload => {
                crate::profiling::tracy_plot!(
                    "gfx.cpu_onion.upload_bytes",
                    (frame.width as f64) * (frame.height as f64) * 4.0
                );
                let Some(texture) = self.texture.as_ref() else {
                    // 状态自相矛盾（记录有尺寸但资源缺失）：复位，等下一帧重建
                    self.upload.reset();
                    return;
                };
                crate::profiling::tracy_zone!("gfx.cpu_onion.upload_full", {
                    texture.upload(queue, frame);
                });
                self.upload.record(frame);
            }
            UploadPlan::PartialUpload(rect) => {
                crate::profiling::tracy_plot!(
                    "gfx.cpu_onion.upload_bytes",
                    (rect.width as f64) * (rect.height as f64) * 4.0
                );
                let Some(texture) = self.texture.as_ref() else {
                    self.upload.reset();
                    return;
                };
                let uploaded = crate::profiling::tracy_zone!("gfx.cpu_onion.upload_partial", {
                    texture.upload_region(queue, frame, rect)
                });
                if !uploaded {
                    // 局部写入被拒：状态复位 → 下一帧全量重建。本帧不写 uniform、
                    // 不推进版本，`draw` 因版本不一致跳过（宁可少画一帧，不画错帧）
                    self.upload.reset();
                    return;
                }
                self.upload.record(frame);
            }
            UploadPlan::Reuse | UploadPlan::Skip => {}
        }

        self.write_uniform(queue, frame);
    }

    /// 绘制叠加层（6 顶点四边形，最近邻采样，alpha 混合）。
    ///
    /// 以下情况直接跳过（不 panic、不产生 wgpu 校验错误）：
    /// 视口为 0、帧无效、驻留纹理缺失、纹理尺寸或内容版本与当前帧不一致
    ///（即 `prepare` 未成功执行）。
    pub fn draw(&self, render_pass: &mut wgpu::RenderPass, frame: &CpuOnionFrame) {
        crate::profiling::tracy_span!("gfx.cpu_onion.draw");
        if self.viewport.0 == 0 || self.viewport.1 == 0 {
            return;
        }
        if !frame.validate() {
            return;
        }
        let Some(texture) = self.texture.as_ref() else {
            return;
        };
        if texture.size() != frame.size() || self.uploaded_version() != Some(frame.version) {
            return;
        }

        render_pass.set_pipeline(&self.pipeline);
        render_pass.set_bind_group(0, texture.bind_group(), &[]);
        render_pass.draw(0..QUAD_VERTICES, 0..1);
    }

    /// 已上传到 GPU 的内容版本（`None` 表示当前没有驻留纹理）。
    ///
    /// 供诊断与测试断言「相同 version 不重复上传」。
    #[must_use]
    pub(crate) fn uploaded_version(&self) -> Option<u64> {
        self.upload.version()
    }

    /// 写入 uniform（内容未变化时跳过）。
    fn write_uniform(&mut self, queue: &wgpu::Queue, frame: &CpuOnionFrame) {
        crate::profiling::tracy_span!("gfx.cpu_onion.write_uniform");
        let uniform = CpuOnionUniform::new(self.viewport, frame);
        if self.uniform == Some(uniform) {
            return;
        }
        queue.write_buffer(self.uniform_buffer.inner(), 0, bytemuck::bytes_of(&uniform));
        self.uniform = Some(uniform);
    }
}

/// 上传动作编码（Tracy Plot 用）：0 Skip / 1 重建+全量 / 2 全量 / 3 局部 / 4 复用。
fn plan_code(plan: UploadPlan) -> f64 {
    match plan {
        UploadPlan::Skip => 0.0,
        UploadPlan::RecreateAndUpload => 1.0,
        UploadPlan::Upload => 2.0,
        UploadPlan::PartialUpload(_) => 3.0,
        UploadPlan::Reuse => 4.0,
    }
}
