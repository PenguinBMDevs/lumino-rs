//! 每种导出风格一个文件。
//!
//! 新增风格时只在这里挂一个模块，并在 `command::handle_video_frame_inner`
//! 增加一个早退分支；公共读回/纹理逻辑放在 `super::common`，不要复制。
//!
//! 边界：本目录只放「导出风格相关代码」。其余风格渲染器库仍在 crate 根：
//! - `note_renderer`：预览与导出共用，不能移进导出目录；
//! - `miditrail_renderer`（47 文件）/ `waterfall_renderer`（8 文件）：
//!   按 DEBT-10 模块目录上限（20 文件）留在根目录，通过 `pub use` 对外暴露。
//!
//! 例外：`midi_console` 是**独立 GPU 渲染器**（自带 device + 同步读回），
//! 由主 crate 的导出线程直接调用，不走 `command::handle_video_frame_inner`。
//! 它已在此目录下，等待 Phase 2 接入共享 `ExportPipeline` 后再成为真正的
//! 风格路径；当前保留 `lumino_gfx::midiconsole_renderer` 兼容别名。

/// MidiConsole 独立 GPU 渲染器（主 crate 导出线程直接调用）
pub mod midi_console;
pub(super) mod miditrail;
pub(super) mod piano_roll;
pub(super) mod waterfall;
