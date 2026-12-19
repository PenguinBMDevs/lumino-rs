//! 力度颜色显示（velocity → 亮度）像素级契约。
//!
//! 需求（2026-12）：钢琴卷帘文档音符层按 MIDI 力度 0-127 映射亮度 50-100%
//! （保留色相与饱和度，只调 HSV 明度，避免低力度音符发灰），设置开关默认开启；
//! 本文件用真实 GPU 回读锁定：
//! 1. 关闭开关：任意力度均渲染原色（旧行为位精确）；
//! 2. 开启开关：velocity 127 等同原色、velocity 0 收敛到 50% 明度下限、
//!    velocity 64 介于两者之间，且各力度下 R/G 比例不变（不灰化）；
//! 3. 主轨蓝常量（`MAIN_TRACK_COLOR`）与洋葱皮轨道实例色都参与明度缩放；
//! 4. 边框 = 明度缩放后填充色 × 0.4；
//! 5. 预览层（`note.wgsl`）不变色：哨兵与非哨兵预览实例在开关开启时都与关闭时逐字节一致；
//! 6. 着色器拼装契约：`velocity_color.wgsl` 只拼进 onion 家族，不拼进预览家族。
//!
//! 独立文件以保持 `tests.rs` 入口精简；渲染辅助复用 `support`。

use crate::NoteInstance;
use crate::note_renderer::NoteRenderer;
use crate::note_renderer::types::CameraUniform;
use crate::{encode_border_width, note_velocity};

use super::support::{
    CLEAR, NOTE_COLOR, color_attachment, depth_attachment, make_textures, read_pixels,
};

const W: u32 = 320;
const H: u32 = 240;
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
/// 洋葱皮轨道样例：key 115 → 屏幕 y = (127-115)*10 = 120..130。
const KEY: u8 = 115;
/// 主音轨蓝样例：key 120 → 屏幕 y = 70..80。
const MAIN_KEY: u8 = 120;
/// 中心填充采样坐标（离 2px 边框足够远）。
const FILL_X: u32 = 30;
const FILL_Y: u32 = 125;
const MAIN_Y: u32 = 75;
/// 主轨常量蓝（与 `onion_note_common.wgsl::MAIN_TRACK_COLOR` 一致）。
const MAIN_TRACK_RGB: [f32; 3] = [0.2, 0.55, 1.0];
/// 实例色（`NOTE_COLOR` 的 RGB 部分，pack 后 0.2 量化为 51/255）。
const INSTANCE_RGB: [f32; 3] = [1.0, 0.2, 0.2];
/// 明度下限，与 `velocity_color.wgsl::VELOCITY_MIN_BRIGHTNESS` 一致。
const MIN_BRIGHTNESS: f32 = 0.50;

fn camera(velocity_color_enabled: bool) -> CameraUniform {
    CameraUniform {
        scroll: [0.0, 0.0],
        zoom: [2.0, 10.0],
        viewport_size: [W as f32, H as f32],
        canvas_offset: [0.0, 0.0],
        canvas_size: [W as f32, H as f32],
        keyboard_width: 0.0,
        ruler_height: 0.0,
        max_key_index: 127.0,
        velocity_color_enabled: u32::from(velocity_color_enabled),
        _padding: [0.0; 2],
    }
}

/// 走 `prepare_direct` + `draw_direct`（生产 UI 近全量可见档位的路径）渲染 onion 家族。
fn render_onion(
    notes: &[NoteInstance],
    camera: CameraUniform,
    current_track: u32,
    onion_visible: bool,
) -> Vec<u8> {
    let (device, queue) = crate::test_gpu::shared_device();
    let mut renderer =
        NoteRenderer::new_onion_skin(&device, &queue, FORMAT, crate::GpuEpoch::INITIAL);
    renderer.set_view_state(&queue, current_track, &[], onion_visible, (1, u32::MAX));
    renderer.upload_instances(notes, &device, &queue);
    renderer.prepare_direct(camera, &queue);

    let (color, _depth, color_view, depth_view) = make_textures(
        &device,
        "velocity_onion_color",
        "velocity_onion_depth",
        W,
        H,
        FORMAT,
    );
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("velocity_onion_encoder"),
    });
    {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("velocity_onion_pass"),
            color_attachments: &[Some(color_attachment(&color_view))],
            depth_stencil_attachment: Some(depth_attachment(&depth_view)),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        renderer.draw_direct(&mut pass, true, None);
    }
    queue.submit(Some(encoder.finish()));
    read_pixels(&device, &queue, &color, W, H, "velocity_onion")
}

