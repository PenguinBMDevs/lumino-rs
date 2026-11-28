//! `lumino_ui_egui::render::Painter` 的契约测试。
//!
//! 适配层只做三件事，每一件都无法靠肉眼在真机上复核，所以逐条钉死：
//! 1. 独占路径（`clear = Some`）即使没有图元也必须清屏；
//! 2. 叠加路径（`clear = None`）没有图元时不动画面（不得把上一帧擦掉）；
//! 3. 固定 `TextureId` 的外部纹理要被改写成官方渲染器分配的 id 才画得出来，
//!    注销后同 id 的图元必须被跳过而不是采样已释放的视图。

use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use egui::epaint::{ClippedPrimitive, Mesh, Primitive, Vertex};
use egui::{Color32, TextureId};
use lumino_ui_egui::render::{Painter, Screen};

const W: u32 = 16;
const H: u32 = 16;
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
const BLACK: Option<wgpu::Color> = Some(wgpu::Color::BLACK);
/// 逻辑外部纹理 id：与 `ui-egui` 模型层使用的编译期常量同形（`TextureId::User`）。
const LOGICAL: TextureId = TextureId::User(0x4C55_4D49_4E46);

fn gpu() -> &'static (wgpu::Device, wgpu::Queue) {
    static GPU: OnceLock<(wgpu::Device, wgpu::Queue)> = OnceLock::new();
    GPU.get_or_init(|| {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::default(),
            compatible_surface: None,
            force_fallback_adapter: false,
            apply_limit_buckets: false,
        }))
        .expect("绘制器契约测试需要可用的 wgpu 适配器");
        pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("egui_render_painter_device"),
            required_features: wgpu::Features::empty(),
            required_limits: wgpu::Limits::default(),
            memory_hints: wgpu::MemoryHints::default(),
            trace: wgpu::Trace::Off,
            experimental_features: wgpu::ExperimentalFeatures::disabled(),
        }))
        .expect("请求绘制器契约测试设备失败")
    })
}

/// 一张 16×16 的离屏目标 + 回读。
struct Target {
    device: &'static wgpu::Device,
    queue: &'static wgpu::Queue,
    texture: wgpu::Texture,
    view: wgpu::TextureView,
}

impl Target {
    fn new() -> Self {
        let (device, queue) = gpu();
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("egui_render_painter_target"),
            size: wgpu::Extent3d {
                width: W,
                height: H,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        Self {
            device,
            queue,
            texture,
            view,
        }
    }

    fn screen(&self, clear: Option<wgpu::Color>) -> Screen {
        Screen {
            size_px: [W, H],
            pixels_per_point: 1.0,
            clear,
        }
    }

    /// 用空纹理增量画一帧，返回实际提交的 mesh 数。
    fn paint(
        &self,
        painter: &mut Painter,
        primitives: &mut [ClippedPrimitive],
        clear: Option<wgpu::Color>,
    ) -> usize {
        let mut delta = egui::TexturesDelta::default();
        painter.paint(
            self.device,
            self.queue,
            &self.view,
            self.screen(clear),
            primitives,
            &mut delta,
        )
    }

    /// 回读为紧凑 RGBA8（逐行去掉 wgpu 要求的 256 字节对齐填充）。
    fn pixels(&self) -> Vec<u8> {
        let unpadded = W * 4;
        let bytes_per_row = unpadded.div_ceil(256) * 256;
        let staging = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("egui_render_painter_staging"),
            size: u64::from(bytes_per_row) * u64::from(H),
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("egui_render_painter_readback"),
            });
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &self.texture,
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
        self.queue.submit(Some(encoder.finish()));

        let slice = staging.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |result| {
            let _ = tx.send(result);
        });
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            if let Ok(result) = rx.try_recv() {
                result.expect("回读 map 失败");
                let data = slice.get_mapped_range().expect("映射范围应有效");
                let mut packed = Vec::with_capacity((unpadded * H) as usize);
                for row in 0..H {
                    let start = (row * bytes_per_row) as usize;
                    packed.extend_from_slice(&data[start..start + unpadded as usize]);
                }
                drop(data);
                staging.unmap();
                return packed;
            }
            assert!(Instant::now() < deadline, "回读超时（30s）");
            let _ = self.device.poll(wgpu::PollType::Poll);
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// 目标中心像素（所有测试都用整屏图元，中心一定落在图形内）。
    fn center(&self) -> [u8; 4] {
        let pixels = self.pixels();
        let offset = ((H / 2) * W + W / 2) as usize * 4;
        [
            pixels[offset],
            pixels[offset + 1],
            pixels[offset + 2],
            pixels[offset + 3],
        ]
    }
}

/// 覆盖整屏的纯色四边形（顶点色 = 纹理色 × 1）。
fn fullscreen_quad(texture: TextureId, color: Color32) -> ClippedPrimitive {
    let mut mesh = Mesh::with_texture(texture);
    let (w, h) = (W as f32, H as f32);
    mesh.vertices = vec![
        Vertex {
            pos: egui::pos2(0.0, 0.0),
            uv: egui::pos2(0.0, 0.0),
            color,
        },
        Vertex {
            pos: egui::pos2(w, 0.0),
            uv: egui::pos2(1.0, 0.0),
            color,
        },
        Vertex {
            pos: egui::pos2(w, h),
            uv: egui::pos2(1.0, 1.0),
            color,
        },
        Vertex {
            pos: egui::pos2(0.0, h),
            uv: egui::pos2(0.0, 1.0),
            color,
        },
    ];
    mesh.indices = vec![0, 1, 2, 0, 2, 3];
    ClippedPrimitive {
        clip_rect: egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(w, h)),
        primitive: Primitive::Mesh(mesh),
    }
}

