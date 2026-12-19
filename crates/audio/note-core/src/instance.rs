//! GPU 音符实例（16 字节）— 编辑器与渲染层共享的布局契约。
//!
//! 类型放在 `lumino-note-core`，避免 `ui-editor` 为了构造实例反向依赖
//! `lumino-gfx`。`gfx` 重新导出这里的类型与编码函数，字段布局仍与 wasabi
//! `NoteVertex` 严格一致。

/// 预览音符的 border_width 哨兵值。
///
/// 当 `border_width == PREVIEW_BORDER_SENTINEL` 时，FS 走预览分支
/// （70% alpha，不画边框）。
pub const PREVIEW_BORDER_SENTINEL: u32 = 0xFFFF_FFFF;

/// `border_width` 位布局（2026-12 力度颜色显示）：
///   - `bits 0..8`：边框像素宽（现有值域 0..10，`border_px` 低 8 位足够）；
///   - `bits 8..15`：MIDI 力度（7 位，0..127），供着色器换算颜色明度；
///   - `bit 15`：保留 0（与 `PREVIEW_BORDER_SENTINEL` 的 0xFFFF_FFFF 永不冲突）；
///   - `bits 16..32`：轨道深度编码 `track_idx + 1`（与旧布局完全一致）。
///
/// 轨道编码与稳定深度语义不变，既有 `>> 16` 消费者零改动；只有边框像素解码
/// 从 `& 0xFFFF` 收紧为 `& 0xFF`。
pub const NOTE_BORDER_PX_MASK: u32 = 0xFF;
/// 力度位在 `border_width` 中的起始位。
pub const NOTE_VELOCITY_SHIFT: u32 = 8;
/// 力度位掩码（7 位，0..127）。
pub const NOTE_VELOCITY_MASK: u32 = 0x7F;
/// 轨道编码在 `border_width` 中的起始位。
pub const NOTE_TRACK_ENC_SHIFT: u32 = 16;

/// 编码 `border_width`：边框像素宽（低 8 位）+ 力度（bits 8..15）+ 轨道编码（高 16 位）。
///
/// 力度超过 127 时按 127 截断；边框宽超过 255 / 轨道编码超过 65535 时截断保留低位。
#[must_use]
pub const fn encode_border_width(border_px: u32, track_enc: u32, velocity: u8) -> u32 {
    let velocity = if velocity > 127 { 127 } else { velocity };
    (border_px & NOTE_BORDER_PX_MASK)
        | ((velocity as u32) << NOTE_VELOCITY_SHIFT)
        | ((track_enc & 0xFFFF) << NOTE_TRACK_ENC_SHIFT)
}

/// 取 `border_width` 中的边框像素宽（低 8 位）。
#[must_use]
pub const fn border_px(border_width: u32) -> u32 {
    border_width & NOTE_BORDER_PX_MASK
}

/// 取 `border_width` 中的 MIDI 力度（bits 8..15，0..127）。
#[must_use]
pub const fn note_velocity(border_width: u32) -> u8 {
    ((border_width >> NOTE_VELOCITY_SHIFT) & NOTE_VELOCITY_MASK) as u8
}

/// 取 `border_width` 中的轨道编码（高 16 位，`track_idx + 1`）。
#[must_use]
pub const fn track_enc(border_width: u32) -> u32 {
    border_width >> NOTE_TRACK_ENC_SHIFT
}

/// 在既有 `border_width`（可复用的边框/轨道基础值）上写入力度位，其余位保持不变。
///
/// 用于批量构建路径（如 `InstanceTemplate`）避免每音符重新拼整字。
#[must_use]
pub const fn with_velocity(border_width: u32, velocity: u8) -> u32 {
    let velocity = if velocity > 127 { 127 } else { velocity };
    (border_width & !(NOTE_VELOCITY_MASK << NOTE_VELOCITY_SHIFT))
        | ((velocity as u32) << NOTE_VELOCITY_SHIFT)
}

/// 音符逻辑实例数据 — 16 bytes，严格对齐 wasabi `NoteVertex`
///
/// 字段布局完全复刻 wasabi（参考
/// `wasabi/src/gui/window/scene/note_list_system/notes_render_pass.rs:41-50`）：
///   - `start_length`: `[f32; 2]` — `[start, length]`，单位 tick（保留 lumino 编辑器语义）
///   - `key_color`: `u32` — 低 8 位 = MIDI key，高 24 位 = RGB（无 alpha，与 wasabi 一致）
///   - `border_width`: `u32` — 低 8 位 = 边框像素宽，bit 8..15 = MIDI 力度（7 位），
///     高 16 位 = 轨道深度编码（洋葱皮 track_idx+1，VS 据此输出稳定深度解决重叠音符闪烁；
///     预览音符恒为 0.0（最前层），主音轨与预览副本 → 主音轨区
///     `MAIN_DEPTH_REGION_BITS`，其余洋葱皮轨道 → 洋葱皮区
///     `ONION_DEPTH_REGION_BITS`；区内深度 = 区起点 + 全局源索引
///     （`chunk_start + 本地可见索引`，跨 chunk 连续），每区 5.2 亿槽位；
///     `PREVIEW_BORDER_SENTINEL` 表示预览音符）
///
/// 与 wasabi 的唯一差异：`start`/`length` 单位保留 tick（lumino 是 DAW 编辑器，
/// tick 是底层语义），其余 GPU 侧数据存放逻辑完全一致。
#[repr(C)]
#[derive(Copy, Clone, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub struct NoteInstance {
    /// `[start_tick, length_tick]`，与 wasabi `start_length` 字段名/字节对齐
    pub start_length: [f32; 2],
    /// 低 8 位 = key，高 24 位 = RGB（与 wasabi `key_color` 编码一致）
    pub key_color: u32,
    /// 边框像素宽度；`PREVIEW_BORDER_SENTINEL` 表示预览音符
    pub border_width: u32,
}

