//! 音符颜色 / 几何风格 —— 与当前 GPU 渲染逐项对齐。
//!
//! 当前 UI 卷帘的两个事实（源码为准，不按注释猜）：
//! - 主轨 / 洋葱皮实例的 `border_width` **低 16 位固定为 1**
//!   （`note_update.rs::MAIN_TRACK_BORDER_WIDTH`、
//!   `onion_skin.rs::ONION_SKIN_BORDER_WIDTH`）；
//! - 着色器 `horiz_margin = border_px / (width*0.5)`，所以**每侧实际边框 = 2px**，
//!   注释里的“2 像素描边”指的就是这个效果。
//!
//! 颜色：shader 输出线性值到 sRGB render target（`Context` 选择 `is_srgb` 格式），
//! 因此 CPU 端必须做 linear → sRGB 编码才能与屏幕像素一致；主轨蓝
//! `(0.2, 0.55, 1.0)`、边框 `color * 0.4` 均在线性空间计算后再编码。

use lumino_extras::palette;

pub use lumino_cpu_onion::color::{
    BORDER_DARKEN_FACTOR, MAIN_TRACK_LINEAR, NOTE_BORDER_PX, srgb_decode, srgb_encode,
};

/// 预览音符 alpha。
#[allow(dead_code)]
pub const PREVIEW_ALPHA: f32 = 0.7;

/// 三个 sRGB 字节打包为 0x00RRGGBB（softbuffer 像素格式）。
#[must_use]
pub const fn pack_rgb(r: u8, g: u8, b: u8) -> u32 {
    ((r as u32) << 16) | ((g as u32) << 8) | b as u32
}

/// 线性 RGB → 打包 sRGB 像素。
#[must_use]
pub fn linear_to_pixel(rgb: [f32; 3]) -> u32 {
    pack_rgb(
        srgb_encode(rgb[0]),
        srgb_encode(rgb[1]),
        srgb_encode(rgb[2]),
    )
}

/// 线性 RGB × 系数后编码。
#[must_use]
pub fn linear_scaled_pixel(rgb: [f32; 3], factor: f32) -> u32 {
    linear_to_pixel([rgb[0] * factor, rgb[1] * factor, rgb[2] * factor])
}

/// 每轨颜色缓存（填充 / 边框）。
#[derive(Debug, Clone)]
pub struct NoteStyle {
    fill: Vec<u32>,
    border: Vec<u32>,
    /// 主轨固定蓝填充。
    pub main_fill: u32,
    /// 主轨固定蓝边框。
    pub main_border: u32,
}

impl NoteStyle {
    /// 按当前调色板构建所有音轨颜色。
    ///
    /// 与洋葱皮流一致：第 `track` 轨取 `current_track_color_f32(track)`；
    /// 主轨在渲染时强制使用固定蓝，不依赖调色板。
    #[must_use]
    pub fn new(track_count: usize) -> Self {
        let mut fill = Vec::with_capacity(track_count);
        let mut border = Vec::with_capacity(track_count);
        for track in 0..track_count {
            let color = palette::current_track_color_f32(track);
            fill.push(linear_to_pixel([color[0], color[1], color[2]]));
            border.push(linear_scaled_pixel(
                [color[0], color[1], color[2]],
                BORDER_DARKEN_FACTOR,
            ));
        }
        let main_fill = linear_to_pixel(MAIN_TRACK_LINEAR);
        let main_border = linear_scaled_pixel(MAIN_TRACK_LINEAR, BORDER_DARKEN_FACTOR);
        Self {
            fill,
            border,
            main_fill,
            main_border,
        }
    }

    /// 某轨填充色。
    #[inline]
    #[must_use]
    pub fn fill(&self, track: usize, is_main: bool) -> u32 {
        if is_main {
            self.main_fill
        } else {
            self.fill.get(track).copied().unwrap_or(self.main_fill)
        }
    }

    /// 某轨边框色。
    #[inline]
    #[must_use]
    pub fn border(&self, track: usize, is_main: bool) -> u32 {
        if is_main {
            self.main_border
        } else {
            self.border.get(track).copied().unwrap_or(self.main_border)
        }
    }
}

/// 预览音符叠色：线性空间 alpha blend 后再编码（GPU sRGB target 的同口径）。
#[must_use]
#[allow(dead_code)]
pub fn blend_preview(dst: u32, src: u32) -> u32 {
    blend_pixel(dst, src, PREVIEW_ALPHA)
}

/// 快速 70% 预览叠色（sRGB 整数近似，用于拖动 ghost/框选覆盖层）。
#[inline]
#[must_use]
pub fn blend_preview_fast(dst: u32, src: u32) -> u32 {
    let mix = |shift: u32| {
        let d = (dst >> shift) & 0xFF;
        let s = (src >> shift) & 0xFF;
        (d * 3 + s * 7) / 10
    };
    (mix(16) << 16) | (mix(8) << 8) | mix(0)
}