/// 走预览层渲染器（`note.wgsl`，无轨道语义）渲染一帧。
fn render_preview(notes: &[NoteInstance], camera: CameraUniform) -> Vec<u8> {
    let (device, queue) = crate::test_gpu::shared_device();
    let mut renderer = NoteRenderer::new(&device, &queue, FORMAT, crate::GpuEpoch::INITIAL);
    renderer.upload_instances(notes, &device, &queue);
    renderer.prepare_direct(camera, &queue);

    let (color, _depth, color_view, depth_view) = make_textures(
        &device,
        "velocity_preview_color",
        "velocity_preview_depth",
        W,
        H,
        FORMAT,
    );
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("velocity_preview_encoder"),
    });
    {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("velocity_preview_pass"),
            color_attachments: &[Some(color_attachment(&color_view))],
            depth_stencil_attachment: Some(depth_attachment(&depth_view)),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        renderer.draw_direct(&mut pass, true, None);
    }
    queue.submit(Some(encoder.finish()));
    read_pixels(&device, &queue, &color, W, H, "velocity_preview")
}

fn pixel_at(pixels: &[u8], x: u32, y: u32) -> [u8; 4] {
    let offset = ((y * W + x) * 4) as usize;
    [
        pixels[offset],
        pixels[offset + 1],
        pixels[offset + 2],
        pixels[offset + 3],
    ]
}

fn brightness(rgb: [f32; 3], velocity: u8) -> [f32; 3] {
    let t = f32::from(velocity.min(127)) / 127.0;
    let factor = MIN_BRIGHTNESS + (1.0 - MIN_BRIGHTNESS) * t;
    [rgb[0] * factor, rgb[1] * factor, rgb[2] * factor]
}

fn assert_rgb_near(actual: [u8; 4], expected: [f32; 3], tol: u8, label: &str) {
    for (channel, exp) in expected.iter().enumerate() {
        let exp_byte = (exp.clamp(0.0, 1.0) * 255.0).round() as u8;
        assert!(
            actual[channel].abs_diff(exp_byte) <= tol,
            "{label} 通道 {channel}: 实际 {} 期望 {exp_byte}（float {exp}）",
            actual[channel]
        );
    }
    assert_eq!(actual[3], 255, "{label} 必须不透明（onion 管线替换写入）");
}

/// 洋葱皮轨道实例：track_enc = 2，base = NOTE_COLOR。
fn onion_note(velocity: u8) -> NoteInstance {
    let border = encode_border_width(1, 2, velocity);
    assert_eq!(note_velocity(border), velocity.min(127));
    NoteInstance::new(0.0, KEY, 100.0, NOTE_COLOR, border)
}

/// 关闭开关：即使 velocity 位为 0 也保持原色（旧行为位精确）。
#[test]
fn disabled_keeps_base_color_regardless_of_velocity() {
    let pixels = render_onion(&[onion_note(0)], camera(false), 1, true);
    let fill = pixel_at(&pixels, FILL_X, FILL_Y);
    // 51/255 = 0.2 → Rgba8Unorm 四舍五入回 (255, 51, 51)。
    assert_eq!(&fill[..3], &[255, 51, 51], "关闭开关必须保持实例基色");
}

