//! 渲染后端一致性测试：`lumino_ui_egui::render::Painter` 应逐像素重现
//! `egui_kittest`（egui-wgpu 0.37 / wgpu 30）生成的主窗口基线。
//!
//! 基线由 `egui_kittest` 的 wgpu 后端采集，同样使用
//! `RendererOptions::PREDICTABLE`；因此本用例校验的是适配层本身——
//! 目标颜色格式、`ScreenDescriptor`、清屏语义与外部纹理改号，是否把官方渲染器
//! 的输出原样搬进 Lumino 的帧里。

use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use lumino_ui_egui::render::{Painter, Screen};
use lumino_ui_egui::scene::{self, SceneId, SceneState};

/// 通道容差（与 `compare_egui` 一致）。
const TOLERANCE: u8 = 2;
/// 允许超容差像素数：适配层与 `egui_kittest` 走同一个渲染器与同一组选项，
/// 除 macOS x64 外实测均为 0。
///
/// macOS x64（Intel）的 Metal 光栅化在 `settings_general` 上实测有 4 个文字
/// 抗锯齿像素差（最大通道差 25；2026-12-12 `macos-26-intel` CI 实测），
/// Apple Silicon 与 Linux / Windows 均为 0。这是 GPU 后端差异而非适配层回归，
/// 用「像素数 + 最大通道差」双上限把它与真实回归区分开。
const MAX_OVER_PIXELS: u64 = if cfg!(all(target_os = "macos", target_arch = "x86_64")) {
    8
} else {
    0
};
/// 最大允许通道差；非 macOS x64 平台在 0 超容差像素时天然 ≤ `TOLERANCE`。
const MAX_DELTA: u8 = if cfg!(all(target_os = "macos", target_arch = "x86_64")) {
    32
} else {
    TOLERANCE
};

fn gpu() -> &'static (wgpu::Instance, wgpu::Device, wgpu::Queue) {
    static GPU: OnceLock<(wgpu::Instance, wgpu::Device, wgpu::Queue)> = OnceLock::new();
    GPU.get_or_init(|| {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::default(),
            compatible_surface: None,
            force_fallback_adapter: false,
            apply_limit_buckets: false,
        }))
        .expect("渲染一致性测试需要可用的 wgpu 适配器");
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("egui_render_parity_device"),
            required_features: adapter.features() & wgpu::Features::default(),
            required_limits: wgpu::Limits::default(),
            memory_hints: wgpu::MemoryHints::default(),
            trace: wgpu::Trace::Off,
            experimental_features: wgpu::ExperimentalFeatures::disabled(),
        }))
        .expect("请求渲染一致性测试设备失败");
        (instance, device, queue)
    })
}

