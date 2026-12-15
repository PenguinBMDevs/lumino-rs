//! 视频渲染导出：读回管线、帧入口与按风格拆分的渲染路径。
//!
//! 结构（按职责，不按行数）：
//! - [`readback`]：GPU→CPU 四重缓冲读回管线（`ExportPipeline` / `StagingRing`）；
//! - [`context`]：导出运行期状态（`ExportState`）与命令上下文；
//! - [`command`]：`StartVideoExport` / `RenderVideoFrame` / inflight 推进入口；
//! - [`common`]：三种风格共用的纹理拷贝与派生索引；
//! - [`styles`]：每种导出风格一个文件（钢琴卷帘 / 瀑布流 / MIDITrail）。
//!
//! 边界：预览路径不依赖本模块。导出读回管线、2D 导出渲染器与风格渲染器
//! 统一收在 [`ExportState`] 内，`RenderFrameState` 不再携带导出字段；
//! 风格渲染器库（`note_renderer` / `waterfall_renderer` / `miditrail_renderer`）
//! 仍留在 crate 根，供预览与导出共用，不随本模块搬迁。

pub(crate) mod command;
pub(crate) mod common;
pub(crate) mod context;
pub(crate) mod readback;
/// 每种导出风格一个模块；仅 crate 内可见，`midi_console` 由 crate 根
/// 以 `midiconsole_renderer` 兼容别名对外暴露。
pub(crate) mod styles;

pub(crate) use command::{
    RenderMidiConsoleInput, advance_export_inflight, render_midi_console_frame,
    render_video_frame_command, start_video_export,
};
pub(crate) use context::{ExportState, VideoExportFrameContext, VideoExportSetupContext};
pub use readback::ExportPipeline;
