//! 瀑布流颜色口径：调色板原始字节、主音轨蓝、键盘活跃键混合。
//!
//! 与 CPU 洋葱皮不同，`KeyboardRenderer` 的目标纹理是 `Rgba8Unorm`（非 sRGB），
//! 调色板颜色以 `NoteInstance::key_color` 的字节直接写入，不做 linear→sRGB 编码。
//! 主音轨蓝 `(0.2, 0.55, 1.0)` 写入 `Rgba8Unorm` 后量化成 `(51, 140, 255)`。
//! 活跃键混合公式照抄 `KEYBOARD_SHADER::blend_key_color`：
//! `(base * (255 - 200) + overlay * 200) / 255`（整数截断）。

use lumino_extras::palette;

/// 主音轨蓝（`MAIN_TRACK_COLOR` 写入 `Rgba8Unorm` 的字节）。
pub(crate) const MAIN_TRACK_RGB: [u8; 3] = [51, 140, 255];
/// 活跃键高亮强度（`KEYCOLOR_SHADER::ACTIVE_KEY_ALPHA`）。
pub(crate) const ACTIVE_KEY_ALPHA: u32 = 200;

/// 把 f32 颜色（`current_track_color_f32` 口径）打包成 RGB 字节。
///
/// 与 `lumino_note_core::pack_key_color` 完全同式：`clamp * 255` 后截断。
pub(crate) fn pack_rgb(color: [f32; 4]) -> [u8; 3] {
    [
        (color[0].clamp(0.0, 1.0) * 255.0) as u32 as u8,
        (color[1].clamp(0.0, 1.0) * 255.0) as u32 as u8,
        (color[2].clamp(0.0, 1.0) * 255.0) as u32 as u8,
    ]
}

/// 某轨的调色板字节（与 GPU `NoteInstance.key_color` 高位一致）。
#[inline]
pub(crate) fn track_rgb(track: usize) -> [u8; 3] {
    pack_rgb(palette::current_track_color_f32(track))
}

/// RGB 字节 → 不透明内部 `0xAARRGGBB`。
#[inline]
pub(crate) const fn opaque_argb(rgb: [u8; 3]) -> u32 {
    0xFF00_0000 | ((rgb[0] as u32) << 16) | ((rgb[1] as u32) << 8) | rgb[2] as u32
}

/// 键盘活跃键混合（`base` 为 255 白键 / 0 黑键，`overlay` 为活跃色）。
#[inline]
pub(crate) fn blend_active(base: u8, overlay: [u8; 3]) -> [u8; 3] {
    let a = ACTIVE_KEY_ALPHA.min(255);
    let inv = 255 - a;
    let blend = |base_channel: u8, overlay_channel: u8| -> u8 {
        ((u32::from(base_channel) * inv + u32::from(overlay_channel) * a) / 255) as u8
    };
    [
        blend(base, overlay[0]),
        blend(base, overlay[1]),
        blend(base, overlay[2]),
    ]
}

/// 每轨颜色缓存（ARGB 与 RGB 字节各一份；主音轨覆盖在构建时固化）。
#[derive(Debug, Clone)]
pub(crate) struct WaterfallStyle {
    current_track: Option<usize>,
    colors_argb: Vec<u32>,
    colors_rgb: Vec<[u8; 3]>,
}

impl WaterfallStyle {
    /// 按当前调色板与当前轨构建缓存。
    pub(crate) fn new(track_count: usize, current_track: usize) -> Self {
        let mut style = Self {
            current_track: None,
            colors_argb: Vec::new(),
            colors_rgb: Vec::new(),
        };
        style.rebuild(track_count, current_track);
        style
    }

    /// 重建每轨颜色（调色板/轨数/当前轨变化时调用）。
    pub(crate) fn rebuild(&mut self, track_count: usize, current_track: usize) {
        let current = (current_track < track_count).then_some(current_track);
        self.current_track = current;
        self.colors_argb.clear();
        self.colors_rgb.clear();
        self.colors_argb.reserve(track_count);
        self.colors_rgb.reserve(track_count);
        for track in 0..track_count {
            let rgb = if Some(track) == current {
                MAIN_TRACK_RGB
            } else {
                track_rgb(track)
            };
            self.colors_rgb.push(rgb);
            self.colors_argb.push(opaque_argb(rgb));
        }
    }

    /// 某轨的不透明 ARGB（越界轨即时计算）。
    #[inline]
    pub(crate) fn color_argb(&self, track: usize) -> u32 {
        match self.colors_argb.get(track) {
            Some(&color) => color,
            None => opaque_argb(self.overlay_rgb(track)),
        }
    }

    /// 某轨的 RGB 字节（用于活跃键混合；越界/当前轨即时计算）。
    #[inline]
    pub(crate) fn overlay_rgb(&self, track: usize) -> [u8; 3] {
        if let Some(&rgb) = self.colors_rgb.get(track) {
            return rgb;
        }
        if Some(track) == self.current_track {
            return MAIN_TRACK_RGB;
        }
        track_rgb(track)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pack_rgb_truncates_like_note_instance() {
        assert_eq!(pack_rgb([1.0, 0.0, 0.5, 1.0]), [255, 0, 127]);
        assert_eq!(pack_rgb([0.2, 0.55, 1.0, 1.0]), [51, 140, 255]);
        assert_eq!(pack_rgb([-1.0, 2.0, f32::NAN, 1.0]), [0, 255, 0]);
    }

    #[test]
    fn active_blend_matches_shader_integer_formula() {
        // 白键 255 与 overlay (51,140,255)：
        // (255*55 + 51*200)/255 = 95, (255*55+140*200)/255 = 164, 255
        assert_eq!(blend_active(255, MAIN_TRACK_RGB), [95, 164, 255]);
        // 黑键 0：base 项为 0
        assert_eq!(blend_active(0, MAIN_TRACK_RGB), [40, 109, 200]);
        assert_eq!(blend_active(255, [0, 0, 0]), [55, 55, 55]);
        assert_eq!(blend_active(0, [0, 0, 0]), [0, 0, 0]);
    }

    #[test]
    fn style_remaps_current_track_only() {
        let style = WaterfallStyle::new(4, 1);
        assert_eq!(style.overlay_rgb(1), MAIN_TRACK_RGB);
        assert_ne!(style.overlay_rgb(0), MAIN_TRACK_RGB);
        let other = WaterfallStyle::new(4, 9);
        assert_ne!(
            other.overlay_rgb(1),
            MAIN_TRACK_RGB,
            "越界当前轨不得误染任何轨"
        );
    }
}
