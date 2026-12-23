//! Root 组件状态 — 定义与子模块 re-export（子模块已迁至 lumino-ui-core）

// 保持路径不变：crate::state::root_state::Xxx 通过 core 重导出
pub use crate::state::dialog_type::DialogType;

mod dialogs;
pub use dialogs::RootDialogs;

pub use lumino_ui_core::state::{
    AboutEggState, ArchiveMidiSelectDialogState, AudioExportDialogState,
    AutosaveRecoverDialogState, BatchEditDialogState, COUNTER_DEFAULT_CSV_FORMAT,
    COUNTER_DEFAULT_TEXT, COUNTER_FULL_TEXT, CollaborationDialogState, CollaborationViewState,
    CustomPrecisionDialogState, EchoCaveState, ExportProgressDialogState, FillDivisionDialogState,
    GpuCheckOutcome, GpuCheckRetryGate, GpuCheckUiResult, GpuCheckUiState, HistoryDialogState,
    HistoryKind, HistoryStepView, LoadConfirmDialogState, MIDITRAIL_SPEED_DEFAULT,
    MIDITRAIL_VIEW_MODE_DEFAULT, MIDITRAIL_Z_FAR_DEFAULT, MIDITRAIL_Z_FAR_MAX,
    MaterialDeleteDialogState, MemoryMonitorDialogState, ProjectSettingsDialogState,
    RecoverTrackDialogState, RecoverTrackEntry, SaveConfirmDialogState, SpeedChangeDialogState,
    TempoMaxBpmDialogState, ToggleAnimationState, VideoClipState, VideoExportDialogState,
    VideoExportOverlayState,
};

use std::path::PathBuf;

use crate::app_mode::AppMode;
use crate::shape_drawer::doc::{DrawerDoc, DrawerInteraction};
use crate::state::port_soundfonts_dialog::{
    PortSoundfontsDialogState, PortSoundfontsUnsupportedDialogState,
};
use lumino_core::BrushConfig;
use lumino_core::shape::{LibraryWarning, ShapeLibrary, Stroke};
use lumino_ui_core::help::{HelpDialogState, HelpTipsState};

/// 形状抽屉窗口状态（DRAW-033B0/B1）。
///
/// B0 承载目录注入；B1 增加画布文档与交互。窗口关闭重开会得到新的
/// 空文档；库加载与持久化由 B2 接管。
///
/// 文档与交互由状态独占（不再用 `Rc<RefCell<..>>` 共享）：画布模型只读
/// `&self`，所有变更都经 `&mut self` 的动作入口，借用边界由编译器保证。
/// 不再派生 `Clone`——克隆整份状态会静默复制 undo/redo 历史且无任何调用方。
#[derive(Debug)]
pub struct ShapeDrawerState {
    /// 用户形状库目录（由 Runner 注入；空表示尚未注入）
    pub shapes_dir: PathBuf,
    /// 画布文档（工具/undo/选择都写这里）
    pub doc: DrawerDoc,
    /// 拖拽草稿与中键平移
    pub interaction: DrawerInteraction,
    /// 库（内置 + 用户）
    pub library: ShapeLibrary,
    /// 当前选中的库图形 id
    pub selected: Option<String>,
    /// 名称输入框
    pub name_input: String,
    /// 库加载 warning
    pub warnings: Vec<LibraryWarning>,
    /// 操作状态/错误提示
    pub status: Option<String>,
    /// 抽屉剪贴板（复制/粘贴 strokes）
    pub clipboard: Vec<Stroke>,
    /// 库面板宽度（可拖动分割线）
    pub panel_width: f32,
    /// 是否正在拖动库/画布分割线
    pub panel_dragging: bool,
    /// 区域色号上限（DRAW-032：由主窗口注入，15 / 16）
    ///
    /// 抽屉是独立窗口，只有自己的 Root；不能读 `editor_state.use10`（那份永远是 false）。
    pub max_colour: u8,
    /// 插入宽度（拍）
    pub insert_beats_text: String,
    /// 插入高度（key）
    pub insert_keys_text: String,
    /// 插入时保持原图比例（false = 拉伸铺满）
    pub insert_fit_contain: bool,
    /// 抽屉内缩放百分比（25–200）
    pub scale_percent_text: String,
}

impl Default for ShapeDrawerState {
    fn default() -> Self {
        Self {
            shapes_dir: PathBuf::new(),
            doc: DrawerDoc::default(),
            interaction: DrawerInteraction::default(),
            library: ShapeLibrary::with_builtins(),
            selected: None,
            name_input: "New Shape".to_string(),
            warnings: Vec::new(),
            status: None,
            clipboard: Vec::new(),
            panel_width: 250.0,
            panel_dragging: false,
            max_colour: 15,
            insert_beats_text: "4".to_string(),
            insert_keys_text: "12".to_string(),
            insert_fit_contain: false,
            scale_percent_text: "100".to_string(),
        }
    }
}

