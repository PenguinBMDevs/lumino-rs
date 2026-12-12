//! Root 模块 - 应用程序根组件
//!
//! 该模块已拆分为以下子模块：
//! - `handlers`: 消息处理器主入口
//! - `collaboration`: 协作功能处理器
//! - `view`: 视图渲染
//! - `editor_ops`: 编辑器操作
//! - `state`: 状态同步（云存储快照、素材扫描、播放帧）
//! - `arrangement`: 工程走带视图（最大 tick 缓存、自动滚动、播放状态）
//! - `document`: MIDI 文档挂载（自动化 lane 重建）
//! - `memory`: 内存占用快照收集

use crate::Theme;
use crate::state::root_state::{DialogType, RootState};
use crate::{editor, right_sidebar, settings, sidebar, statusbar, toolbar, window};
use lumino_core::storage::config::UiConfig;
use lumino_midi_model::multi_port::PortSoundfontMap;

pub use lumino_ui_core::visual_state::VisualState;

/// 根组件各组件的内存占用快照（字节和计数）
#[derive(Debug, Clone, Default)]
pub struct MemoryBreakdown {
    /// 编辑器内各组件的细分
    pub editor: editor::EditorMemory,
}

mod arrangement;
mod collaboration;
mod document;
mod editor_ops;
mod file_dialog;
pub mod handlers;
mod i2m_task;
mod mask_panel;
mod material_tasks;
mod memory;
mod midi_scan;
mod mixer_dialog;
mod mixer_panel;
mod state;
pub(crate) mod video_clip_math;

/// tick → 秒（tempo 分段积分）。转出为跨 crate 单一实现，
/// 供根 crate 的视频导出计数器直接调用，避免同算法双份维护。
pub use video_clip_math::ticks_to_seconds;
mod view;

pub use editor_ops::dialog::{ProjectSettingsDialogData, ProjectSettingsSnapshot};
pub use file_dialog::{PathDialogJob, PathDialogTask};
pub use i2m_task::I2mConversionJob;
pub use material_tasks::MaterialRequests;
pub use midi_scan::MidiScanRequests;

