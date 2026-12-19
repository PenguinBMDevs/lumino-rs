//! 文件对话框 / 消息框门面。
//!
//! API 形状刻意对齐 `rfd`（调用方几乎只需把 `rfd::X` 换成
//! `lumino_platform::dialog::X`），但只暴露本仓实际用到的能力——多出来的 builder
//! 方法只会增加 Android 占位的维护面。

use std::path::{Path, PathBuf};

/// 文件对话框（选择 / 保存 / 选目录）
#[derive(Debug, Clone, Default)]
pub struct FileDialog {
    filters: Vec<(String, Vec<String>)>,
    title: Option<String>,
    directory: Option<PathBuf>,
    file_name: Option<String>,
}

impl FileDialog {
    /// 新建文件对话框
    pub fn new() -> Self {
        Self::default()
    }

    /// 追加扩展名过滤器（`extensions` 不含点，例如 `["mid", "midi"]`）
    ///
    /// `name` 接受 `&str` 与 `String`（与 rfd 一致，调用方无需为动态标签改写法）。
    pub fn add_filter(mut self, name: impl Into<String>, extensions: &[&str]) -> Self {
        self.filters.push((
            name.into(),
            extensions.iter().map(|ext| (*ext).to_string()).collect(),
        ));
        self
    }

    /// 设置标题
    pub fn set_title(mut self, title: impl Into<String>) -> Self {
        self.title = Some(title.into());
        self
    }

    /// 设置初始目录
    pub fn set_directory(mut self, directory: impl AsRef<Path>) -> Self {
        self.directory = Some(directory.as_ref().to_path_buf());
        self
    }

    /// 设置默认文件名（保存对话框用）
    pub fn set_file_name(mut self, file_name: impl Into<String>) -> Self {
        self.file_name = Some(file_name.into());
        self
    }

    /// 选择单个文件；取消返回 `None`
    pub fn pick_file(self) -> Option<PathBuf> {
        imp::pick_file(&self)
    }

    /// 选择保存路径；取消返回 `None`
    pub fn save_file(self) -> Option<PathBuf> {
        imp::save_file(&self)
    }

    /// 选择目录；取消返回 `None`
    pub fn pick_folder(self) -> Option<PathBuf> {
        imp::pick_folder(&self)
    }
}

/// 消息框图标级别
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MessageLevel {
    /// 信息
    Info,
    /// 警告
    Warning,
    /// 错误
    Error,
}

/// 消息框按钮组合
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MessageButtons {
    /// 仅「确定」
    Ok,
    /// 「确定 / 取消」
    OkCancel,
    /// 自定义两个按钮文案（确定、取消）
    OkCancelCustom(String, String),
}

/// 消息框返回值
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MessageDialogResult {
    /// 确定
    Ok,
    /// 取消
    Cancel,
    /// 自定义按钮（携带按钮文案）
    Custom(String),
}

/// 消息框
#[derive(Debug, Clone, Default)]
pub struct MessageDialog {
    title: Option<String>,
    description: Option<String>,
    level: Option<MessageLevel>,
    buttons: Option<MessageButtons>,
}

impl MessageDialog {
    /// 新建消息框
    pub fn new() -> Self {
        Self::default()
    }

    /// 设置标题
    pub fn set_title(mut self, title: impl Into<String>) -> Self {
        self.title = Some(title.into());
        self
    }

    /// 设置正文
    pub fn set_description(mut self, description: impl Into<String>) -> Self {
        self.description = Some(description.into());
        self
    }

    /// 设置图标级别
    pub fn set_level(mut self, level: MessageLevel) -> Self {
        self.level = Some(level);
        self
    }

    /// 设置按钮组合
    pub fn set_buttons(mut self, buttons: MessageButtons) -> Self {
        self.buttons = Some(buttons);
        self
    }

    /// 显示并阻塞等待结果
    pub fn show(self) -> MessageDialogResult {
        imp::show_message(&self)
    }
}

// ── 桌面实现（rfd）────────────────────────────────────────────

#[cfg(not(target_os = "android"))]
mod imp {
    use std::path::PathBuf;

