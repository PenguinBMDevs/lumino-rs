//! lumino-ui 编辑器的 UI 入口 crate。
//!
//! 汇聚编辑器 UI 的各个子模块（根视图、标题栏、工具栏、右侧栏等），
//! 并对外重导出 core / editor / settings 等 crate 的核心类型。

#![allow(deprecated)]
/// 应用版本号（编译期常量）。
///
/// 关于窗口与设置「关于」页共用同一来源，避免多处 `env!` 或手写版本号漂移。
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

/// 常量集合，对外重导出 core crate 的常量。
pub mod constants {
    pub use lumino_ui_core::constants::*;
}
pub use lumino_ui_core::app_mode;
/// 本地几何与颜色类型。
pub use lumino_ui_core::geom;
/// 洋葱皮显示范围模式（工具栏下拉，随 `.lmpj` 工程持久化）
pub use lumino_ui_core::onion_skin_mode::OnionSkinMode;
pub use lumino_ui_editor as editor;
pub mod event;
/// 程序 UI 字体绑定（UI-001 egui 版：设置 → 字体字节 → egui 字体表）。
pub mod font;
pub mod host;
pub use lumino_ui_core::message;
pub mod playback;
/// Tracy 性能剖析插桩（`tracy` feature，默认零开销）
mod profiling;
pub(crate) use lumino_ui_core::resources;
pub mod root;
pub mod shape_drawer;
pub use lumino_ui_settings as settings;
/// 右侧栏模块
pub mod right_sidebar;
/// 侧边栏模块（音轨列表、路由栏等）。
pub mod sidebar;
/// 编辑器全局状态（播放、MIDI、根视图状态等）。
pub mod state;
mod statusbar;
#[cfg(test)]
mod test_helpers;
/// 编辑器标题栏模块（菜单、模式切换等）。
pub mod titlebar;
pub mod toast;
pub mod toolbar;
pub mod util;
mod view;
pub mod wgpu_render_thread;
pub use lumino_ui_core::window;

pub use host::{
    Host, NoteData, TrackNotes, build_track_note_instances, build_tracks_note_instances,
    selection_tracks_to_note_data,
};
pub(crate) use lumino_core::storage::config;
pub use root::MemoryBreakdown;
pub use root::Root;
/// 主题集合，对外重导出 core crate 的主题。
pub mod theme {
    pub use lumino_ui_core::theme::*;
}
pub(crate) use lumino_ui_core::{Message, Theme};
pub use state::root_state::CollaborationViewState;
pub use wgpu_render_thread::{
    ArrangementParams, ControlCommand, OnionParams, RenderColors, RenderInstances, RenderParams,
    RenderStats as WgpuRenderStats, RenderToggles, RollLayout, TimeBaseParams, ViewportParams,
    WgpuRenderThread,
};