/// 事件列表拖动框选自动适配的缩放基线（选区缩小时回缩用）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EventListDragViewBaseline {
    /// 拖拽开始前的时间轴缩放（横向卷帘为 zoom_x，纵向卷帘为 Y 向时间轴 zoom_x）
    pub zoom_x: f32,
    /// 拖拽开始前的音高轴缩放（zoom_y）
    pub zoom_y: f32,
}

/// Root 组件的状态
pub struct RootState {
    /// 是否有菜单/下拉框打开（打开时不渲染预览音符）
    pub is_menu_open: bool,
    /// 对话框结果（用于独立窗口模式）
    pub dialog_result: Option<crate::host::DialogResult>,
    /// 是否是对话框窗口（用于自定义精度对话框等）
    pub is_dialog_window: bool,
    /// 是否是主窗口内的内嵌对话框 Root（Android 无多窗口）。
    ///
    /// 与 `is_dialog_window` 的区别：内嵌 Root 仍是独立 Root，
    /// 但它不拥有 winit 窗口，标题栏必须由 egui 自己画（即使配置了原生标题栏）。
    pub is_embedded_dialog: bool,
    /// 主窗口内嵌进度浮层是否可见（Android 无多窗口）。
    pub embedded_progress_visible: bool,
    /// 对话框状态集合（含当前对话框类型；T-30b 有界切片）
    pub dialogs: RootDialogs,
    /// 视频剪辑面板状态（瀑布流预览 zoom/pan）
    pub video_clip: VideoClipState,
    /// 当前应用模式（编辑器/瀑布流）
    pub current_mode: AppMode,
    /// 模式切换按钮动画状态
    pub toggle_animation: ToggleAnimationState,
    /// 画刷「绘制行为」对话框本地草稿（独立窗口编辑，Save 前不影响实际配置）
    pub brush_settings_draft: BrushConfig,
    /// 画刷「绘制行为」对话框可选音轨列表（仅普通音轨，排除指挥轨），(track_id, name)
    pub brush_settings_tracks: Vec<(usize, String)>,
    /// 设置对话框内切换主题后待全局应用的主题名。
    ///
    /// 设置面板为独立窗口 + 独立 Root，主题选择不能直接改主窗口；
    /// 在此记录后由 Runner 逐帧取走并广播到主窗口与所有对话框，
    /// 实现「切换即全局生效」而非「确认后生效」。
    pub pending_theme_apply: Option<String>,
    /// 设备检查警告窗：详情文案（构造时注入）
    pub device_warning_detail: String,
    /// 设备检查警告窗：是否勾选"不要再提示我"
    pub device_warning_suppress_checked: bool,
    /// 设备检查警告窗：用户操作结果（由 Host 取走）
    pub device_warning_action: Option<crate::window::DeviceWarningAction>,
    /// 「关于」页 logo 彩蛋状态（UI-007：晃动 / 连点计数 / 坠落消失序列）
    ///
    /// 注意：**消失标志**不在这里，而在 `lumino_ui_core::state::about_egg` 的
    /// 进程级 static 上——设置面板每次打开都会重建 RootState，面板内状态无法
    /// 承载「重开面板不再出现」的语义。
    pub about_egg: AboutEggState,
    /// 「关于」页回声洞彩蛋状态（UI-006：打字机进场 / 点击闪烁切换）
    ///
    /// 与 `about_egg` 同构放在此处而非 `SettingsPanel`：`Root::apply_settings` 是
    /// **整面板替换**，面板内的动画状态会被搬进主窗口，使主窗口为一段与它无关的
    /// 动画持续重绘。起始相位为 `Idle`（不要求逐帧驱动），打字由「菜单切到关于页」
    /// 时调用 `begin_typing` 显式装填。
    pub echo_cave: EchoCaveState,
    /// 首次使用提示状态（已读集合 + 当前提示；DRAW-038）
    pub help_tips: HelpTipsState,
    /// 形状抽屉窗口状态（DRAW-033）
    pub shape_drawer: ShapeDrawerState,
    /// 「退回抽屉」待交给抽屉窗口的回填数据（DEBT-14）
    ///
    /// 主窗口与抽屉是两个独立 Root：主窗口只把数据放在这里，Runner 每帧取走
    /// 并推给抽屉窗口（`RunnerInner::sync_shape_drawer_return`）。
    pub shape_drawer_return: Option<lumino_core::shape::DrawerInsert>,
    /// 事件列表拖动框选自动适配的缩放基线（拖拽开始前视口缩放；用于回缩）
    pub event_list_drag_view: Option<EventListDragViewBaseline>,
}

