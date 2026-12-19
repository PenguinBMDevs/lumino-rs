//! 对话框窗口
//!
//! 每个对话框都是独立的 winit 窗口，拥有自己的渲染上下文和 UI Host。

mod event;
pub(crate) mod initialize;
mod query;
mod reconnect;
mod redraw;
mod size;

use std::sync::Arc;

use lumino_core::{storage::config::UiConfig, tr};
use lumino_ui::host::DialogResult;
use lumino_ui::state::root_state::DialogType;
use lumino_ui_runtime::{NativeWindow, WindowSpec};
use winit::{
    dpi::LogicalSize,
    event_loop::ActiveEventLoop,
    window::{Window, WindowButtons},
};

/// 窗口创建期的**种子尺寸**（逻辑像素）
///
/// REF-001：per-type 尺寸硬编码已移除，真实尺寸在「入册后的首帧」由
/// [`DialogWindow::apply_measured_size`] 按内容测量决定（`window/size.rs`）。
///
/// 但隐藏窗口也必须有一个非零 client 面积：阶段 3 创建 `Host` 时需要它
/// 构造初始 viewport；`NativeWindow` 的 0×0 兜底只在极端首帧生效。
///
/// 该值**不会**被用户看到（窗口 `visible=false`，测量完成前不显示）；
/// 只作为测量不可用时的回退尺寸。
pub const SEED_DIALOG_SIZE: LogicalSize<f32> = LogicalSize::new(640.0, 480.0);

/// 种子尺寸的 `WindowSpec` 视图（与 [`SEED_DIALOG_SIZE`] 保持同源）。
const SEED_DIALOG_SIZE_U32: LogicalSize<u32> = LogicalSize::new(
    SEED_DIALOG_SIZE.width as u32,
    SEED_DIALOG_SIZE.height as u32,
);

/// 对话框窗口
///
/// 每个对话框都是独立的窗口，有自己的渲染上下文和 UI 生命周期。
pub struct DialogWindow {
    native: NativeWindow,
    ui: Option<lumino_ui::Host>,
    /// egui 输入 / 输出桥（`Host` 建好后创建；与 Host 共用同一个 ctx）
    egui_input: Option<lumino_ui_runtime::EguiInput>,
    pub(crate) dialog_type: DialogType,
    should_close: bool,
    result_data: Option<DialogResult>,
    /// 主窗口引用：用于取工作区（尺寸上限）与居中定位
    parent: Option<Arc<Window>>,
    /// 是否已完成「测量定尺寸 + 显示」（REF-001：只做一次）
    sized: bool,
}

impl DialogWindow {
    /// 获取对话框类型（供 Runner 在不引入 dialog crate 内部可见性前提下判断）
    pub fn dialog_type(&self) -> DialogType {
        self.dialog_type
    }
}

impl DialogWindow {
    /// 创建新的隐藏对话框窗口与 GFX 上下文（UI 在下一帧初始化）
    ///
    /// 将原本一次性的阻塞初始化拆分为多阶段：
    /// 窗口 + GFX 创建 → UI 初始化 → **测量定尺寸** → 显示窗口。
    /// 这样可以避免在 `about_to_wait` 单帧中阻塞事件循环 900ms+。
    ///
    /// REF-001：本函数不再声明 per-type 尺寸——真实尺寸在「入册后的首帧」由
    /// [`DialogWindow::apply_measured_size`] 按内容测量决定；这里只用一个统一的
    /// 隐藏期种子尺寸（见 [`SEED_DIALOG_SIZE`]）。保留的 per-type 元数据只有
    /// 标题、可缩放性与 UI-004 的按钮掩码。
    pub fn new(
        event_loop: &ActiveEventLoop,
        dialog_type: DialogType,
        parent_window: Option<&Arc<Window>>,
        ui_config: &UiConfig,
    ) -> Result<Self, String> {
        // 安全网：Android 的 winit 只有单窗口，`create_window` 返回的是共享
        // Activity 的假窗口（WindowId 相同），继续创建会让主窗口事件串进
        // 对话框。内嵌分支已在上层拦截，这里只防止绕过路径。
        if cfg!(target_os = "android") {
            return Err("Android 不支持独立对话框窗口，应走内嵌对话框".to_string());
        }
        puffin::profile_scope!("dialog_init_phase_window");
        let spec = dialog_window_spec(dialog_type, ui_config)
            .ok_or_else(|| format!("不能创建 {dialog_type:?} 类型的对话框窗口"))?;
        #[cfg(target_os = "windows")]
        let resizable = spec.resizable;
        let native = NativeWindow::create_with(event_loop, spec)
            .map_err(|e| format!("创建对话框窗口失败: {e}"))?;

        #[cfg(target_os = "windows")]
        if resizable && !ui_config.use_native_titlebar {
            lumino_ui_runtime::setup_resize_border(&native.window)?;
        }

        Ok(Self {
            native,
            ui: None,
            egui_input: None,
            dialog_type,
            should_close: false,
            result_data: None,
            parent: parent_window.cloned(),
            sized: false,
        })
    }
}

