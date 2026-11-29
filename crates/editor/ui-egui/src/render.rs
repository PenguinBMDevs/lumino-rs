//! egui → wgpu 绘制适配层（官方 `egui-wgpu` 渲染器）。
//!
//! 着色、混合、字体图集与纹理过滤全部交给 `egui_wgpu::Renderer`；本模块只补三件
//! 官方渲染器不提供、而 Lumino 必须固定下来语义的胶水：
//!
//! 1. **目标的两种语义**：整窗独占（`clear = Some`，先清屏再画）与叠加
//!    （`clear = None`，`LoadOp::Load` 画在已有画面之上）。编辑器把 egui 叠在
//!    `lumino-gfx` 的离屏画布之上，只有窗口级入口才独占。
//! 2. **固定 `TextureId` 的外部纹理**：编辑器画布 / 钢琴瀑布流 / 渲染器预览是
//!    `lumino-gfx` 的离屏产物，`ui-egui` 的模型层用编译期常量 `TextureId`
//!    引用它们。官方 `Renderer::render` 只认它自己分配过的 id，因此这里在注册
//!    时记下「逻辑 id → 官方 id」的映射，绘制前把图元的 `texture_id` 改写成
//!    官方 id。
//! 3. **纹理释放时序**：`Renderer::free_texture` 会 `destroy()` 纹理，而本帧
//!    命令缓冲可能仍在飞行中。`free` 增量因此延迟到 `Queue::submit` 之后执行
//!    （与 `egui-wgpu` 自带的 winit 集成分支保持同一顺序）。
//!
//! `RendererOptions::PREDICTABLE` 与 `egui_kittest` 的快照后端一致
//! （软件四抽头双线性 + 不做 dithering），`tests/ui-baseline/egui` 的逐像素
//! 基线因此在切换后端后仍然成立。

use std::collections::HashMap;
use std::sync::Arc;

use egui::epaint::{ClippedPrimitive, Primitive};
use egui::{TextureId, TexturesDelta};
use egui_wgpu::{Renderer, RendererOptions, ScreenDescriptor};

/// 目标画面信息。
#[derive(Debug, Clone, Copy)]
pub struct Screen {
    /// 目标尺寸（物理像素）。
    pub size_px: [u32; 2],
    /// 每逻辑点的物理像素数（DPI 缩放）。
    pub pixels_per_point: f32,
    /// 清屏色：`Some` = 先清屏再画（egui 独占整窗）；`None` = 叠加在已有画面上。
    pub clear: Option<wgpu::Color>,
}

/// 外部纹理的登记项。
struct External {
    /// 官方渲染器分配的 id（图元绘制前需要把逻辑 id 改写成它）。
    id: TextureId,
    /// 视图指针（`Arc::as_ptr`）：同一指针 = 同一张纹理，免去每帧重建绑定组。
    key: usize,
}

/// egui 绘制器：官方 `egui_wgpu::Renderer` + 目标语义 / 外部纹理 / 释放时序。
pub struct Painter {
    renderer: Renderer,
    /// 逻辑纹理 id → 外部纹理登记项。
    external: HashMap<TextureId, External>,
    /// 待本帧提交后销毁的纹理 id（`TexturesDelta::free`）。
    pending_free: Vec<TextureId>,
}

impl Painter {
    /// 为目标颜色格式创建绘制器。
    ///
    /// `target_format` 决定官方的 sRGB / gamma 片元路径，与上一代桥接相同的判断依据。
    pub fn new(device: &wgpu::Device, target_format: wgpu::TextureFormat) -> Self {
        let renderer = Renderer::new(device, target_format, RendererOptions::PREDICTABLE);
        Self {
            renderer,
            external: HashMap::new(),
            pending_free: Vec::new(),
        }
    }

