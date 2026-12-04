//! Android 无多窗口：把对话框作为主窗口内嵌层打开。
//!
//! 不创建 winit 窗口、不创建 surface；对话框仍拥有独立 `Root`，播种逻辑
//! 与独立窗口完全复用 `window/initialize.rs`，因此 Settings / ProjectSettings
//! 等草稿语义不变。

use std::sync::Arc;

use lumino_core::storage::config::UiConfig;
use winit::window::Window;

use crate::manager::PendingDialog;
use crate::window::initialize::{seed_document_state, seed_pending_state, set_dialog_open_flags};

/// Android 默认走内嵌；桌面可用 `LUMINO_EMBEDDED_DIALOGS=1` 强制验证。
pub fn enabled() -> bool {
    cfg!(target_os = "android")
        || std::env::var_os("LUMINO_EMBEDDED_DIALOGS").is_some_and(|value| value != "0")
}

/// 打开一个内嵌对话框并挂到主窗口。
pub(crate) fn open(
    main_ui: &mut lumino_ui::Host,
    parent: &Arc<Window>,
    ui_config: &UiConfig,
    pending: &PendingDialog,
) -> Result<(), String> {
    let dialog_type = pending.dialog_type;
    if main_ui.has_embedded_dialog(dialog_type) {
        tracing::debug!("内嵌对话框已存在，忽略重复打开: {:?}", dialog_type);
        return Ok(());
    }

    let (width, height) = main_ui.viewport_physical_size();
    let host_window = lumino_ui::host::host_window(Arc::clone(parent));
    let mut dialog = main_ui.new_dialog_ui(host_window, width, height, ui_config, dialog_type);

    // 与独立窗口同一份播种函数；这里是两个不同 Host，不存在别名冲突。
    seed_document_state(&mut dialog, dialog_type, main_ui);
    seed_pending_state(&mut dialog, dialog_type, pending, main_ui);
    set_dialog_open_flags(&mut dialog, dialog_type);

    let viewport = main_ui.viewport_logical_rect();
    main_ui.attach_embedded_dialog(dialog, viewport);
    tracing::info!("内嵌对话框已打开: {:?}", dialog_type);
    Ok(())
}
