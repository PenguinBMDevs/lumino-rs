// 力度颜色显示（力度 → 亮度）共享公式。
//
// 仅供钢琴卷帘文档音符层（`onion_note` 着色器家族）使用：预览层（`note.wgsl`）
// 保持不变色。力度位位于 `border_width` 的 bits 8..15（见 `note_contract.wgsl`）。
//
// 调色策略（2026-12 第二版）：不做饱和度收缩（向 luma 混灰会让低力度音符整体
// 发灰、色相辨识度下降），改为 HSV 明度（Value）缩放——均匀乘 RGB，色相与饱和度
// 保持不变，只让力度表现为明暗：
//   brightness = mix(0.50, 1.0, velocity / 127)
//   out        = rgb * brightness
// velocity 0 → 50% 明度下限（暗但仍保有清晰色相与对比度），127 → 原色。
// 关闭开关（enabled == 0）或 velocity >= 127 时原样返回，保证既有像素位精确。

const VELOCITY_SHIFT: u32 = 8u;
const VELOCITY_MASK: u32 = 0x7Fu;
const VELOCITY_MAX: f32 = 127.0;
/// 明度下限：velocity 0 → 50% 明度，127 → 100%。
const VELOCITY_MIN_BRIGHTNESS: f32 = 0.50;

/// 从 `border_width` 取 MIDI 力度（0..127）。
fn note_velocity(border_width: u32) -> u32 {
    return (border_width >> VELOCITY_SHIFT) & VELOCITY_MASK;
}

/// 按力度缩放 RGB 明度：velocity 0 → 50% 明度，127 → 原色。
///
/// 均匀乘 RGB 只改 HSV 的 Value，色相与饱和度不变（避免低力度音符发灰）。
/// `enabled == 0`（关闭开关）或 `velocity >= 127` 时原样返回，避免无谓浮点误差。
fn apply_velocity_brightness(rgb: vec3<f32>, border_width: u32, enabled: u32) -> vec3<f32> {
    if (enabled == 0u) {
        return rgb;
    }
    let velocity = note_velocity(border_width);
    if (velocity >= 127u) {
        return rgb;
    }
    let t = f32(velocity) / VELOCITY_MAX;
    let brightness = mix(VELOCITY_MIN_BRIGHTNESS, 1.0, t);
    return rgb * brightness;
}