/// 断言整屏都是同一个 8 位颜色（允许 ±1 的量化误差）。
fn assert_uniform(pixels: &[u8], want: [u8; 4]) {
    let (pixels, _) = pixels.as_chunks::<4>();
    for (index, pixel) in pixels.iter().enumerate() {
        for channel in 0..4 {
            let got = i64::from(pixel[channel]);
            let expect = i64::from(want[channel]);
            assert!(
                (got - expect).abs() <= 1,
                "第 {index} 个像素通道 {channel} 为 {got}，期望 {expect}"
            );
        }
    }
}

/// 独占路径：没有图元也必须清屏，否则「空 UI 帧」会留下上一帧残影。
#[test]
fn exclusive_frame_clears_without_primitives() {
    let target = Target::new();
    let mut painter = Painter::new(target.device, FORMAT);
    let mut primitives: Vec<ClippedPrimitive> = Vec::new();

    let drawn = target.paint(
        &mut painter,
        &mut primitives,
        Some(wgpu::Color {
            r: 0.25,
            g: 0.5,
            b: 0.75,
            a: 1.0,
        }),
    );

    assert_eq!(drawn, 0, "没有图元时不应报告任何 draw");
    assert_uniform(&target.pixels(), [64, 128, 191, 255]);
}

/// 叠加路径：没有图元时不得改动画面（编辑器把 egui 叠在 gfx 画布之上）。
#[test]
fn overlay_frame_keeps_previous_content() {
    let target = Target::new();
    let mut painter = Painter::new(target.device, FORMAT);
    let mut primitives: Vec<ClippedPrimitive> = Vec::new();

    let gray = Some(wgpu::Color {
        r: 0.5,
        g: 0.5,
        b: 0.5,
        a: 1.0,
    });
    assert_eq!(target.paint(&mut painter, &mut primitives, gray), 0);
    assert_uniform(&target.pixels(), [128, 128, 128, 255]);

    let drawn = target.paint(&mut painter, &mut primitives, None);

    assert_eq!(drawn, 0, "叠加路径没有图元时不应报告任何 draw");
    assert_uniform(&target.pixels(), [128, 128, 128, 255]);
}

/// 真实 egui 图元：整屏矩形必须真的落到目标上（端到端覆盖 P4 的绘制路径）。
#[test]
fn egui_mesh_reaches_the_target() {
    let target = Target::new();
    let mut painter = Painter::new(target.device, FORMAT);
    let ctx = egui::Context::default();
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(W as f32, H as f32),
        )),
        ..Default::default()
    };

    let output = ctx.run_ui(input, |ui| {
        ui.painter()
            .rect_filled(ui.max_rect(), 0.0, Color32::from_rgb(0, 255, 0));
    });
    let mut primitives = ctx.tessellate(output.shapes, 1.0);
    let mut delta = output.textures_delta;
    let drawn = painter.paint(
        target.device,
        target.queue,
        &target.view,
        target.screen(BLACK),
        &mut primitives,
        &mut delta,
    );

    assert!(drawn > 0, "egui 矩形必须产生至少一个可绘制 mesh");
    assert_eq!(target.center(), [0, 255, 0, 255], "整屏矩形应覆盖中心像素");
}

/// 外部纹理：固定 `TextureId` 必须被改写成官方 id 才能画出，注销后必须跳过。
#[test]
fn external_texture_uses_fixed_id_and_unregisters() {
    let target = Target::new();
    let texture = target.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("egui_render_painter_external"),
        size: wgpu::Extent3d {
            width: 4,
            height: 4,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: FORMAT,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    // 均匀绿色 4×4：线性过滤下四抽头取值一致，颜色不会被插值改变。
    target.queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: &texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        &[0_u8, 255, 0, 255].repeat(16),
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(16),
            rows_per_image: Some(4),
        },
        wgpu::Extent3d {
            width: 4,
            height: 4,
            depth_or_array_layers: 1,
        },
    );
    let view = Arc::new(texture.create_view(&wgpu::TextureViewDescriptor::default()));
    let mut painter = Painter::new(target.device, FORMAT);
    painter.set_external_texture(target.device, LOGICAL, &view);
    let mut primitives = vec![fullscreen_quad(LOGICAL, Color32::WHITE)];

    let drawn = target.paint(&mut painter, &mut primitives, BLACK);
    assert_eq!(drawn, 1, "外部纹理必须被改写到官方 id 后画出");
    assert_eq!(target.center(), [0, 255, 0, 255]);

    painter.clear_external_texture(LOGICAL);
    let drawn = target.paint(&mut painter, &mut primitives, BLACK);
    assert_eq!(drawn, 0, "注销后同 id 图元必须被跳过，而不是采样已释放视图");
    assert_eq!(target.center(), [0, 0, 0, 255], "目标只剩清屏色");
}
