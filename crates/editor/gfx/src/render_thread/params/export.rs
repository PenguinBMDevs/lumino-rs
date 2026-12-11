//! 视频导出专属参数（预览路径不读取）。
//!
//! 背景：`RenderParams` 同时服务预览与导出，导出专属的瀑布流 / MIDITrail
//! 字段曾平铺在结构体里，两个布尔（`is_waterfall_mode` / `miditrail_enabled`）
//! 还会产生“同时为真”的歧义。这里按职责抽出 `VideoExportParams`，并用
//! `VideoExportStyle` 三选一替代双布尔。

use crate::miditrail_renderer::MiditrailViewMode;

/// 视频导出风格（与渲染线程的三种 GPU 导出路径一一对应）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum VideoExportStyle {
    /// 钢琴卷帘（默认；预览路径不读取本字段）
    #[default]
    PianoRoll,
    /// 瀑布流
    Waterfall,
    /// MIDITrail 3D
    Miditrail,
}

/// 视频导出专属参数。
///
/// 只有 `video_export/command.rs` 与三个 GPU 风格模块读取；预览渲染器
/// 不应依赖这些字段。CPU 风格（计数器 / 数据曲线 / MidiConsole）的参数
/// 由导出线程自己的配置结构持有，不经过 `RenderParams`。
#[derive(Debug, Clone)]
pub struct VideoExportParams {
    /// 当前帧走哪条导出路径
    pub style: VideoExportStyle,
    /// 瀑布流滚动速度
    pub waterfall_speed: f32,
    /// 瀑布流当前 MIDI tick 值（与 `scroll.0` 的像素位置不同）
    pub waterfall_current_tick: u32,
    /// MIDITrail 滚动速度
    pub miditrail_speed: f32,
    /// MIDITrail 视图模式（Normal / Top）
    pub miditrail_view_mode: MiditrailViewMode,
    /// MIDITrail 当前 MIDI tick 值
    pub miditrail_current_tick: u32,
    /// MIDITrail Z 方向显示距离
    pub miditrail_z_far: f32,
    /// MIDITrail 3D 音符开关（false = 平面）
    pub miditrail_3d_notes: bool,
    /// MIDITrail 光晕环动画时间基准（tick/秒；0 = 未知，渲染侧回退 120 BPM）
    pub miditrail_ticks_per_second: f32,
    /// 导出目标帧率（按键动画时间步长）
    pub fps: f32,
}

impl Default for VideoExportParams {
    fn default() -> Self {
        Self {
            style: VideoExportStyle::PianoRoll,
            waterfall_speed: 1.0,
            waterfall_current_tick: 0,
            miditrail_speed: 1.0,
            miditrail_view_mode: MiditrailViewMode::Normal,
            miditrail_current_tick: 0,
            miditrail_z_far: 7.5,
            miditrail_3d_notes: false,
            miditrail_ticks_per_second: 0.0,
            fps: 60.0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_style_is_piano_roll() {
        let p = VideoExportParams::default();
        assert_eq!(p.style, VideoExportStyle::PianoRoll);
        assert_eq!(p.fps, 60.0);
        assert_eq!(p.miditrail_z_far, 7.5);
    }
}