fn readback(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    texture: &wgpu::Texture,
    width: u32,
    height: u32,
) -> Vec<u8> {
    let unpadded = width * 4;
    let bytes_per_row = unpadded.div_ceil(256) * 256;
    let staging = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("egui_render_parity_staging"),
        size: u64::from(bytes_per_row) * u64::from(height),
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("egui_render_parity_readback"),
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
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        if let Ok(result) = rx.try_recv() {
            result.expect("渲染一致性测试回读 map 失败");
            let data = slice
                .get_mapped_range()
                .expect("渲染一致性测试映射范围应有效");
            let mut packed = Vec::with_capacity((unpadded * height) as usize);
            for row in 0..height {
                let start = (row * bytes_per_row) as usize;
                packed.extend_from_slice(&data[start..start + unpadded as usize]);
            }
            drop(data);
            staging.unmap();
            return packed;
        }
        assert!(
            Instant::now() < deadline,
            "渲染一致性测试回读超时（30s，GPU 可能被驱动重置）"
        );
        let _ = device.poll(wgpu::PollType::Poll);
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// 用生产绘制器渲染一个场景，返回 RGBA8。
fn render_scene(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    scene_id: SceneId,
    pixels_per_point: f32,
) -> (Vec<u8>, u32, u32) {
    let (logical_width, logical_height) = scene_id.logical_size();
    let width = (logical_width as f32 * pixels_per_point).round() as u32;
    let height = (logical_height as f32 * pixels_per_point).round() as u32;

    let mut state = SceneState::new(scene_id);
    let ctx = egui::Context::default();
    ctx.set_pixels_per_point(pixels_per_point);
    lumino_ui_egui::theme::apply(&ctx);
    lumino_ui_egui::fonts::install(&ctx);

    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(logical_width as f32, logical_height as f32),
        )),
        ..Default::default()
    };

    // 与 `egui_kittest` 无表面路径一致：目标是 gamma 格式（`Rgba8Unorm`），
    // 渲染器走 gamma 片元路径，快照字节可直接比较。
    let mut painter = Painter::new(device, wgpu::TextureFormat::Rgba8Unorm);
    let mut primitives = Vec::new();
    for _ in 0..8 {
        let output = ctx.run_ui(input.clone(), |ui| state.show(ui));
        let repaint_delay = output
            .viewport_output
            .get(&egui::ViewportId::ROOT)
            .map_or(Duration::ZERO, |viewport| viewport.repaint_delay);
        let mut textures = output.textures_delta;
        painter.update_textures(device, queue, &mut textures);
        primitives = ctx.tessellate(output.shapes, output.pixels_per_point);
        if repaint_delay != Duration::ZERO {
            break;
        }
    }

    let target = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("egui_render_parity_target"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let view = target.create_view(&wgpu::TextureViewDescriptor::default());
    let mut textures = egui::TexturesDelta::default();
    painter.paint(
        device,
        queue,
        &view,
        Screen {
            size_px: [width, height],
            pixels_per_point,
            // 透明清屏：基线由 `egui_kittest` 在未初始化纹理上直接绘制得到。
            clear: wgpu::Color::TRANSPARENT,
        },
        &mut primitives,
        &mut textures,
    );

    (
        readback(device, queue, &target, width, height),
        width,
        height,
    )
}

fn baseline_path(scene_id: SceneId, scale: f32) -> PathBuf {
    scene::baseline_dir().join(scene::baseline_file_name(scene_id, scale))
}

#[test]
fn painter_matches_egui_baselines() {
    let (_, device, queue) = gpu();
    let mut failures = Vec::new();

    for scene_id in SceneId::ALL {
        let (rgba, width, height) = render_scene(device, queue, scene_id, 1.0);
        let path = baseline_path(scene_id, 1.0);
        let baseline = image::open(&path)
            .expect("读取 egui 基线失败（先运行 capture_egui）")
            .to_rgba8();
        assert_eq!(
            (baseline.width(), baseline.height()),
            (width, height),
            "{} 基线尺寸与渲染目标不一致",
            scene_id.slug()
        );

        let baseline = baseline.as_raw();
        let debug_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .ancestors()
            .nth(3)
            .expect("测试目录必须有工作区根")
            .join("target")
            .join(format!("render-{}-dpi100.png", scene_id.slug()));
        image::save_buffer(&debug_path, &rgba, width, height, image::ColorType::Rgba8)
            .expect("写入渲染调试图失败");

        let mut over = 0_u64;
        let mut max_delta = 0_u8;
        let mut sum = 0_u64;
        let (want_pixels, _) = baseline.as_chunks::<4>();
        let (got_pixels, _) = rgba.as_chunks::<4>();
        for (want, got) in want_pixels.iter().zip(got_pixels) {
            let delta = (0..3)
                .map(|channel| want[channel].abs_diff(got[channel]))
                .max()
                .unwrap_or_default();
            max_delta = max_delta.max(delta);
            sum += u64::from(delta);
            if delta > TOLERANCE {
                over += 1;
            }
        }

        let total = u64::from(width) * u64::from(height);
        let ratio = over as f64 / total as f64;
        let mean = sum as f64 / total as f64;
        println!(
            "{:<20} {width}x{height} over_tol={over} ({:.4}%) max={max_delta} mean={mean:.3}",
            scene_id.slug(),
            ratio * 100.0
        );
        if over > MAX_OVER_PIXELS || max_delta > MAX_DELTA {
            failures.push(format!(
                "{}: 超容差 {over}/{total}（{:.4}%），最大通道差 {max_delta}，平均 {mean:.3}",
                scene_id.slug(),
                ratio * 100.0
            ));
        }
    }

    assert!(
        failures.is_empty(),
        "绘制器输出与 egui 基线差异过大：\n{}",
        failures.join("\n")
    );
}