/// 应用程序根组件
pub struct Root {
    pub(crate) sidebar: sidebar::Sidebar,
    /// 右侧栏
    pub right_sidebar: right_sidebar::RightSidebar,
    /// 全屏瀑布流播放器状态（仅在 `AppMode::Waterfall` 下渲染，铺满主界面）
    pub(crate) waterfall_player: crate::right_sidebar::piano_waterfall::WaterfallPlayerState,
    pub(crate) statusbar: statusbar::StatusBar,
    /// 工具栏
    pub toolbar: toolbar::Toolbar,
    /// 编辑器
    pub editor: editor::Editor,
    /// 音轨总览视图
    pub arrangement_view: editor::arrangement::ArrangementView,
    pub(crate) window: window::Window,
    pub(crate) settings: settings::SettingsPanel,
    /// 懒创建、跨消息复用的消息分派链（7 个处理器）。
    ///
    /// 首次分派时由 `None` 创建，之后跨消息复用，避免每条消息都重建
    /// `Box<dyn MessageHandler>` 链带来的重复堆分配。分派前用 `take` 取出，
    /// 若期间发生重入分派会自动新建临时链，不改变分派顺序与处理结果。
    pub(crate) message_router: Option<handlers::MessageRouter>,
    pub(crate) progress: Option<(String, f64)>,
    pub(crate) is_progress_window: bool,
    /// 是否为设备检查警告窗（首启 GPU 兼容性失败提示）
    pub(crate) is_device_warning_window: bool,
    /// UI 状态
    pub(crate) state: RootState,
    /// 播放状态（播放管理器、Tempo 变化、MIDI 输出等）
    pub playback: crate::state::playback_state::PlaybackState,
    /// 视觉/渲染状态（洋葱皮缓存、力度面板等）
    pub visual: lumino_ui_core::visual_state::VisualState,
    /// MIDI 连接状态（文档引用、输入连接、缓冲区、API）
    pub midi: crate::state::midi_state::MidiConnectionState,
    /// 录制状态
    pub recording: editor::recording::RecordingState,
    /// Toast 通知管理器（用于编辑拦截/操作反馈等临时通知）
    pub toast: crate::toast::ToastManager,
    /// 混音台主窗口镜像状态（是否请求打开独立窗口 + 主音量）
    pub(crate) mixer_panel: crate::root::mixer_panel::MixerPanelState,
    /// 混音台**对话框**本地状态（快照 / 滚动 / 待回放动作）
    pub(crate) mixer_dialog: crate::root::mixer_dialog::MixerDialogState,
    /// 遮罩参数面板（DRAW-010）：右键「遮罩设置…」打开
    pub(crate) mask_panel: crate::root::mask_panel::MaskPanelState,
    /// 窗口最大化/还原保护标志，阻止路由意外切换
    pub window_resize_guard: bool,
    /// 待执行的图片转 MIDI 转换（H-D1d：Root 只排队，Runner 起线程）
    pub(crate) i2m_request: Option<I2mConversionJob>,
    /// 待执行的素材后台任务（H-D1c：Root 只置位，Runner 后台扫描/导入）
    pub(crate) material_requests: MaterialRequests,
    /// 待执行的素材文件操作队列（H-D1c2：重命名/删除，Runner 后台线程执行）
    pub(crate) material_file_ops: Vec<crate::right_sidebar::MaterialFileOp>,
    /// 待执行的 MIDI 设备枚举请求（H-D1a：Root 只置位，Runner 后台枚举）
    pub(crate) midi_scan_requests: MidiScanRequests,
    /// 后台文件对话框任务队列（H-D1b：Root 只排队，Runner 起线程并注入结果）
    pub(crate) pending_path_dialog_jobs: Vec<file_dialog::PathDialogJob>,
    /// 图片转 MIDI 转换前的工具，√ 写入成功后还原
    pub(crate) i2m_restore_tool: Option<lumino_message::Tool>,
    /// 云存储 UI 状态（连接表单 / 文件浏览）
    pub cloud: crate::state::cloud_state::CloudUiState,
    /// 本地编辑临界区期间延迟的远端音符操作（防索引漂移；每帧补放）。
    ///
    /// 本地拖动/待提交/异步提交期间，远端同轨结构编辑会漂移本地索引引用，
    /// 导致拖动/提交引用错误音符。`apply_remote_note_operation` 将这些操作入队，
    /// `drain_deferred_remote_ops` 在临界区结束后按到达顺序补放。
    pub(crate) deferred_remote_ops: Vec<lumino_collaboration::types::NoteBatchOperation>,
    /// 最近打开/保存的文件（文件菜单「最近打开」子菜单数据源；最新在前）。
    ///
    /// 真源在 Runner 的 `UiConfig.recent_files`，这里只是给菜单装配用的运行时快照；
    /// 打开/保存成功、清除历史时由 Runner 推送最新列表。
    pub(crate) recent_files: Vec<lumino_core::storage::config::RecentFile>,
    /// 工程级「端口 → 音色库」映射（REND-005）。
    ///
    /// 工程数据：关闭/新建工程时随 `reset_project_settings` 归零，
    /// 打开 `.lmpj` 时由 `apply_loaded_project_metadata` 链路回填。
    /// 导出与实时合成从同一字段读取，避免“保存了但导出/试听不一致”。
    pub(crate) port_soundfonts: PortSoundfontMap,
}

/// Root 构造参数
struct RootInitParams {
    theme: String,
    ui_config: UiConfig,
    is_progress_window: bool,
    dialog_type: Option<crate::state::root_state::DialogType>,
    /// 设备检查警告窗详情文案（`Some` 时该 Root 为警告窗）
    device_warning_detail: Option<String>,
}

impl Root {
    /// Runner 侧的命令入口：推送一条 Toast。
    ///
    /// Runner 不再直接 `root_mut().toast.push(...)`；所有 UI 侧写操作走命名方法，
    /// 便于统一加脏标记 / 测试替身（T-23）。
    pub fn push_toast(
        &mut self,
        level: crate::toast::ToastLevel,
        message: impl Into<String>,
    ) -> u64 {
        self.toast.push(level, message)
    }

    /// Runner 侧的命令入口：把工程标记为已修改（自动保存恢复等场景）。
    pub fn mark_project_modified(&mut self) {
        self.editor.editor_state.data.modified = true;
    }

    /// 当前工程是否存在未保存的更改。
    ///
    /// 关闭工程 / 打开另一个工程 / 退出软件前据此决定是否弹保存确认。
    pub fn is_project_modified(&self) -> bool {
        self.editor.editor_state.data.modified
    }

