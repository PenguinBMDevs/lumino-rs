//! 窗口平台能力（按 `target_os` 条件编译）。

#[cfg(target_os = "windows")]
pub mod windows;