/// 窗口创建期的 per-type 元数据：标题与可缩放性
///
/// REF-001 之后只保留这两项（尺寸改为统一的 [`SEED_DIALOG_SIZE`] 种子 + 内容测量）。
///
/// `DialogType::None` 不是可创建的对话框：返回 `None`，由 [`DialogWindow::new`]
/// 转成显式错误。这里不用 `unreachable!`——调用方来自 Runner 的待开队列，
/// 一旦状态错位，让窗口创建失败并记录原因，比在 UI 线程 panic 安全。
fn dialog_chrome_metadata(dialog_type: DialogType) -> Option<(&'static str, bool)> {
    Some(match dialog_type {
        DialogType::None => return None,
        DialogType::CustomPrecision => (tr!("自定义贴合"), false),
        DialogType::Collaboration => (tr!("多人协作"), false),
        DialogType::LoadConfirm => (tr!("加载大文件"), false),
        DialogType::ProjectSettings => (tr!("工程设置"), true),
        DialogType::Settings => (tr!("设置"), true),
        DialogType::SpeedChange => (tr!("变速"), false),
        DialogType::MaterialDelete => (tr!("删除素材"), false),
        DialogType::TempoMaxBpm => (tr!("自定义 BPM 上限"), false),
        DialogType::BatchEdit => (tr!("批量编辑"), true),
        DialogType::ExportProgress => (tr!("音频导出"), false),
        DialogType::VideoExport => (tr!("视频导出"), false),
        DialogType::MemoryMonitor => (tr!("内存占用详情"), false),
        DialogType::RecoverTrack => (tr!("找回删除音轨"), true),
        DialogType::ArchiveMidiSelect => (tr!("选择要加载的文件"), false),
        DialogType::SaveConfirm => ("Lumino", false),
        DialogType::AutosaveRecover => (tr!("恢复自动保存"), false),
        DialogType::CloudConnect => (tr!("连接云存储"), false),
        DialogType::CloudBrowser => (tr!("云存储文件"), true),
        DialogType::CloudNotice => (tr!("云存储提醒"), false),
        DialogType::BrushSettings => (tr!("画刷绘制行为"), false),
        DialogType::DrawSettings => (tr!("音符画设置"), false),
        DialogType::Help => (tr!("帮助"), true),
        DialogType::About => (tr!("关于"), false),
        DialogType::ShapeDrawer => (tr!("形状抽屉"), true),
        DialogType::History => (tr!("撤销历史"), true),
        DialogType::PortSoundfonts => (tr!("端口音色库"), false),
        DialogType::PortSoundfontsUnsupported => (tr!("端口音色库未生效"), false),
        DialogType::Mixer => (tr!("混音台"), true),
    })
}

/// 对话框元数据 + 主窗标题栏配置 → 运行时窗口规格。
fn dialog_window_spec(dialog_type: DialogType, ui_config: &UiConfig) -> Option<WindowSpec> {
    let (title, resizable) = dialog_chrome_metadata(dialog_type)?;
    Some(WindowSpec {
        title: title.to_owned(),
        inner_size: SEED_DIALOG_SIZE_U32,
        min_inner_size: None,
        visible: false,
        resizable,
        maximized: false,
        position: None,
        // UI-004：视频导出对话框内容为固定布局，去掉最大化能力（保留关闭/最小化）；
        // 其他对话框保持现状（默认全按钮）。Linux（X11/Wayland）不实现按钮掩码，
        // 但 `resizable=false` 的尺寸约束在那边仍然生效。
        enabled_buttons: Some(if matches!(dialog_type, DialogType::VideoExport) {
            WindowButtons::CLOSE | WindowButtons::MINIMIZE
        } else {
            WindowButtons::all()
        }),
        // 弹窗跟随主窗口的标题栏配置；系统模式下不绘制自制标题栏。
        native_titlebar: ui_config.use_native_titlebar,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// H-E2：`None` 不是可创建的对话框，必须走显式错误路径而不是 panic。
    #[test]
    fn dialog_chrome_metadata_rejects_none() {
        assert!(
            dialog_chrome_metadata(DialogType::None).is_none(),
            "None 必须返回 None，由 DialogWindow::new 转成 Err"
        );
    }

    /// 代表性类型仍返回标题与可缩放性（防止整个函数被误改成恒 None）。
    #[test]
    fn dialog_chrome_metadata_returns_metadata_for_real_dialogs() {
        let (title, resizable) =
            dialog_chrome_metadata(DialogType::Settings).expect("Settings 必须可创建");
        assert!(!title.is_empty(), "标题不得为空");
        assert!(resizable, "设置窗口应可缩放");
    }

    /// 隐藏建窗、种子尺寸、按钮掩码与标题栏配置通过统一 WindowSpec 传递。
    #[test]
    fn dialog_window_spec_carries_hidden_seed_and_video_buttons() {
        let config = UiConfig::default();
        let video =
            dialog_window_spec(DialogType::VideoExport, &config).expect("VideoExport 必须可创建");
        assert_eq!(video.inner_size, SEED_DIALOG_SIZE_U32);
        assert!(!video.visible, "对话框测量前必须保持隐藏");
        assert!(!video.resizable);
        assert_eq!(
            video.enabled_buttons,
            Some(WindowButtons::CLOSE | WindowButtons::MINIMIZE)
        );
        assert!(!video.native_titlebar);

        let settings =
            dialog_window_spec(DialogType::Settings, &config).expect("Settings 必须可创建");
        assert!(settings.resizable);
        assert_eq!(settings.enabled_buttons, Some(WindowButtons::all()));
    }
}