    /// 把工程标记为「已保存」（清零未保存更改标记）。
    ///
    /// 保存完成 / 加载新文件 / 新建 / 关闭工程后调用，避免误弹保存确认。
    pub fn mark_project_clean(&mut self) {
        self.editor.editor_state.data.modified = false;
    }

    /// Runner 侧的命令入口：放大视图（锚定中心）。
    pub fn zoom_in(&mut self) {
        const FACTOR: f32 = 1.2;
        let view = &self.editor.editor_state.view;
        let (x, y) = (view.zoom_x * FACTOR, view.zoom_y * FACTOR);
        self.editor.set_zoom_x(x, 0.5);
        self.editor.set_zoom_y(y, 0.5);
    }

    /// Runner 侧的命令入口：缩小视图（锚定中心）。
    pub fn zoom_out(&mut self) {
        const FACTOR: f32 = 1.2;
        let view = &self.editor.editor_state.view;
        let (x, y) = (view.zoom_x / FACTOR, view.zoom_y / FACTOR);
        self.editor.set_zoom_x(x, 0.5);
        self.editor.set_zoom_y(y, 0.5);
    }

    /// Runner 侧的命令入口：重置视图缩放。
    pub fn zoom_reset(&mut self) {
        self.editor.set_zoom_x(0.1, 0.5);
        self.editor.set_zoom_y(20.0, 0.5);
    }

    /// Runner 侧的命令入口：提交当前编辑（输入框失焦 / IO 前）。
    pub fn commit_current_edit(&mut self) -> bool {
        self.editor.commit_current_edit()
    }

    /// Runner 侧的命令入口：批量载入形状。
    pub fn load_shapes(&mut self, shapes: Vec<lumino_core::shape::ShapeModel>) {
        self.editor.load_shapes(shapes);
    }

    /// Runner 侧的命令入口：协作同步开关。
    pub fn set_collab_sync_enabled(&mut self, enabled: bool) {
        self.editor
            .editor_state
            .data
            .set_collab_sync_enabled(enabled);
    }

    /// 内部构造函数（消除 new/new_progress/new_dialog 的重复代码）
    fn from_params(params: RootInitParams) -> Self {
        puffin::profile_scope!("root_from_params");
        // 使用 UI 内存标签包裹 Root 各子组件初始化，便于内存监控归因
        lumino_diagnostics::memtrace::with_tag(lumino_diagnostics::memtrace::AllocTag::Ui, || {
            let mut state = RootState::new();
            state.help_tips = lumino_ui_core::help::HelpTipsState::from_seen(
                params.ui_config.seen_help_tips.clone(),
            );
            if let Some(dt) = params.dialog_type {
                state.is_dialog_window = true;
                state.dialogs.dialog_type = dt;
            }
            state.device_warning_detail = params.device_warning_detail.clone().unwrap_or_default();

            // 应用已保存的自动滚动配置到 Editor 和 Toolbar，
            // 否则它们始终使用 AutoScrollConfig::default() 导致用户设置不生效。
            let mut editor = editor::Editor::new();
            editor.editor_state.auto_scroll = params.ui_config.auto_scroll;
            let mut toolbar = toolbar::Toolbar::new();
            toolbar.auto_scroll_mode = params.ui_config.auto_scroll.mode;

            Self {
                sidebar: sidebar::Sidebar::new(),
                right_sidebar: right_sidebar::RightSidebar::new(),
                waterfall_player:
                    crate::right_sidebar::piano_waterfall::WaterfallPlayerState::default(),
                statusbar: statusbar::StatusBar::new(),
                toolbar,
                editor,
                arrangement_view: editor::arrangement::ArrangementView::new(),
                window: window::Window::new(&params.theme),
                settings: settings::SettingsPanel::new(&params.ui_config),
                message_router: None,
                progress: None,
                is_progress_window: params.is_progress_window,
                is_device_warning_window: params.device_warning_detail.is_some(),
                state,
                playback: crate::state::playback_state::PlaybackState::new(),
                visual: lumino_ui_core::visual_state::VisualState::new(
                    params.ui_config.velocity_filter_threshold,
                    crate::editor::velocity::VELOCITY_PANEL_HEIGHT,
                ),
                midi: crate::state::midi_state::MidiConnectionState::new(),
                recording: editor::recording::RecordingState::new(),
                toast: crate::toast::ToastManager::new(),
                mixer_panel: crate::root::mixer_panel::MixerPanelState::default(),
                mixer_dialog: crate::root::mixer_dialog::MixerDialogState::default(),
                mask_panel: crate::root::mask_panel::MaskPanelState::default(),
                window_resize_guard: false,
                i2m_request: None,
                material_requests: MaterialRequests::default(),
                material_file_ops: Vec::new(),
                midi_scan_requests: MidiScanRequests::default(),
                pending_path_dialog_jobs: Vec::new(),
                i2m_restore_tool: None,
                cloud: crate::state::cloud_state::CloudUiState::default(),
                deferred_remote_ops: Vec::new(),
                recent_files: params.ui_config.recent_files.clone(),
                port_soundfonts: PortSoundfontMap::default(),
            }
        })
    }