/// 开启开关：velocity 127 等同原色（逐位一致）。
#[test]
fn enabled_velocity_127_is_base() {
    let base = pixel_at(
        &render_onion(&[onion_note(127)], camera(false), 1, true),
        FILL_X,
        FILL_Y,
    );
    assert_eq!(
        &base[..3],
        &[255, 51, 51],
        "基准：velocity 127 关闭时也是原色"
    );

    // velocity 127：着色器 early-out，必须关闭/开启逐位一致
    let v127 = pixel_at(
        &render_onion(&[onion_note(127)], camera(true), 1, true),
        FILL_X,
        FILL_Y,
    );
    assert_eq!(
        &v127[..3],
        &base[..3],
        "velocity 127 = 100% 明度，必须与基色逐位一致"
    );
}

/// 开启开关：velocity 0 收敛到 50% 明度下限（均匀缩放，色相/饱和度不变、不灰化）。
#[test]
fn enabled_velocity_0_hits_50_percent_floor() {
    let v0 = pixel_at(
        &render_onion(&[onion_note(0)], camera(true), 1, true),
        FILL_X,
        FILL_Y,
    );
    assert_rgb_near(v0, brightness(INSTANCE_RGB, 0), 2, "velocity 0 明度下限");
    assert!(
        v0[0] > v0[1] * 4 && v0[1] > 20 && v0[1] == v0[2],
        "velocity 0 应保留色相（R≈5×G）且不丢亮度，实际 {v0:?}"
    );
}

/// 均衡性：明度随力度单调递增，各力度下 R/G 色相比例保持基色 5:1（不向灰收缩）。
#[test]
fn brightness_scales_with_velocity_and_preserves_hue() {
    let render = |velocity| {
        pixel_at(
            &render_onion(&[onion_note(velocity)], camera(true), 1, true),
            FILL_X,
            FILL_Y,
        )
    };
    let v0 = render(0);
    let v64 = render(64);
    let v127 = render(127);
    assert!(
        v0[0] < v64[0] && v64[0] < v127[0],
        "明度应随力度递增：v0={} v64={} v127={}",
        v0[0],
        v64[0],
        v127[0]
    );
    for (label, pixel) in [("v0", v0), ("v64", v64)] {
        let ratio = f32::from(pixel[0]) / f32::from(pixel[1]);
        assert!(
            (ratio - 5.0).abs() < 0.2,
            "{label} 应保持基色 R/G=5 比例（不灰化），实际 {ratio}"
        );
    }
}

/// 开启开关：velocity 64 输出介于基色与 50% 明度下限之间的中间明度。
#[test]
fn enabled_velocity_64_is_partial_brightness() {
    let base = pixel_at(
        &render_onion(&[onion_note(127)], camera(false), 1, true),
        FILL_X,
        FILL_Y,
    );
    let v0 = pixel_at(
        &render_onion(&[onion_note(0)], camera(true), 1, true),
        FILL_X,
        FILL_Y,
    );
    let v64 = pixel_at(
        &render_onion(&[onion_note(64)], camera(true), 1, true),
        FILL_X,
        FILL_Y,
    );
    assert_rgb_near(v64, brightness(INSTANCE_RGB, 64), 2, "velocity 64");
    assert!(
        v64[0] < base[0] && v64[0] > v0[0],
        "velocity 64 的 R 通道应落在下限与基色之间：base={} v64={} v0={}",
        base[0],
        v64[0],
        v0[0]
    );
}

/// 主音轨蓝色常量同样按力度缩放明度（`is_main` 分支覆盖后仍经过明度缩放）。
#[test]
fn main_track_constant_blue_respects_velocity() {
    let notes = [
        NoteInstance::new(
            0.0,
            MAIN_KEY,
            100.0,
            [1.0, 0.0, 0.0, 1.0],
            encode_border_width(1, 1, 127),
        ),
        NoteInstance::new(0.0, KEY, 100.0, NOTE_COLOR, encode_border_width(1, 1, 0)),
    ];
    // current_track = 1 ⇒ 两条都是主音轨（都被 MAIN_TRACK_COLOR 覆盖）
    let pixels = render_onion(&notes, camera(true), 1, true);
    let blue_base = pixel_at(&pixels, FILL_X, MAIN_Y);
    assert_rgb_near(
        blue_base,
        MAIN_TRACK_RGB,
        1,
        "主轨蓝 velocity 127（early-out）",
    );
    let blue_dim = pixel_at(&pixels, FILL_X, FILL_Y);
    assert_rgb_near(
        blue_dim,
        brightness(MAIN_TRACK_RGB, 0),
        2,
        "主轨蓝 velocity 0（50% 明度）",
    );
}