/// 将 `(key, color)` 编码为 wasabi 风格的 `key_color` u32
///
/// 低 8 位 = key，高 24 位 = RGB（每通道 8 位，无 alpha）。
#[must_use]
pub fn pack_key_color(key: u8, color: [f32; 4]) -> u32 {
    let red = (color[0].clamp(0.0, 1.0) * 255.0) as u32;
    let green = (color[1].clamp(0.0, 1.0) * 255.0) as u32;
    let blue = (color[2].clamp(0.0, 1.0) * 255.0) as u32;
    let rgb = (red << 16) | (green << 8) | blue;
    (key as u32) | (rgb << 8)
}

/// 将 `key_color` u32 解码为 `(key, rgba)`
///
/// alpha 不存于 `key_color`，恒为 1.0（与 wasabi 一致）。
#[must_use]
pub fn unpack_key_color(packed: u32) -> (u8, [f32; 4]) {
    let key = (packed & 0xFF) as u8;
    let rgb = packed >> 8;
    let red = ((rgb >> 16) & 0xFF) as f32 / 255.0;
    let green = ((rgb >> 8) & 0xFF) as f32 / 255.0;
    let blue = (rgb & 0xFF) as f32 / 255.0;
    (key, [red, green, blue, 1.0])
}

impl NoteInstance {
    /// 创建新的音符逻辑实例（普通音符）
    ///
    /// `key` 为 u8（0-255，支持 256 键，与 wasabi `NoteVertex::new` 一致）；
    /// `border_width` 低 16 位由 `calculate_border_width` 算出，主音轨所有音符
    /// 共享同一值；高 16 位为轨道深度编码（洋葱皮由 `onion_border_width` 编码，
    /// 主音轨为 0）。
    #[must_use]
    pub fn new(tick: f32, key: u8, length: f32, color: [f32; 4], border_width: u32) -> Self {
        Self {
            start_length: [tick, length],
            key_color: pack_key_color(key, color),
            border_width,
        }
    }

    /// 创建预览音符（`border_width = PREVIEW_BORDER_SENTINEL`，FS 走预览分支）
    ///
    /// `key` 为 u8（0-255，与 wasabi 一致）。
    #[must_use]
    pub fn new_preview(tick: f32, key: u8, length: f32, color: [f32; 4]) -> Self {
        Self {
            start_length: [tick, length],
            key_color: pack_key_color(key, color),
            border_width: PREVIEW_BORDER_SENTINEL,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// GPU 实例必须保持 16 字节布局（与 wasabi NoteVertex 一致）。
    #[test]
    fn note_instance_is_16_bytes() {
        assert_eq!(std::mem::size_of::<NoteInstance>(), 16);
    }

    /// key / 颜色编码往返，alpha 恒为 1。
    #[test]
    fn key_color_roundtrip() {
        let packed = pack_key_color(60, [1.0, 0.5, 0.0, 0.3]);
        // 0.5 * 255.0 = 127.5，`as u32` 截断为 127；alpha 不参与编码，解码恒为 1。
        assert_eq!(
            unpack_key_color(packed),
            (60, [1.0, 127.0 / 255.0, 0.0, 1.0])
        );
    }

    /// 预览实例使用哨兵值，普通实例保留传入的边框宽度。
    #[test]
    fn preview_uses_sentinel() {
        let preview = NoteInstance::new_preview(0.0, 64, 480.0, [1.0; 4]);
        assert_eq!(preview.border_width, PREVIEW_BORDER_SENTINEL);
        let normal = NoteInstance::new(0.0, 64, 480.0, [1.0; 4], 4);
        assert_eq!(normal.border_width, 4);
    }

    /// 位布局：边框宽（低 8 位）+ 力度（bits 8..15）+ 轨道编码（高 16 位）往返。
    #[test]
    fn border_width_layout_roundtrip() {
        let packed = encode_border_width(10, 0x1234, 127);
        assert_eq!(border_px(packed), 10);
        assert_eq!(note_velocity(packed), 127);
        assert_eq!(track_enc(packed), 0x1234);
        assert_eq!(packed >> 16, 0x1234, "轨道编码位与旧布局保持一致");
    }

    /// 预览哨兵永不与合法布局冲突：合法实例 bit 8..15 至多 0x7F，bit 15 恒 0，
    /// 不可能等于全 1 的 `PREVIEW_BORDER_SENTINEL`。
    #[test]
    fn canonical_layout_never_hits_preview_sentinel() {
        let max_track = encode_border_width(0xFF, 0xFFFF, 127);
        assert_eq!(max_track, 0xFFFF_7FFF);
        assert_ne!(max_track, PREVIEW_BORDER_SENTINEL);
    }

    /// 力度超界按 127 截断（0-127 口径），`with_velocity` 保留其余位。
    #[test]
    fn velocity_clamps_and_with_velocity_preserves_other_bits() {
        let packed = encode_border_width(2, 7, 200);
        assert_eq!(note_velocity(packed), 127);
        assert_eq!(border_px(packed), 2);
        assert_eq!(track_enc(packed), 7);

        let base = encode_border_width(1, 3, 0);
        let updated = with_velocity(base, 100);
        assert_eq!(border_px(updated), 1);
        assert_eq!(track_enc(updated), 3);
        assert_eq!(note_velocity(updated), 100);
    }
}