    use super::{FileDialog, MessageButtons, MessageDialog, MessageDialogResult, MessageLevel};

    /// 把门面选项转成 rfd 的 builder
    fn build(dialog: &FileDialog) -> rfd::FileDialog {
        let mut builder = rfd::FileDialog::new();

        for (name, extensions) in &dialog.filters {
            let refs: Vec<&str> = extensions.iter().map(String::as_str).collect();
            builder = builder.add_filter(name, &refs);
        }
        if let Some(title) = &dialog.title {
            builder = builder.set_title(title);
        }
        if let Some(directory) = &dialog.directory {
            builder = builder.set_directory(directory);
        }
        if let Some(file_name) = &dialog.file_name {
            builder = builder.set_file_name(file_name);
        }

        builder
    }

    pub(super) fn pick_file(dialog: &FileDialog) -> Option<PathBuf> {
        build(dialog).pick_file()
    }

    pub(super) fn save_file(dialog: &FileDialog) -> Option<PathBuf> {
        build(dialog).save_file()
    }

    pub(super) fn pick_folder(dialog: &FileDialog) -> Option<PathBuf> {
        build(dialog).pick_folder()
    }

    /// 将门面消息级别映射为 rfd 的对应级别。
    fn map_level(level: MessageLevel) -> rfd::MessageLevel {
        match level {
            MessageLevel::Info => rfd::MessageLevel::Info,
            MessageLevel::Warning => rfd::MessageLevel::Warning,
            MessageLevel::Error => rfd::MessageLevel::Error,
        }
    }

    /// 将门面按钮组合映射为 rfd 的对应组合，自定义文案逐字克隆保留。
    fn map_buttons(buttons: &MessageButtons) -> rfd::MessageButtons {
        match buttons {
            MessageButtons::Ok => rfd::MessageButtons::Ok,
            MessageButtons::OkCancel => rfd::MessageButtons::OkCancel,
            MessageButtons::OkCancelCustom(ok, cancel) => {
                rfd::MessageButtons::OkCancelCustom(ok.clone(), cancel.clone())
            }
        }
    }

    pub(super) fn show_message(dialog: &MessageDialog) -> MessageDialogResult {
        let mut builder = rfd::MessageDialog::new();

        if let Some(title) = &dialog.title {
            builder = builder.set_title(title);
        }
        if let Some(description) = &dialog.description {
            builder = builder.set_description(description);
        }
        if let Some(level) = dialog.level {
            builder = builder.set_level(map_level(level));
        }
        if let Some(buttons) = &dialog.buttons {
            builder = builder.set_buttons(map_buttons(buttons));
        }

        match builder.show() {
            rfd::MessageDialogResult::Ok => MessageDialogResult::Ok,
            rfd::MessageDialogResult::Cancel => MessageDialogResult::Cancel,
            rfd::MessageDialogResult::Custom(label) => MessageDialogResult::Custom(label),
            // rfd 的其余按钮形态（YesNo / OkCustom 等）本仓未使用，统一按「确定」处理
            _ => MessageDialogResult::Ok,
        }
    }

    // 只验证纯映射函数，不调用真实消息框入口。
    #[cfg(test)]
    mod tests {
        use super::super::{MessageButtons, MessageLevel};
        use super::{map_buttons, map_level};

        #[test]
        fn test_map_level_info() {
            assert!(matches!(
                map_level(MessageLevel::Info),
                rfd::MessageLevel::Info
            ));
        }

        #[test]
        fn test_map_level_warning() {
            assert!(matches!(
                map_level(MessageLevel::Warning),
                rfd::MessageLevel::Warning
            ));
        }

        #[test]
        fn test_map_level_error() {
            assert!(matches!(
                map_level(MessageLevel::Error),
                rfd::MessageLevel::Error
            ));
        }

        #[test]
        fn test_map_buttons_ok() {
            assert!(matches!(
                map_buttons(&MessageButtons::Ok),
                rfd::MessageButtons::Ok
            ));
        }

