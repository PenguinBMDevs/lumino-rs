use std::sync::Arc;

use wgpu;
use wgpu::util::DeviceExt;

use super::super::key_layout;
use super::instances::{NoteUniformInput, build_instances, build_uniforms, instances_to_bytes};
use super::{
    KEY_HEIGHT_RATIO, KeyboardColors, KeyboardRenderer, MAX_KEY_HEIGHT, MIN_KEY_HEIGHT,
    ZERO_KEYCOLORS, ZERO_TRACK_COUNTS,
};

/// 场景尺寸与相机参数：收敛 `render_scene` 的入参，逐阶段传给私有方法。
///
/// 不新增对外 API，仅在本模块内流转；字段顺序即离屏渲染的依赖顺序。
#[derive(Debug)]
struct SceneParams {
    width: u32,
    height: u32,
    key_count: u32,
    count: u32,
    zoom_x: f32,
    scroll_x: f32,
    current_track: u32,
    kb_h: f32,
    keyboard_y: f32,
}

impl KeyboardRenderer {
    /// 渲染「下落式音符 + 底部键盘」到离屏纹理，返回其纹理视图供 上一代 `shader` 图元直接采样合成。
    ///
    /// 返回 `Some(Arc<TextureView>)` 表示本次渲染完成（调用方据此更新面板持有的视图）；
    /// 返回 `None` 表示离屏资源尚未就绪（尺寸/缓冲尚未分配），下一帧重试即可。
    ///
    /// 注意：**不做 CPU 读回**。纹理由 上一代 在自身渲染通道内直接采样，GPU→GPU 合成，
    /// 与钢琴卷帘洋葱皮同一路径，因此不进 `image::Handle`、不进 上一代 图集、不闪烁。
    ///
    /// - `note_data`：渲染线程发布的活体 GPU 实例缓冲与实例数；`None` 时仅渲染键盘。
    /// - `zoom_x` / `scroll_x`：与钢琴卷帘 X 缩放/滚动一致，驱动音符落点与时间流。
    /// - `current_track`：主音轨编码（`current_track_idx + 1`），用于蓝色覆盖。
    #[allow(clippy::too_many_arguments)]
    pub fn render_scene(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        width: u32,
        height: u32,
        key_count: u32,
        note_data: Option<(wgpu::Buffer, u32)>,
        zoom_x: f32,
        scroll_x: f32,
        current_track: u32,
    ) -> Option<Arc<wgpu::TextureView>> {
        puffin::profile_scope!("kbrd_render_scene");
        let width = width.max(1);
        let height = height.max(1);
        // 键盘底条：高度按宽度比例联动，贴底
        let kb_h = (width as f32 * KEY_HEIGHT_RATIO).clamp(MIN_KEY_HEIGHT, MAX_KEY_HEIGHT);
        let p = SceneParams {
            width,
            height,
            key_count,
            count: note_data.as_ref().map(|(_, c)| *c).unwrap_or(0),
            zoom_x,
            scroll_x,
            current_track,
            kb_h,
            keyboard_y: height as f32 - kb_h,
        };

        // 资源准备阶段：扩容 + 清零 + 每帧 uniform/间接参数上传
        let key_instance_count = self.prepare_resources(device, queue, &p)?;

        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());

        // compute 顺序：按轨计数 → 前缀和 → 按轨升序填充可见索引 → 键色写入
        if let Some((_, count)) = note_data.as_ref()
            && *count > 0
        {
            self.dispatch_count(device, &mut encoder, note_data.as_ref());
            self.dispatch_prefix(device, &mut encoder);
            self.dispatch_fill(device, &mut encoder, note_data.as_ref());
            self.dispatch_keycolor(device, &mut encoder, note_data.as_ref());
        }

        let tex_view = self.tex_view.as_ref()?;
        let depth_view = self.depth_view.as_ref()?;

