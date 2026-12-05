//! Lumino 平台能力门面。
//!
//! 存在的意义只有一个：**把「桌面才有」的能力收口到一处**，让上层 UI / runner 代码
//! 不直接依赖 `rfd` / `arboard`——这两个 crate 都没有 Android 后端，直接依赖会导致
//! 整个 workspace 在 `--target aarch64-linux-android` 下编不过（且报错位置在依赖内部，
//! 排查成本高）。
//!
//! 当前覆盖：
//! - [`dialog`]：文件选择 / 保存 / 目录选择 / 消息框；
//! - [`clipboard`]：文本剪贴板读写。
//!
//! Android 侧现状（L1 里程碑）：只保证**能编译 + 行为可预期**——
//! 文件对话框返回 `None`（等同用户取消）、消息框返回 `Ok`、剪贴板返回 `Unavailable`。
//! 真正的 SAF / ClipboardManager 接入排在 L3/L4（届时只需改本 crate 的两个实现文件，
//! 上层 29 处调用点零改动）。

pub mod clipboard;
pub mod dialog;

pub use clipboard::{ClipboardError, get_text, set_text};
pub use dialog::{FileDialog, MessageButtons, MessageDialog, MessageDialogResult, MessageLevel};

/// Android `Activity` 指针（由 `android_main` 在启动时注入）。
///
/// `ndk_context::android_context().context()` 存的是 **Application**，不是 Activity；
/// 系统 `startActivityForResult` 必须由 Activity 发起，所以 `android_main` 用
/// [`android_activity::AndroidApp::activity_as_ptr`] 单独把 Activity 交进来。
#[cfg(target_os = "android")]
static ANDROID_ACTIVITY: std::sync::OnceLock<usize> = std::sync::OnceLock::new();

/// 注册当前 `Activity` 的 JNI 全局引用（`AndroidApp::activity_as_ptr()`）。
///
/// 重复调用只保留第一次；Activity 生命周期由 `android-activity` 保证覆盖进程。
#[cfg(target_os = "android")]
pub fn set_android_activity(activity: *mut std::ffi::c_void) {
    let _ = ANDROID_ACTIVITY.set(activity as usize);
}

/// 取当前 `Activity` 指针；尚未注册时返回 `None`。
#[cfg(target_os = "android")]
pub fn android_activity() -> Option<*mut std::ffi::c_void> {
    ANDROID_ACTIVITY
        .get()
        .map(|value| *value as *mut std::ffi::c_void)
}