        #[test]
        fn test_map_buttons_ok_cancel() {
            assert!(matches!(
                map_buttons(&MessageButtons::OkCancel),
                rfd::MessageButtons::OkCancel
            ));
        }

        #[test]
        fn test_map_buttons_ok_cancel_custom_preserves_labels() {
            let buttons = MessageButtons::OkCancelCustom("加载".to_string(), "取消".to_string());
            let mapped = map_buttons(&buttons);

            match mapped {
                rfd::MessageButtons::OkCancelCustom(ok_label, cancel_label) => {
                    assert_eq!(ok_label, "加载");
                    assert_eq!(cancel_label, "取消");
                }
                _ => panic!("自定义按钮应映射为 OkCancelCustom，实际不是该变体"),
            }
        }
    }
}

// ── Android：系统文件管理器（SAF）──────────────────────────────
//
// 目标：文件选择走 Android 原生界面，同时保持 `PathBuf` 语义，让现有
// `std::fs` / Ctrl+S / 音色库扫描不改一行。做法：
// 1. `MainActivity` 申请 `MANAGE_EXTERNAL_STORAGE`（所有文件访问）；
// 2. `FilePicker.pick` 在 Rust native 线程阻塞等待 SAF 结果；
// 3. `FilePicker` 把 `content://` 解析成 `/storage/emulated/0/...` 真实路径。
//
// 未授权 / 用户取消 / URI 来自第三方云盘时返回 `None`（按取消处理），
// 并在 logcat 留下明确原因，避免静默失败。

#[cfg(target_os = "android")]
mod imp {
    use std::path::PathBuf;

    use jni::objects::{JObject, JString, JValue};
    use jni::{JavaVM, jni_sig, jni_str};

    use super::{FileDialog, MessageDialog, MessageDialogResult};

    /// Java 侧系统文件管理器桥（`android/app/src/main/java/dev/penguinbm/lumino/FilePicker.java`）。
    const MODE_OPEN: i32 = 0;
    const MODE_SAVE: i32 = 1;
    const MODE_DIR: i32 = 2;

    pub(super) fn pick_file(dialog: &FileDialog) -> Option<PathBuf> {
        pick(dialog, MODE_OPEN)
    }

    pub(super) fn save_file(dialog: &FileDialog) -> Option<PathBuf> {
        pick(dialog, MODE_SAVE)
    }

    pub(super) fn pick_folder(dialog: &FileDialog) -> Option<PathBuf> {
        pick(dialog, MODE_DIR)
    }

    fn pick(dialog: &FileDialog, mode: i32) -> Option<PathBuf> {
        let mime = dialog
            .filters
            .first()
            .and_then(|(_, extensions)| extensions.first())
            .map(|extension| mime_for(extension))
            .unwrap_or("*/*");
        let suggested = dialog.file_name.clone().unwrap_or_default();
        tracing::debug!("Android 文件选择器: mode={mode} mime={mime} 建议名={suggested:?}");

        let context = ndk_context::android_context();
        // SAFETY: `android-activity` 启动时把 JavaVM 与 Activity 写入 ndk-context，
        // 二者生命周期覆盖整个进程；本函数在 native 线程调用，指针有效。
        let vm = unsafe { JavaVM::from_raw(context.vm().cast()) };
        // `ndk-context` 的 context 是 Application；SAF 必须用 `android_main` 注入的 Activity。
        let Some(activity_ptr) = crate::android_activity() else {
            tracing::warn!("Android 文件选择器不可用：Activity 尚未注册");
            return None;
        };
        let result = vm.attach_current_thread(
            |env| -> std::result::Result<Option<PathBuf>, jni::errors::Error> {
                let activity = unsafe { JObject::from_raw(env, activity_ptr.cast()) };
                let mime = env.new_string(mime)?;
                let suggested = env.new_string(&suggested)?;
                // 走 MainActivity 的实例方法：native 线程 `FindClass` 找不到 app 类，
                // 实例方法按运行时类解析，绕开 PathClassLoader 的类加载器问题。
                let result = env.call_method(
                    &activity,
                    jni_str!("pickFile"),
                    jni_sig!("(Ljava/lang/String;Ljava/lang/String;I)Ljava/lang/String;"),
                    &[
                        JValue::Object(&mime),
                        JValue::Object(&suggested),
                        JValue::Int(mode),
                    ],
                )?;
                let value = result.l()?;
                if value.is_null() {
                    return Ok(None);
                }
                let value = unsafe { JString::from_raw(env, value.into_raw().cast()) };
                let path = value.try_to_string(env)?;
                Ok((!path.is_empty()).then(|| PathBuf::from(path)))
            },
        );
        match result {
            Ok(path) => {
                tracing::info!("Android 文件选择器返回: {path:?}");
                path
            }
            Err(error) => {
                tracing::warn!("Android 文件选择器调用失败: {error}");
                None
            }
        }
    }

