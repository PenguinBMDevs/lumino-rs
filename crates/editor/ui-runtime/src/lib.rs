//! 原生 egui 运行时（winit + wgpu 30 + egui，**无 上一代**）。
//!
//! 这是 `feat/egui-native-runtime` 分支的第一块地基：用最小可运行窗口证明
//! 「winit 事件循环 + wgpu Surface + 官方 `egui-wgpu` 渲染器」这条链路可用，
//! 绘制器经 `lumino_ui_egui::render` 适配（wgpu 30 已与全工作区统一）。
//!
//! 目前为探针程序：`cargo run -p lumino-ui-runtime --bin egui-runtime-probe`。

mod app;
mod runtime;
mod window;

pub use app::{NativeApp, run};
pub use runtime::{RuntimeApp, run_with_event_loop};
pub use window::NativeWindow;