    /// 创建新的 Root
    pub fn new(ui_config: &UiConfig) -> Self {
        let mut root = Self::from_params(RootInitParams {
            theme: ui_config.theme.clone(),
            ui_config: ui_config.clone(),
            is_progress_window: false,
            dialog_type: None,
            device_warning_detail: None,
        });
        // 同步橡皮擦行为配置到编辑器
        root.editor.set_eraser_behavior(ui_config.eraser_behavior);
        // 同步框选框显示模式
        root.editor
            .set_selection_box_mode(ui_config.selection_box_mode);
        // 同步力度过滤阈值
        root.visual.velocity_filter_threshold = ui_config.velocity_filter_threshold;
        // 应用 256 键初始配置
        if ui_config.enable_256key {
            root.editor.set_visible_key_count(256);
            root.editor.editor_state.view.key_count = 256;
        }
        // 同步播放键盘颜色配置（防止重启后配置被默认值覆盖）
        root.editor
            .set_playback_key_colors_enabled(ui_config.playback_key_colors_enabled);
        // 同步 Domino 剪贴板互粘开关（默认关闭；防止重启后配置被默认值覆盖）
        root.editor
            .editor_state
            .set_domino_clipboard_enabled(ui_config.domino_clipboard_enabled);
        // 同步自动化曲线连线粗细
        root.editor.velocity_panel.automation_line_thickness = ui_config.automation_line_thickness;
        // 同步 Tempo 面板 BPM 绘制上限
        root.editor.velocity_panel.tempo_max_bpm = ui_config.tempo_max_bpm;
        // 初始音轨 0 是指挥轨道 → 速度面板应为 Tempo 模式
        root.editor.velocity_panel.edit_mode = crate::editor::velocity::EditMode::Tempo;
        root
    }

    /// 进入「无面板」默认第一屏（主窗口启动 / 关闭工程）。
    ///
    /// 关闭所有主区域分组与导出面板，并把模式切回编辑器，保证
    /// [`Self::shows_first_screen`] 立即成立。首次点开卷帘组时恢复音轨列表。
    pub(crate) fn enter_first_screen(&mut self) {
        self.sidebar.enter_first_screen();
        self.state.current_mode = crate::titlebar::mode_toggle::AppMode::Editor;
        self.state.toggle_animation.animate_to(0.0);
    }

    /// 创建进度窗口 Root
    pub fn new_progress(theme: &str, ui_config: &UiConfig) -> Self {
        Self::from_params(RootInitParams {
            theme: theme.to_string(),
            ui_config: ui_config.clone(),
            is_progress_window: true,
            dialog_type: None,
            device_warning_detail: None,
        })
    }

    /// 创建设备检查警告窗 Root（`detail` 为已本地化的失败详情文案）
    pub fn new_device_warning(theme: &str, ui_config: &UiConfig, detail: String) -> Self {
        Self::from_params(RootInitParams {
            theme: theme.to_string(),
            ui_config: ui_config.clone(),
            is_progress_window: false,
            dialog_type: None,
            device_warning_detail: Some(detail),
        })
    }

    /// 创建对话框 Root
    pub fn new_dialog(theme: &str, dialog_type: DialogType) -> Self {
        Self::from_params(RootInitParams {
            theme: theme.to_string(),
            ui_config: UiConfig::default(),
            is_progress_window: false,
            dialog_type: Some(dialog_type),
            device_warning_detail: None,
        })
    }

    /// 创建对话框 Root（使用主窗口的标题栏配置）
    pub fn new_dialog_with_config(
        theme: &str,
        dialog_type: DialogType,
        ui_config: &UiConfig,
    ) -> Self {
        Self::from_params(RootInitParams {
            theme: theme.to_string(),
            ui_config: ui_config.clone(),
            is_progress_window: false,
            dialog_type: Some(dialog_type),
            device_warning_detail: None,
        })
    }

