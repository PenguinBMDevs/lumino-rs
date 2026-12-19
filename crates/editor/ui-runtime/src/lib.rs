//! 原生 egui 运行时（winit + wgpu 30 + egui，**无 上一代**）。
//!
//! 运行时本体只负责「事件循环 + 窗口 + surface」：`RuntimeApp` 调用约定与
//! [`NativeWindow`] 的创建，应用层不再直接拼 winit 生命周期。
//!
//! 探针程序（`egui-runtime-probe`）演示最小可运行链路，所需的应用层依赖
//! （`lumino-ui` / `lumino-ui-egui` 等）由 `probe` 特性门控，默认构建不进依赖树：
//! `cargo run -p lumino-ui-runtime --features probe --bin egui-runtime-probe`。

#[cfg(feature = "probe")]
mod app;
mod egui_input;
/// 纯输入映射：探针与单元测试使用；默认构建不进二进制。
#[cfg(any(feature = "probe", test))]
mod input_map;
#[cfg(target_os = "windows")]
mod platform;
mod runtime;
mod window;

#[cfg(feature = "probe")]
pub use app::{NativeApp, run};
pub use egui_input::{EguiInput, InputResponse};
#[cfg(target_os = "windows")]
pub use platform::windows::setup_resize_border;
pub use runtime::{RuntimeApp, run_with_event_loop};
pub use window::{NativeWindow, WindowSpec};