        // 第 1 趟：透明清屏 + 白键层音符（深度按 start_tick）。
        {
            let mut rp = begin_layer_pass(
                &mut encoder,
                tex_view.as_ref(),
                depth_view,
                "piano_waterfall_white_pass",
                true,
            );
            self.draw_notes(device, &mut rp, note_data.as_ref(), p.count, 0);
        }

        // 第 2 趟：保留白键层颜色，深度清 1.0 后画黑键层音符（PFA：黑键层后画覆盖白键列），
        // 最后画键盘覆盖落点线。
        {
            let mut rp = begin_layer_pass(
                &mut encoder,
                tex_view.as_ref(),
                depth_view,
                "piano_waterfall_black_pass",
                false,
            );
            self.draw_notes(device, &mut rp, note_data.as_ref(), p.count, 1);
            self.draw_keyboard(device, &mut rp, key_instance_count);
        }

        queue.submit(std::iter::once(encoder.finish()));

        // 不做 CPU 读回：直接返回离屏纹理视图，由 上一代 `shader` 图元在自身渲染通道内采样合成
        // （GPU→GPU）。返回克隆的 `Arc`，即使后续纹理重建，旧视图仍可被在途图元安全引用。
        self.tex_view.clone()
    }

    /// 准备离屏资源与每帧上传：纹理/缓冲扩容、活跃键状态清零、键位实例缓冲、
    /// 两层音符 uniform 与间接绘制参数。返回键盘实例数供后续绘制阶段使用。
    fn prepare_resources(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        p: &SceneParams,
    ) -> Option<u32> {
        self.ensure_targets(device, p.width, p.height);
        self.ensure_visible_indices(device, p.count);
        self.tex_view.as_ref()?;

        let buffers = &self.buffers;
        queue.write_buffer(&buffers.track_counts, 0, &ZERO_TRACK_COUNTS);
        queue.write_buffer(&buffers.key_colors, 0, &ZERO_KEYCOLORS);
        queue.write_buffer(&buffers.key_max_start, 0, &ZERO_KEYCOLORS);
        queue.write_buffer(&buffers.key_max_track, 0, &ZERO_KEYCOLORS);

        let colors = KeyboardColors::pure();
        let mut keys = key_layout::build_layout(p.width as f32, p.kb_h, p.key_count);
        keys.sort_by_key(|k| k.is_black); // 白键在前、黑键在后，黑键覆盖白键
        let instances = build_instances(p.width, p.height as f32, p.keyboard_y, &keys, &colors);

        // 复用持久化实例缓冲：键盘几何仅依赖 (width, height, key_count)，
        // 与滚动/缩放/播放进度无关，逐帧重建 + drop 会触发驱动延迟释放，
        // 在播放自动滚动时造成突发性尖刺。仅当三者变化时才新建。
        if self.instance_buffer.is_none()
            || self.inst_w != p.width
            || self.inst_h != p.height
            || self.inst_keys != p.key_count
        {
            let instance_bytes = instances_to_bytes(&instances);
            let buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("piano_waterfall_keyboard_instances"),
                contents: &instance_bytes,
                usage: wgpu::BufferUsages::VERTEX,
            });
            self.instance_buffer = Some(buf);
            self.inst_w = p.width;
            self.inst_h = p.height;
            self.inst_keys = p.key_count;
        }
        self.instance_buffer.as_ref()?;

        // 两层音符 uniform（白键层 / 黑键层各一份，顶点着色器据此过滤）。
        let mut uniform_input = NoteUniformInput {
            width: p.width as f32,
            height: p.height as f32,
            zoom_x: p.zoom_x,
            scroll_x: p.scroll_x,
            current_track: p.current_track,
            key_count: p.key_count,
            keyboard_y: p.keyboard_y,
            layer: 0,
        };
        let white = build_uniforms(&uniform_input);
        queue.write_buffer(&buffers.uniform_white, 0, &white);
        uniform_input.layer = 1;
        let black = build_uniforms(&uniform_input);
        queue.write_buffer(&buffers.uniform_black, 0, &black);

        // 间接绘制参数初始值；有可见音符时由 prefix 覆盖 instance_count。
        let draw_args_bytes = {
            let mut db = Vec::with_capacity(16);
            for u in [6u32, 0u32, 0u32, 0u32] {
                db.extend_from_slice(&u.to_le_bytes());
            }
            db
        };
        queue.write_buffer(&buffers.draw_args, 0, &draw_args_bytes);

        Some(instances.len() as u32)
    }

    /// 绘制指定键层的可见音符：仅可见音符，间接绘制，复用渲染线程活体 GPU 实例缓冲。
    fn draw_notes(
        &self,
        device: &wgpu::Device,
        rp: &mut wgpu::RenderPass<'_>,
        note_data: Option<&(wgpu::Buffer, u32)>,
        count: u32,
        layer: u32,
    ) {
        if let Some((buf, _)) = note_data
            && count > 0
        {
            let uniform = if layer == 0 {
                &self.buffers.uniform_white
            } else {
                &self.buffers.uniform_black
            };
            let bg_note = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("piano_waterfall_note_bg"),
                layout: &self.render.note_bgl,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::Buffer(buf.as_entire_buffer_binding()),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Buffer(uniform.as_entire_buffer_binding()),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::Buffer(
                            self.buffers.visible_indices.as_entire_buffer_binding(),
                        ),
                    },
                ],
            });
            rp.set_pipeline(&self.render.note);
            rp.set_bind_group(0, &bg_note, &[]);
            rp.draw_indirect(&self.buffers.draw_args, 0);
        }
    }

    /// 绘制底部钢琴键盘：绑定活跃键颜色缓冲，覆盖在落点线处。
    fn draw_keyboard(
        &self,
        device: &wgpu::Device,
        rp: &mut wgpu::RenderPass<'_>,
        key_instance_count: u32,
    ) {
        let Some(instance_buffer) = self.instance_buffer.as_ref() else {
            return;
        };
        let bg_key = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("piano_waterfall_key_bg"),
            layout: &self.render.keyboard_bgl,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::Buffer(
                    self.buffers.key_colors.as_entire_buffer_binding(),
                ),
            }],
        });
        rp.set_pipeline(&self.render.keyboard);
        rp.set_bind_group(0, &bg_key, &[]);
        rp.set_vertex_buffer(0, self.buffers.quad.slice(..));
        rp.set_vertex_buffer(1, instance_buffer.slice(..));
        if key_instance_count > 0 {
            rp.draw(0..6, 0..key_instance_count);
        }
    }
}

/// 开启键层渲染通道：`clear` 为真清透明色+深度 1.0（白键层），
/// 否则续接颜色（`Load`）并清深度 1.0（黑键层 + 键盘）。
fn begin_layer_pass<'a>(
    encoder: &'a mut wgpu::CommandEncoder,
    color_view: &'a wgpu::TextureView,
    depth_view: &'a wgpu::TextureView,
    label: &str,
    clear: bool,
) -> wgpu::RenderPass<'a> {
    encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some(label),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: color_view,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load: if clear {
                    wgpu::LoadOp::Clear(wgpu::Color {
                        r: 0.0,
                        g: 0.0,
                        b: 0.0,
                        a: 0.0,
                    })
                } else {
                    wgpu::LoadOp::Load
                },
                store: wgpu::StoreOp::Store,
            },
        })],
        depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
            view: depth_view,
            depth_ops: Some(wgpu::Operations {
                // 每趟独立清 1.0：层内仅比较本层音符深度（PFA 键层互不竞争）。
                load: wgpu::LoadOp::Clear(1.0),
                store: wgpu::StoreOp::Discard,
            }),
            stencil_ops: None,
        }),
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    })
}