    /// 创建设置对话框 Root（使用主窗口的配置）
    pub fn new_settings_dialog(theme: &str, ui_config: &UiConfig) -> Self {
        let mut root = Self::from_params(RootInitParams {
            theme: theme.to_string(),
            ui_config: ui_config.clone(),
            is_progress_window: false,
            dialog_type: Some(crate::state::root_state::DialogType::Settings),
            device_warning_detail: None,
        });
        // AUD-003：设置窗打开时探测一次输出设备默认率。用户未点「刷新」时，
        // 「跟随设备」标签与只读行也有值；探测失败保持 None（显示「未知」）。
        root.settings.synth.device_sample_rate =
            lumino_midi_io::audio_devices::default_output_sample_rate(
                root.settings.synth.selected_audio_output_device.as_deref(),
            );
        root
    }

    /// 获取当前主题
    pub fn theme(&self) -> Theme {
        self.window.theme.clone()
    }

    /// 检查当前是否为音轨总览模式
    pub fn is_arrangement_mode(&self) -> bool {
        self.sidebar.is_arrangement_route()
    }

    /// 当前**编辑视图**（钢琴卷帘 / 工程走带）——编辑命令视图仲裁的唯一权威源。
    ///
    /// 所有作用于选区的编辑命令（复制/剪切/粘贴/删除/批量操作/导出）都应先经本方法
    /// 取得视图，再交给 [`lumino_ui_editor::Editor::resolve_selection`] 解析选区。
    /// **业务代码不得再自行判 `sidebar.route`**——历史上 5 处判定混用了
    /// `is_arrangement_mode()` 与裸比 `Route::Arrangement` 两种写法，是「新命令
    /// 忘记判视图 / 抄错写法」的直接来源。
    ///
    /// 注意与 `is_arrangement_mode()` 的区别：后者是**渲染布局**判定（渲染层判断
    /// 当前布局与数据源是否走带，见 `host/render/*`），两者语义相近但关注点不同，
    /// 渲染层保持独立判定，仅统一写法。
    pub fn edit_view(&self) -> lumino_ui_editor::EditView {
        if self.is_arrangement_mode() {
            lumino_ui_editor::EditView::Arrangement
        } else {
            lumino_ui_editor::EditView::PianoRoll
        }
    }

    /// 当前编辑视图的选中音符快照（视图无关，判空 = 无可操作对象）
    ///
    /// 薄封装：把「取视图 + 解析选区」两步合成一步，杜绝调用方只取视图却漏解析
    /// （或反之只解析选区却用错视图）。
    pub fn active_selection(&self) -> lumino_ui_editor::SelectionSnapshot {
        self.editor.resolve_selection(self.edit_view())
    }

    /// 获取设置面板引用
    pub fn settings(&self) -> &settings::SettingsPanel {
        &self.settings
    }

    /// 最近打开/保存的文件（文件菜单「最近打开」子菜单数据源）。
    pub fn recent_files(&self) -> &[lumino_core::storage::config::RecentFile] {
        &self.recent_files
    }

    /// 更新最近打开/保存的文件列表（Runner 在打开/保存成功、清除历史后推送）。
    pub fn set_recent_files(&mut self, files: Vec<lumino_core::storage::config::RecentFile>) {
        self.recent_files = files;
    }

    /// 当前工程的「端口 → 音色库」映射（REND-005）。
    pub fn port_soundfonts(&self) -> &PortSoundfontMap {
        &self.port_soundfonts
    }

    /// 当前文档使用到的最大 MIDI 端口（0 = 单端口；无文档时 0）。
    ///
    /// 端口音色库窗口据此决定展示到第几个端口。
    pub fn document_max_port(&self) -> u8 {
        self.editor
            .editor_state
            .data
            .document
            .as_ref()
            .map_or(0, lumino_midi_model::MidiDocument::max_port)
    }

    /// 替换工程的端口音色库映射（加载工程 / 端口音色库窗口确认）。
    ///
    /// 值变化时标记工程未保存：映射属于工程数据，改完不标脏会让 Ctrl+S
    /// 与关闭确认都误以为没有改动。加载路径随后会 `mark_project_clean`。
    pub fn set_port_soundfonts(&mut self, map: PortSoundfontMap) {
        if self.port_soundfonts == map {
            return;
        }
        self.port_soundfonts = map;
        self.editor.editor_state.data.mark_modified();
    }
}

#[cfg(test)]
mod tests;