impl Default for RootState {
    fn default() -> Self {
        Self::new()
    }
}

impl RootState {
    /// 对话框开关（委托 `RootDialogs`；语义见该类型的 `apply_dialog_toggle` 文档）。
    pub(crate) fn apply_dialog_toggle(&mut self, ty: DialogType, open: bool) -> bool {
        self.dialogs.apply_dialog_toggle(ty, open)
    }

    /// 创建一个默认的根组件状态
    pub fn new() -> Self {
        puffin::profile_scope!("root_state_new");
        Self {
            is_menu_open: false,
            dialog_result: None,
            is_dialog_window: false,
            is_embedded_dialog: false,
            embedded_progress_visible: false,
            dialogs: RootDialogs::default(),
            video_clip: VideoClipState::new(),
            current_mode: AppMode::default(),
            toggle_animation: ToggleAnimationState::new(),
            brush_settings_draft: BrushConfig::new(),
            brush_settings_tracks: Vec::new(),
            pending_theme_apply: None,
            device_warning_detail: String::new(),
            device_warning_suppress_checked: false,
            device_warning_action: None,
            about_egg: AboutEggState::new(),
            echo_cave: EchoCaveState::new(),
            help_tips: HelpTipsState::default(),
            shape_drawer: ShapeDrawerState::default(),
            shape_drawer_return: None,
            event_list_drag_view: None,
        }
    }
}

/// 音频导出 UI 类型 re-export（保持兼容）
pub use lumino_message::{
    AudioBackend, AudioChannels, AudioFormat, Interpolation, ThreadingOption,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_speed_change_dialog_default() {
        let state = SpeedChangeDialogState::new();
        assert!(!state.is_open);
        assert_eq!(state.factor_input, "0.5");
    }

    #[test]
    fn test_speed_change_parse_factor_decimal() {
        let mut state = SpeedChangeDialogState::new();
        state.factor_input = "2.0".to_string();
        assert!(
            (state
                .parse_factor()
                .expect("解析 \"2.0\" 应为有效小数，返回 Some")
                - 2.0)
                .abs()
                < 0.001
        );

        state.factor_input = "0.25".to_string();
        assert!(
            (state
                .parse_factor()
                .expect("解析 \"0.25\" 应为有效小数，返回 Some")
                - 0.25)
                .abs()
                < 0.001
        );
    }

    #[test]
    fn test_speed_change_parse_factor_fraction() {
        let mut state = SpeedChangeDialogState::new();
        state.factor_input = "1/3".to_string();
        assert!(
            (state
                .parse_factor()
                .expect("解析 \"1/3\" 应为有效分数，返回 Some")
                - 1.0 / 3.0)
                .abs()
                < 0.001
        );

        state.factor_input = "3/2".to_string();
        assert!(
            (state
                .parse_factor()
                .expect("解析 \"3/2\" 应为有效分数，返回 Some")
                - 1.5)
                .abs()
                < 0.001
        );
    }

    #[test]
    fn test_speed_change_parse_factor_invalid() {
        let mut state = SpeedChangeDialogState::new();
        state.factor_input = "".to_string();
        assert!(state.parse_factor().is_none());

        state.factor_input = "-1.0".to_string();
        assert!(state.parse_factor().is_none());

        state.factor_input = "abc".to_string();
        assert!(state.parse_factor().is_none());

        state.factor_input = "1/0".to_string();
        assert!(state.parse_factor().is_none());
    }

    #[test]
    fn test_toggle_animation_default() {
        let anim = ToggleAnimationState::default();
        assert!(!anim.active);
        assert!((anim.position - 0.0).abs() < f32::EPSILON);
    }

    #[test]
    fn test_toggle_animation_animate_to() {
        let mut anim = ToggleAnimationState::new();
        anim.animate_to(1.0);
        assert!(anim.active);
        assert!((anim.target - 1.0).abs() < f32::EPSILON);
    }

    #[test]
    fn test_custom_precision_dialog_default() {
        let state = CustomPrecisionDialogState::new();
        assert!(!state.is_open);
        assert_eq!(state.divisor, "1");
        assert_eq!(state.note_value, "4");
        assert_eq!(state.tuplet_count, "1");
    }

    #[test]
    fn test_project_settings_dialog_default() {
        let state = ProjectSettingsDialogState::new();
        assert!(!state.is_open);
    }

    #[test]
    fn test_collaboration_dialog_default() {
        let state = CollaborationDialogState::new();
        assert!(!state.is_open);
    }

    #[test]
    fn test_root_state_default() {
        let state = RootState::new();
        assert!(!state.is_menu_open);
        assert!(!state.is_dialog_window);
        assert_eq!(state.dialogs.dialog_type, DialogType::None);
    }
}