/// 边框色 = 明度缩放后的颜色 × 0.4（逐通道线性缩放，保持色相）。
#[test]
fn border_darkens_brightness_scaled_color() {
    let pixels = render_onion(&[onion_note(0)], camera(true), 1, true);
    let fill = pixel_at(&pixels, FILL_X, FILL_Y);
    let border = pixel_at(&pixels, 0, FILL_Y);
    let expected_border = [
        f32::from(fill[0]) / 255.0 * 0.4,
        f32::from(fill[1]) / 255.0 * 0.4,
        f32::from(fill[2]) / 255.0 * 0.4,
    ];
    assert_rgb_near(
        border,
        expected_border,
        2,
        "边框应等于明度缩放后填充色 × 0.4",
    );
    assert!(
        border[0] < fill[0],
        "边框必须比填充暗：border={:?} fill={:?}",
        border,
        fill
    );
}

/// 预览层不变色：哨兵预览与非哨兵（i2m 形态）预览实例在开关开启时逐字节不变。
#[test]
fn preview_layer_is_unchanged_by_toggle() {
    let sentinel = [NoteInstance::new_preview(0.0, KEY, 100.0, NOTE_COLOR)];
    let off = render_preview(&sentinel, camera(false));
    let on = render_preview(&sentinel, camera(true));
    assert_eq!(on, off, "哨兵预览音符不得受力度颜色开关影响");

    // 非哨兵预览（i2m 主轨预览走 NoteInstance::new + border=1，velocity 位为 0）
    let non_sentinel = [NoteInstance::new(
        0.0,
        KEY,
        100.0,
        NOTE_COLOR,
        encode_border_width(1, 0, 0),
    )];
    let off = render_preview(&non_sentinel, camera(false));
    let on = render_preview(&non_sentinel, camera(true));
    assert_eq!(
        on, off,
        "非哨兵预览实例（i2m 形态）也不得受力度颜色开关影响"
    );
    let fill = pixel_at(&on, FILL_X, FILL_Y);
    assert_eq!(&fill[..3], &[255, 51, 51], "预览实例仍为基色");
}

/// 源码拼装契约：力度明度只进入 onion 家族，不进入预览家族。
#[test]
fn velocity_shader_is_onion_only() {
    assert!(
        crate::shader::ONION_NOTE_SHADER_WGSL.contains("fn apply_velocity_brightness("),
        "横向洋葱皮必须在拼装源码中包含力度明度共享片段"
    );
    assert!(
        crate::shader::ONION_NOTE_SHADER_VERTICAL_WGSL.contains("fn apply_velocity_brightness("),
        "纵向洋葱皮必须包含力度明度共享片段"
    );
    assert!(
        !crate::shader::NOTE_SHADER_WGSL.contains("apply_velocity_brightness"),
        "预览层 note 着色器不得拼接力度明度（预览音符不变色）"
    );
    assert!(
        crate::shader::ONION_NOTE_SHADER_WGSL
            .contains("const VELOCITY_MIN_BRIGHTNESS: f32 = 0.50;"),
        "明度下限必须锁定在 0.50"
    );
}

/// 回读采样正值校验：清屏色为已知暗色，避免把背景误判为音符像素。
#[test]
fn clear_color_is_not_sampled_as_note() {
    let pixels = render_onion(&[], camera(true), 1, true);
    let bg = pixel_at(&pixels, FILL_X, FILL_Y);
    let expected = [
        (CLEAR.r * 255.0).round() as u8,
        (CLEAR.g * 255.0).round() as u8,
        (CLEAR.b * 255.0).round() as u8,
    ];
    assert_eq!(&bg[..3], &expected, "空场景应为清屏色");
}