/// 快速半透明叠色（框选矩形用）。
#[inline]
#[must_use]
pub fn blend_overlay_fast(dst: u32, src: u32, src_weight: u32) -> u32 {
    let mix = |shift: u32| {
        let d = (dst >> shift) & 0xFF;
        let s = (src >> shift) & 0xFF;
        (d * (10 - src_weight) + s * src_weight) / 10
    };
    (mix(16) << 16) | (mix(8) << 8) | mix(0)
}

/// 线性空间 alpha blend（两端均为打包 sRGB 像素）。
#[must_use]
pub fn blend_pixel(dst: u32, src: u32, alpha: f32) -> u32 {
    let a = alpha.clamp(0.0, 1.0);
    let dr = srgb_decode(((dst >> 16) & 0xFF) as u8);
    let dg = srgb_decode(((dst >> 8) & 0xFF) as u8);
    let db = srgb_decode((dst & 0xFF) as u8);
    let sr = srgb_decode(((src >> 16) & 0xFF) as u8);
    let sg = srgb_decode(((src >> 8) & 0xFF) as u8);
    let sb = srgb_decode((src & 0xFF) as u8);
    pack_rgb(
        srgb_encode(dr + (sr - dr) * a),
        srgb_encode(dg + (sg - dg) * a),
        srgb_encode(db + (sb - db) * a),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn srgb_endpoints() {
        assert_eq!(srgb_encode(0.0), 0);
        assert_eq!(srgb_encode(1.0), 255);
        assert_eq!(srgb_decode(0), 0.0);
        assert_eq!(srgb_decode(255), 1.0);
    }

    #[test]
    fn main_track_colors_match_shader_math() {
        assert_eq!(NoteStyle::new(1).main_fill, pack_rgb(124, 196, 255));
        assert_eq!(NoteStyle::new(1).main_border, pack_rgb(80, 129, 170));
    }

    /// 快速路径是 sRGB 域整数近似，线性参考必然更亮；两者都必须落在端点之间。
    ///
    /// 两者不是同一算法：`blend_pixel` 在线性光空间插值后再编码，70% 白叠黑
    /// 得到 218；`blend_preview_fast` 直接对 sRGB 分量做 70/30 整数混合，得到
    /// 178。差异是刻意的性能取舍，这里把两个值钉住，改任何一边都会红。
    #[test]
    fn preview_blend_fast_stays_between_endpoints() {
        let black = pack_rgb(0, 0, 0);
        let white = pack_rgb(255, 255, 255);
        let fast = blend_preview_fast(black, white);
        let linear = blend_preview(black, white);
        assert!(fast > black && fast < white);
        for shift in [0u32, 8, 16] {
            assert_eq!((fast >> shift) & 0xFF, 178, "sRGB 域 70% 白");
            assert_eq!((linear >> shift) & 0xFF, 218, "线性空间 70% 白");
        }
    }

    /// 源码头是唯一事实：shader / UI 常量改了就红。
    #[test]
    fn style_constants_match_production_sources() {
        // 声明已抽到 common 前导，必须拼装后断言（与实际编译内容一致）。
        let onion = concat!(
            include_str!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../crates/editor/gfx/src/shaders/common/note_contract.wgsl"
            )),
            include_str!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../crates/editor/gfx/src/shaders/common/view_state_gate.wgsl"
            )),
            include_str!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../crates/editor/gfx/src/shaders/common/onion_note_common.wgsl"
            )),
            include_str!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../crates/editor/gfx/src/shaders/onion_note.wgsl"
            )),
        );
        assert!(onion.contains("vec3<f32>(0.2, 0.55, 1.0)"));
        assert!(onion.contains("BORDER_DARKEN_FACTOR: f32 = 0.4"));

        let note = concat!(
            include_str!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../crates/editor/gfx/src/shaders/common/note_contract.wgsl"
            )),
            include_str!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../crates/editor/gfx/src/shaders/common/note_common.wgsl"
            )),
            include_str!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../crates/editor/gfx/src/shaders/note.wgsl"
            )),
        );
        assert!(note.contains("PREVIEW_ALPHA: f32 = 0.7"));
        assert!(note.contains("BORDER_DARKEN_FACTOR: f32 = 0.4"));

        let note_update = include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../crates/editor/ui/src/host/render/separate_thread/runner/note_update.rs"
        ));
        assert!(note_update.contains("MAIN_TRACK_BORDER_WIDTH: u32 = 1"));

        let onion_skin = include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../crates/editor/ui/src/host/render/onion_skin.rs"
        ));
        assert!(onion_skin.contains("ONION_SKIN_BORDER_WIDTH: u32 = 1"));
    }
}