    /// 注册（或刷新）一张固定 `TextureId` 的外部纹理。
    ///
    /// 同一个 `Arc<TextureView>` 指针视为同一张纹理：重复注册是空操作；
    /// 离屏纹理重建（尺寸变化）产生新视图时只重建绑定组，不换 id。
    pub fn set_external_texture(
        &mut self,
        device: &wgpu::Device,
        id: TextureId,
        view: &Arc<wgpu::TextureView>,
    ) {
        let key = Arc::as_ptr(view) as usize;
        if self.external.get(&id).is_some_and(|entry| entry.key == key) {
            return;
        }
        let sampler = wgpu::SamplerDescriptor {
            label: Some("lumino_egui_external_sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            ..Default::default()
        };

        match self.external.get(&id) {
            Some(entry) => {
                let egui_id = entry.id;
                self.renderer
                    .update_egui_texture_from_wgpu_texture_with_sampler_options(
                        device, view, sampler, egui_id,
                    );
                self.external.insert(id, External { id: egui_id, key });
            }
            None => {
                let egui_id = self
                    .renderer
                    .register_native_texture_with_sampler_options(device, view, sampler);
                self.external.insert(id, External { id: egui_id, key });
            }
        }
    }

    /// 注销外部纹理（面板关闭 / 纹理失效）。
    ///
    /// 外部纹理只是调用方视图的绑定组，`Renderer` 不持有其所有权，
    /// 因此可以立即移除，无需等待提交。
    pub fn clear_external_texture(&mut self, id: TextureId) {
        if let Some(entry) = self.external.remove(&id) {
            self.renderer.free_texture(&entry.id);
        }
    }

    /// 应用 egui 的纹理增量（字体图集 / 用户纹理）。
    ///
    /// 只处理 `set`；`free` 记入待释放表，由 [`Painter::paint`] 在 `Queue::submit`
    /// 之后统一销毁——提前 `destroy()` 会作废仍在飞行中的命令缓冲。
    pub fn update_textures(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        delta: &mut TexturesDelta,
    ) {
        for (id, image_deltas) in &delta.set {
            for image_delta in image_deltas {
                self.renderer
                    .update_texture(device, queue, *id, image_delta);
            }
        }
        self.pending_free.extend(delta.free.iter().copied());
        delta.clear();
    }

    /// 绘制一帧并提交，返回实际提交的 mesh 图元数。
    ///
    /// `screen.clear = None` 时采用 `LoadOp::Load`，叠加在已有画面上（egui 画在
    /// 3D 场景之后）；`Some(color)` 时先清屏再画（egui 独占整窗）。
    /// 整个帧内命令（纹理上传 → uniform/顶点/索引 → 绘制 → 提交 → 释放）都在
    /// 本方法内部完成，调用方不再单独持有 encoder。
    pub fn paint(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        target: &wgpu::TextureView,
        screen: Screen,
        primitives: &mut [ClippedPrimitive],
        textures: &mut TexturesDelta,
    ) -> usize {
        self.update_textures(device, queue, textures);
        self.remap_textures(primitives);

        // 叠加路径没有图元就什么都不做：独占路径即使没有图元也必须清屏，
        // 否则「空 UI 帧」会留下上一帧残影。
        if primitives.is_empty() && screen.clear.is_none() {
            self.flush_freed();
            return 0;
        }

        let width = screen.size_px[0].max(1);
        let height = screen.size_px[1].max(1);
        let descriptor = ScreenDescriptor {
            size_in_pixels: [width, height],
            pixels_per_point: screen.pixels_per_point,
        };
        let drawn = self.count_drawn(primitives);

        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("lumino_egui_encoder"),
        });
        let user_buffers =
            self.renderer
                .update_buffers(device, queue, &mut encoder, primitives, &descriptor);
        {
            let pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("lumino_egui_pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: match screen.clear {
                            Some(color) => wgpu::LoadOp::Clear(color),
                            None => wgpu::LoadOp::Load,
                        },
                        store: wgpu::StoreOp::Store,
                    },
                    depth_slice: None,
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            // 官方渲染器要求 `'static` 生命周期；本方法不把 encoder 交给它，
            // 因此不会出现「渲染期间还访问父 encoder」的运行时错误。
            self.renderer
                .render(&mut pass.forget_lifetime(), primitives, &descriptor);
        }
        queue.submit(
            user_buffers
                .into_iter()
                .chain(std::iter::once(encoder.finish())),
        );
        self.flush_freed();
        drawn
    }

    /// 把图元的逻辑纹理 id 改写成官方渲染器分配的 id。
    fn remap_textures(&self, primitives: &mut [ClippedPrimitive]) {
        if self.external.is_empty() {
            return;
        }
        for clipped in primitives.iter_mut() {
            let Primitive::Mesh(mesh) = &mut clipped.primitive else {
                continue;
            };
            if let Some(entry) = self.external.get(&mesh.texture_id) {
                mesh.texture_id = entry.id;
            }
        }
    }

    /// 统计本帧真正会画出的 mesh 数（纹理缺失的图元官方渲染器会跳过）。
    fn count_drawn(&self, primitives: &[ClippedPrimitive]) -> usize {
        primitives
            .iter()
            .filter(|clipped| match &clipped.primitive {
                Primitive::Mesh(mesh) => self.renderer.texture(&mesh.texture_id).is_some(),
                Primitive::Callback(_) => false,
            })
            .count()
    }

    /// 销毁本帧到期的纹理（只可在命令提交之后调用）。
    fn flush_freed(&mut self) {
        for id in self.pending_free.drain(..) {
            self.renderer.free_texture(&id);
        }
    }
}