    /// 扩展名 → MIME，供系统文件管理器做过滤。
    fn mime_for(extension: &str) -> &'static str {
        match extension.to_ascii_lowercase().as_str() {
            "mid" | "midi" => "audio/midi",
            "wav" => "audio/wav",
            "mp3" => "audio/mpeg",
            "ogg" => "audio/ogg",
            "flac" => "audio/flac",
            "mp4" => "video/mp4",
            "mkv" => "video/x-matroska",
            "png" => "image/png",
            "jpg" | "jpeg" => "image/jpeg",
            "json" | "lum" => "application/json",
            _ => "*/*",
        }
    }

    pub(super) fn show_message(dialog: &MessageDialog) -> MessageDialogResult {
        tracing::warn!(
            "平台能力未接入（Android）：消息框「{}」 —— {}；按「确定」返回",
            dialog.title.as_deref().unwrap_or("<无标题>"),
            dialog.description.as_deref().unwrap_or("<无正文>")
        );
        // 一律返回「确定」：对「警告后继续」「信息提示」是安全默认；
        // 对 OkCancel 型确认（如设备门控）Android 侧本来就走不到该分支。
        MessageDialogResult::Ok
    }
}

// 只验证 builder 数据结构，不调用任何真实平台入口。
#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::{FileDialog, MessageButtons, MessageDialog, MessageLevel};

    #[test]
    fn test_file_dialog_builder_adds_multiple_filters() {
        let dialog = FileDialog::new()
            .add_filter("MIDI 文件", &["mid", "midi"])
            .add_filter("音频文件", &["wav"]);

        assert_eq!(
            dialog.filters,
            vec![
                (
                    "MIDI 文件".to_string(),
                    vec!["mid".to_string(), "midi".to_string()]
                ),
                ("音频文件".to_string(), vec!["wav".to_string()]),
            ]
        );
    }

    #[test]
    fn test_file_dialog_builder_writes_title_directory_and_file_name() {
        let dialog = FileDialog::new()
            .set_title("选择文件")
            .set_directory("临时目录/输入")
            .set_file_name("未命名.mid");

        assert_eq!(dialog.title.as_deref(), Some("选择文件"));
        assert_eq!(dialog.directory, Some(PathBuf::from("临时目录/输入")));
        assert_eq!(dialog.file_name.as_deref(), Some("未命名.mid"));
    }

    #[test]
    fn test_message_dialog_default_fields_are_none() {
        let dialog = MessageDialog::new();

        assert!(dialog.title.is_none());
        assert!(dialog.description.is_none());
        assert!(dialog.level.is_none());
        assert!(dialog.buttons.is_none());
    }

    #[test]
    fn test_message_dialog_builder_writes_all_fields() {
        let dialog = MessageDialog::new()
            .set_title("注意")
            .set_description("请确认")
            .set_level(MessageLevel::Warning)
            .set_buttons(MessageButtons::OkCancel);

        assert_eq!(dialog.title.as_deref(), Some("注意"));
        assert_eq!(dialog.description.as_deref(), Some("请确认"));
        assert_eq!(dialog.level, Some(MessageLevel::Warning));
        assert_eq!(dialog.buttons, Some(MessageButtons::OkCancel));
    }
}
