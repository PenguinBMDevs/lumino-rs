use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::AtomicBool;
use winit::event_loop::ControlFlow;
use winit::window::WindowId;

use super::dialog_manager::DialogManager;
use super::file_handler::FileHandler;
use super::lifecycle::midi::MidiOutputRetry;
use super::midi_handler::MidiHandler;
use super::midi_manager::MidiManager;
use super::progress_manager::ProgressManager;
use super::window_manager::WindowManager;
use crate::services::collaboration_service::CollaborationService;
use crate::services::file_service::FileService;
use crate::storage;

pub use lumino_midi_loader::ParsedMidi;

// ── 子模块 ──────────────────────────────────────────────────────────────

mod collab;
mod crash_log;
mod device_scan;
mod i2m;
mod lgs_reconnect;
mod material;
mod path_dialogs;
mod pending_close;
mod persist;
mod reconnect;
mod session;
mod test;
mod window;

pub(crate) use collab::CollaborationStatus;
pub(crate) use pending_close::PendingCloseAction;
pub(crate) use session::SessionTracker;
pub(crate) use test::TestModeState;

// ── 错误类型 ────────────────────────────────────────────────────────────

/// Runner 初始化错误
#[derive(Debug, thiserror::Error)]
pub enum InitError {
    #[error("{}: {}", lumino_core::i18n::tr("存储初始化失败"), .0)]
    Storage(#[from] std::io::Error),
    #[error("{}: {}", lumino_core::i18n::tr("窗口初始化失败"), .0)]
    Window(String),
    #[error("{}: {}", lumino_core::i18n::tr("云存储初始化失败"), .0)]
    Cloud(#[from] lumino_cloud::CloudError),
}

// ── Runner 顶层结构 ─────────────────────────────────────────────────────

#[derive(Default)]
pub struct Runner {
    pub(crate) inner: Option<RunnerInner>,
    pub(crate) init_error: Option<InitError>,
    pub(crate) test_config: Option<crate::cli::TestConfig>,
    pub(crate) log_memory_usage: bool,
    /// 设备检查警告窗（等待用户选择期间存在；此时 `inner` 尚未初始化）
    pub(crate) device_warning: Option<super::device_warning::DeviceWarningWindow>,
    /// 检查阶段提前加载的只读 Storage（供 `init_inner` 复用，避免重复读盘）
    pub(crate) pending_storage: Option<storage::Storage>,
    /// 需要写入状态栏的启动提示（GPU 静默失败路径）
    pub(crate) pending_status_hint: Option<String>,
    /// 待持久化的 GPU 检测缓存（用户选择「放我进去」时写入）
    pub(crate) pending_gpu_cache: Option<(Option<String>, bool)>,
    /// REND-019 PR-C：进行中的 GPU 重连会话（None = 无重连）
    pub(crate) reconnect: Option<crate::runner::reconnect::ReconnectSession<lumino_gfx::SharedGpu>>,
    /// REND-019 R3 反馈：重连完成后「GPU 重连中…」提示的清除时刻
    /// （恢复后额外保留 1 秒再清除；由 `step_status_clear` 每帧检查）
    pub(crate) status_clear_at: Option<std::time::Instant>,
    /// Android：是否处于「suspended 之后」——区分「真·回前台」与「启动期重复 resumed」。
    ///
    /// 一次启动里 Android 可能连发两次 `resumed`（onSurfaceCreated 与 onResume）。若第二次也走
    /// `restart_window`，会把刚建好的窗口/表面/Host 整个 drop（实测 wgpu 全部 Destroy +
    /// Activity 变 invisible）——表现就是「打开即退」。
    pub(crate) suspended_since_resume: bool,
}

// ── 领域状态 ────────────────────────────────────────────────────────────

/// 窗口与 UI 状态
pub(crate) struct WindowState {
    pub(crate) window: WindowManager,
    pub(crate) storage: storage::Storage,
    pub(crate) needs_window_restart: bool,
    pub(crate) dialog_manager: DialogManager,
    pub(crate) progress: ProgressManager,
    /// 云传输（上传/下载）进度悬浮窗口（覆盖在云浏览对话框上）
    pub(crate) cloud_progress: super::cloud_progress::CloudProgressManager,
    /// 云传输进度发送端（后台线程推送阶段进度）
    pub(crate) cloud_progress_tx: tokio::sync::mpsc::UnboundedSender<(String, f64)>,
    pub(crate) progress_cb: lumino_midi_loader::loader::ProgressCallback,
    /// 视频导出进度接收器（(message, progress, total_frames, render_fps, elapsed_secs)）
    #[allow(clippy::type_complexity)]
    pub(crate) export_progress_rx:
        Option<tokio::sync::mpsc::UnboundedReceiver<(String, f64, u64, f64, f64)>>,
    /// 视频导出预览帧接收器（RGBA 像素数据）
    pub(crate) video_preview_rx: Option<tokio::sync::mpsc::UnboundedReceiver<(Vec<u8>, u32, u32)>>,
    /// 视频导出取消标志（后台线程通过此标志检测用户取消）
    pub(crate) video_export_cancel: Arc<AtomicBool>,
    /// 视频导出 TDR 取消标志（R5-b 补强：重连流水线置位；与用户取消区分——
    /// 收尾按「失败」上报 UI（弹错误），而非静默「已取消」）
    pub(crate) video_export_tdr_cancel: Arc<AtomicBool>,
    /// 视频导出运行标志（DEBT-07 #124：导出入口守卫，防可重入；线程 RAII 复位）
    pub(crate) video_export_running: Arc<AtomicBool>,
    /// 音频导出控制（暂停/中止，跨线程共享）
    pub(crate) audio_export_control: Option<Arc<lumino_export::audio::control::AudioExportControl>>,
}

/// MIDI 相关状态
pub(crate) struct MidiState {
    pub(crate) midi: MidiManager,
    /// 设备枚举的请求-注入服务（H-D1a：Root 只置请求位，枚举在本服务执行）
    pub(crate) device_scan: crate::runner::device_scan::DeviceScanService,
    pub(crate) current_midi: Option<Arc<ParsedMidi>>,
    pub(crate) current_midi_source: Option<std::path::PathBuf>,
    pub(crate) midi_handler: MidiHandler,
    /// 云端来源（从云面板下载的 .lmpj 工程：连接 id + 远程路径）。
    /// 覆盖保存后自动上传回原远程路径；打开新文件/关闭工程时清空。
    pub(crate) cloud_source: Option<CloudSource>,
    /// 当前文档的 EOT / 悬挂音符诊断（导入时填充；导出前用于「缺 EOT」提示）。
    pub(crate) timing_report: lumino_midi_loader::LoadTimingReport,
}

/// 云端来源记录：定位"文件从哪里下载的"，供保存后自动回传
#[derive(Debug, Clone)]
pub(crate) struct CloudSource {
    /// 云连接 ID
    pub(crate) conn_id: String,
    /// 云端原始路径（含文件名）
    pub(crate) remote_path: String,
}

/// 文件操作状态
pub(crate) struct FileState {
    pub(crate) file_handler: FileHandler,
    pub(crate) file_service: FileService,
    /// 路径对话框在飞任务（H-D1b：Root 只排队，线程在本服务）
    pub(crate) path_dialogs: crate::runner::path_dialog::PathDialogService,
    pub(crate) pending_load_path: Option<std::path::PathBuf>,
    /// 用户从「打开」对话框选中的原始路径（压缩包 = 压缩包本身，不是解压临时文件）。
    ///
    /// 只在加载成功后消费并写入「最近打开」；导入 / 自动保存恢复 / 云下载 / 命令行
    /// 加载都不设置它，避免污染历史。
    pub(crate) pending_open_path: Option<std::path::PathBuf>,
}

/// 协作功能状态
pub(crate) struct CollabState {
    pub(crate) collaboration_status: CollaborationStatus,
    pub(crate) collaboration_service: CollaborationService,
    pub(crate) last_collab_sync: Option<std::time::Instant>,
    /// 协作服务器地址（用于工程文件同步 HTTP 请求）
    pub(crate) server_host: String,
    /// 协作服务器端口
    pub(crate) server_port: u16,
    /// 上一次实际发送的鼠标状态（含内容坐标、滚动、缩放），用于变更检测以抑制
    /// 无变化的重复发送（避免热路径日志洪泛与无谓带宽占用）
    pub(crate) last_sent_mouse: Option<LastSentMouse>,
}

/// 上一次发送的鼠标状态快照（用于变更检测）
#[derive(Debug, Clone, Copy)]
pub(crate) struct LastSentMouse {
    /// 内容空间坐标 X
    pub(crate) x: f32,
    /// 内容空间坐标 Y
    pub(crate) y: f32,
    /// 滚动偏移 X
    pub(crate) scroll_x: f32,
    /// 滚动偏移 Y
    pub(crate) scroll_y: f32,
    /// 缩放 X
    pub(crate) zoom_x: f32,
    /// 缩放 Y
    pub(crate) zoom_y: f32,
}

/// 测试与调试状态
pub(crate) struct TestState {
    pub(crate) test_mode_state: Option<TestModeState>,
    pub(crate) log_memory_usage: bool,
    pub(crate) last_memory_log: Option<std::time::Instant>,
}

// ── RunnerInner：聚合所有子状态 ─────────────────────────────────────────

pub(crate) struct RunnerInner {
    pub(crate) window_state: WindowState,
    pub(crate) midi_state: MidiState,
    pub(crate) file_state: FileState,
    /// 素材扫描 / 导入在飞任务（H-D1c）
    pub(crate) material: crate::runner::material::MaterialService,
    /// 图片转 MIDI 在飞任务（H-D1d）
    pub(crate) i2m: crate::runner::i2m::I2mService,
    pub(crate) collab_state: CollabState,
    pub(crate) test_state: TestState,
    pub(crate) session_tracker: SessionTracker,
    /// 云存储管理器（后台线程锁内执行耗时操作）
    pub(crate) cloud: std::sync::Arc<std::sync::Mutex<lumino_cloud::CloudManager>>,
    /// 云连接无锁快照（DEBT-06 #123）：UI 只读，后台操作完成后发布，
    /// UI 永不等待跨网络 IO 的业务锁。
    pub(crate) cloud_status:
        std::sync::Arc<std::sync::RwLock<crate::runner::cloud::CloudStatusSnapshot>>,
    /// 云入口意图（记录用户从哪里进入，连接成功后按意图打开对应面板）
    pub(crate) cloud_intent: Option<crate::runner::cloud::CloudIntent>,
    /// 断连提醒面板是否已弹出（每次会话只弹一次）
    pub(crate) cloud_alert_shown: bool,
    /// 找回删除音轨对话框的待填充条目列表
    ///
    /// 用户请求打开对话框时，Runner 先扫描缓存目录得到条目列表存于此字段，
    /// 在 `about_to_wait` 中检测对话框 UI 就绪后填充并清空。对话框分帧
    /// 初始化（窗口 → GFX → UI）导致打开请求与 UI 就绪之间有数帧延迟，
    /// 此字段作为缓冲。
    pub(crate) pending_recover_track_entries:
        Option<Vec<lumino_ui::event::window::track::RecoverTrackEntryPayload>>,
    /// 本地保存进行中标志（异步保存任务开始时置 true，结束置 false）。
    /// 保存期间禁止关闭软件，关闭请求转为 `pending_close` 延迟处理。
    pub(crate) saving: std::sync::Arc<AtomicBool>,
    /// 云端上传进行中标志（保存到云/自动回传期间置 true）
    pub(crate) cloud_saving: std::sync::Arc<AtomicBool>,
    /// 关闭/打开/退出操作被保存确认对话框挂起时的待执行动作。
    ///
    /// 用户在工程有未保存更改时触发「关闭工程 / 打开另一个工程 / 新建 / 退出」
    /// 或点击窗口关闭按钮，Runner 会先弹出保存确认对话框，并将本动作暂存；
    /// 待用户在对话框中选择「保存 / 关闭（放弃）」后执行，选择「取消」则清空。
    pub(crate) pending_close_action: Option<PendingCloseAction>,
    /// 保存确认对话框选择「保存」后，是否在执行保存完成后继续挂起的关闭动作。
    ///
    /// 仅当 `pending_close_action.is_some()` 且用户选择「保存」时为 true；
    /// 保存任务完成后（`handle_save_completed`）据此继续原动作。
    pub(crate) run_pending_after_save: bool,
    /// 手动 GPU 检测会话状态（唯一真源：在飞 / 冷却 / 会话锁定 + 最近一次结果）。
    ///
    /// 设置面板只是它的投影——面板每次打开都会重建，故瞬态不能放面板内。
    /// 检测结果只在兼容性页可见时保留，离开该页由 `clear_result` 作废。
    pub(crate) gpu_check: crate::runner::gpu_check::GpuCheckState,
    /// 已灌注 GPU 检测状态的设置对话框窗口。
    ///
    /// 用来识别「设置对话框被重开」：窗口 id 变化即重新灌注一次（含 `Running` 与
    /// 冷却 / 锁定）。关窗后置 `None`；重开时面板落在常规页，上一次结果按
    /// 「只在兼容性页驻留」的规则被作废，冷却 / 锁定与在飞状态照常重放。
    pub(crate) gpu_check_ui_window: Option<WindowId>,
    /// #127：播放输出创建失败后的自愈重试状态（启动即失败时立即武装）。
    pub(crate) midi_output_retry: MidiOutputRetry,
    /// GPU 缓冲状态上次轮询时刻（250ms 节流，避免每帧取快照）。
    pub(crate) gpu_stats_last_poll: std::time::Instant,
    /// 周期自动保存下一次触发时刻（由 `autosave_tick` 维护，`control_flow` 合并唤醒）。
    pub(crate) autosave_next: Option<std::time::Instant>,
    /// 周期自动保存写入任务进行中标志（防上轮写入与本轮快照重叠）。
    pub(crate) autosave_in_flight: std::sync::Arc<AtomicBool>,
    /// 退出时若自动保存仍在飞，标记“完成后删除”，避免正常退出留下过期文件。
    pub(crate) autosave_cleanup_pending: std::sync::Arc<AtomicBool>,
    /// 正在进行的自动保存恢复（主/备份候选；加载成功或失败后消费）。
    pub(crate) autosave_recovery: Option<crate::runner::menu::file::auto_save::AutosaveRecovery>,
    /// 自动保存写入失败标记（后台任务置位，主线程每会话提示一次）。
    pub(crate) autosave_failed: std::sync::Arc<AtomicBool>,
    /// 自动保存失败提示是否已显示（每会话只提示一次）。
    pub(crate) autosave_notice_shown: bool,
    /// 启动提示延迟到首帧之后，避免原生模态框在窗口绘制前阻塞事件循环。
    pub(crate) startup_prompt_at: Option<std::time::Instant>,
    /// 启动时待处理的崩溃日志提示。
    pub(crate) pending_crash_notice: bool,
    /// 启动时待处理的自动保存恢复提示。
    pub(crate) pending_autosave_prompt: bool,
    /// 应用内恢复对话框已弹出、等待用户选择（DEBT-12）。
    ///
    /// 与 `pending_autosave_prompt` 的区别：后者是「还没弹」，本字段是「已弹出、
    /// 结果未回」。退出清理必须两者都检查，否则会在用户决策前删掉文件。
    pub(crate) autosave_prompt_pending: bool,
    /// 恢复询问被用户关闭（未做决定）：正常退出必须**保留**自动保存文件。
    ///
    /// 误关窗口不该等于「放弃恢复」——否则关窗 + 正常退出会把用户唯一一份
    /// 崩溃前内容删掉，下次启动再也看不到候选。
    pub(crate) autosave_preserve_on_exit: bool,
    /// 主自动保存文件是否「本会话已确认可信」（DEBT-12）。
    ///
    /// 只有可信的 main 才允许在下次写入前轮换为 backup；损坏的 main 在改名
    /// `*-lost-*` 时同步置 false，防止覆盖有效备份。
    pub(crate) autosave_main_trusted: Arc<AtomicBool>,
    /// 「退回抽屉」待回填的数据（DEBT-14）
    ///
    /// 主窗口只把 payload 放进自己的 RootState；Runner 每帧取走，抽屉窗口
    /// 未打开时先暂存在这里并触发打开，窗口就绪后推给它。
    pub(crate) pending_drawer_return: Option<lumino_core::shape::DrawerInsert>,
    /// 混音台窗口本轮「打开请求」是否已发出。
    ///
    /// 防止窗口创建 / 初始化失败时 `sync_mixer_dialog` 每帧重发请求形成建窗循环；
    /// 用户把开关关掉再打开（`desired == false`）后复位，可重试。
    pub(crate) mixer_open_requested: bool,
}

// ── impl Runner ─────────────────────────────────────────────────────────

impl Runner {
    /// 设置测试配置
    pub fn set_test_config(&mut self, config: crate::cli::TestConfig) {
        self.test_config = Some(config);
    }

    /// 设置是否启用 memory-usage 日志
    pub fn set_log_memory_usage(&mut self, enabled: bool) {
        self.log_memory_usage = enabled;
    }

    pub(crate) fn init_inner(
        &mut self,
        event_loop: &winit::event_loop::ActiveEventLoop,
    ) -> Result<RunnerInner, InitError> {
        let storage = self.init_storage(event_loop)?;

        Self::apply_ui_language(&storage);

        // 保存进行中标志：WindowManager（关闭拦截）与 RunnerInner（保存任务）共享
        let saving = Arc::new(AtomicBool::new(false));
        let cloud_saving = Arc::new(AtomicBool::new(false));

        let (window_state, midi) =
            Self::init_window_state(event_loop, storage, &saving, &cloud_saving)?;

        let collaboration_status = CollaborationStatus::Disconnected;

        // 创建新的处理器和服务
        let file_handler = FileHandler::new();
        let midi_handler = MidiHandler::new();
        let file_service = FileService::new(Arc::clone(&window_state.progress_cb));
        let collaboration_service = CollaborationService::new();

        event_loop.set_control_flow(ControlFlow::Wait);

        #[cfg(target_os = "macos")]
        Self::init_macos_menu(window_state.storage.config.get());

        let midi_state = MidiState {
            midi,
            device_scan: crate::runner::device_scan::DeviceScanService::default(),
            current_midi: None,
            current_midi_source: None,
            midi_handler,
            cloud_source: None,
            timing_report: lumino_midi_loader::LoadTimingReport::default(),
        };
        let file_state = FileState {
            file_handler,
            file_service,
            path_dialogs: crate::runner::path_dialog::PathDialogService::default(),
            pending_load_path: None,
            pending_open_path: None,
        };
        let collab_state = CollabState {
            collaboration_status,
            collaboration_service,
            last_collab_sync: None,
            server_host: "localhost".to_string(),
            server_port: 3000,
            last_sent_mouse: None,
        };
        let test_state = TestState {
            test_mode_state: None,
            log_memory_usage: self.log_memory_usage,
            last_memory_log: None,
        };

        let mut runner = Self::assemble_inner(
            window_state,
            midi_state,
            file_state,
            collab_state,
            test_state,
            (saving, cloud_saving),
        )?;

        // 为播放引擎创建输出连接（#127：启动失败转入自愈重试）
        runner.setup_playback_output();

        Ok(runner)
    }

    /// 初始化存储：优先复用设备检查阶段预载的 Storage，接上文件日志，并迁移
    /// `ui_state` 的几何单位（REF-001 G-2，迁移逻辑见 `inner::window`）。
    fn init_storage(
        &mut self,
        event_loop: &winit::event_loop::ActiveEventLoop,
    ) -> Result<storage::Storage, InitError> {
        // 设备检查门控可能已提前只读加载 Storage（含旧配置归一化），优先复用
        let mut storage = match self.pending_storage.take() {
            Some(storage) => storage,
            None => storage::Storage::new()?,
        };

        // 在存储初始化后启动文件日志
        {
            let config_dir = storage::config_dir();
            let log_dir = config_dir.join("logs");
            let retention = storage.config.get().ui.log_retention_count;
            crate::logging::start_file_logging(log_dir, retention);
        }

        // REF-001 G-2：ui_state 几何字段一次性迁移为逻辑像素（迁移逻辑见 `inner::window`）
        window::migrate_ui_state_units(&mut storage, event_loop);

        Ok(storage)
    }

    /// UI-018：按配置落一次进程级界面语言，并记录生效语言与来源。
    fn apply_ui_language(storage: &storage::Storage) {
        let config = storage.config.get();

        // UI-018：界面语言在配置加载时已解析（环境变量 > 用户固定 > 系统显示语言），
        // 这里记录**生效语言与来源**。刻意放在文件日志启动之后——配置层打印时
        // 文件日志层还没接上，用户回传的日志里会缺这一行（排障刚需）。
        tracing::info!(
            "界面语言 = {}（{}）",
            config.ui.language,
            storage.config.language_source()
        );

        // 文案目录（`lumino_core::i18n`）走进程级当前语言：启动即按配置落一次，
        // 之后由设置面板的 `LanguagePreferenceChanged` 事件同步（见 root/handlers/settings.rs）。
        lumino_core::i18n::set_current_language(config.ui.language);
    }

    /// 创建主窗口及其运行期依赖：进度、云传输进度、MIDI 与对话框管理器。
    ///
    /// 创建顺序不得调整：MIDI 输入 API 要接在建好的窗口上，
    /// `WindowState` 也只在全部依赖就绪后才组装。
    fn init_window_state(
        event_loop: &winit::event_loop::ActiveEventLoop,
        storage: storage::Storage,
        saving: &Arc<AtomicBool>,
        cloud_saving: &Arc<AtomicBool>,
    ) -> Result<(WindowState, MidiManager), InitError> {
        let config = storage.config.get();
        let ui_state = storage.ui_state.get();

        // 创建主窗口管理器
        let mut window = WindowManager::new(
            event_loop,
            ui_state,
            &config.ui,
            Arc::clone(saving),
            Arc::clone(cloud_saving),
        )
        .map_err(|e| InitError::Window(e.to_string()))?;

        // 创建进度管理器
        let (progress, progress_tx) = ProgressManager::new();
        let progress_cb = lumino_midi_loader::loader::progress_from_sender(progress_tx);

        // 创建云传输进度悬浮窗口管理器
        let (cloud_progress, cloud_progress_tx) =
            super::cloud_progress::CloudProgressManager::new();

        // 创建 MIDI 管理器
        let midi = MidiManager::from_config(&config.ui);

        // 为录制功能创建独立的 MIDI 输入 API
        if let Some(input_api) = midi.create_input_api() {
            window.ui_mut().set_midi_api(input_api);
            tracing::info!("Runner: MIDI 输入 API 已就绪，录制功能可用");
        } else {
            tracing::warn!("Runner: 无法创建 MIDI 输入 API，录制功能不可用");
        }

        // 创建对话框管理器
        let dialog_manager = DialogManager::new();

        let window_state = WindowState {
            window,
            storage,
            dialog_manager,
            progress,
            cloud_progress,
            cloud_progress_tx,
            progress_cb,
            needs_window_restart: false,
            export_progress_rx: None,
            video_preview_rx: None,
            video_export_cancel: Arc::new(AtomicBool::new(false)),
            video_export_tdr_cancel: Arc::new(AtomicBool::new(false)),
            video_export_running: Arc::new(AtomicBool::new(false)),
            audio_export_control: None,
        };

        Ok((window_state, midi))
    }

    /// 启动时构建 macOS 原生菜单（NSMenu 由系统绘制，不经 egui）。
    #[cfg(target_os = "macos")]
    fn init_macos_menu(config: &lumino_core::storage::config::Config) {
        if let Err(e) = crate::platform::macos::init(config.ui.language, &config.ui.recent_files) {
            tracing::error!("Failed to init macOS menu: {:?}", e);
        }
    }

    /// 装配 `RunnerInner`：领域状态已就绪，这里补齐会话、云、自动保存与 GPU 字段。
    ///
    /// `save` 是 `(saving, cloud_saving)` 两个保存进行中标志——它们同时被
    /// `WindowManager`（关闭拦截）与本结构（保存任务）共享，成对传递以守参数上限。
    fn assemble_inner(
        window_state: WindowState,
        midi_state: MidiState,
        file_state: FileState,
        collab_state: CollabState,
        test_state: TestState,
        save: (Arc<AtomicBool>, Arc<AtomicBool>),
    ) -> Result<RunnerInner, InitError> {
        let (saving, cloud_saving) = save;
        Ok(RunnerInner {
            window_state,
            midi_state,
            file_state,
            material: crate::runner::material::MaterialService::default(),
            i2m: crate::runner::i2m::I2mService::default(),
            collab_state,
            test_state,
            session_tracker: SessionTracker::new(),
            pending_recover_track_entries: None,
            // 云存储管理器：配置与 config.json 同目录（cloud.json）
            // 配置解析失败已在 CloudConfigStore 内回退默认，此处失败仅剩
            // tokio Runtime 创建失败（内存不足等不可恢复错误）——传播为 InitError，
            // 由上层以启动失败而非运行时 panic 处理。
            cloud: Arc::new(Mutex::new(lumino_cloud::CloudManager::new(
                crate::storage::config_dir().join("cloud.json"),
            )?)),
            cloud_status: Arc::new(std::sync::RwLock::new(
                crate::runner::cloud::CloudStatusSnapshot::default(),
            )),
            cloud_intent: None,
            cloud_alert_shown: false,
            saving,
            cloud_saving,
            pending_close_action: None,
            run_pending_after_save: false,
            gpu_check: crate::runner::gpu_check::GpuCheckState::default(),
            gpu_check_ui_window: None,
            midi_output_retry: MidiOutputRetry::default(),
            gpu_stats_last_poll: std::time::Instant::now(),
            autosave_next: None,
            autosave_in_flight: Arc::new(AtomicBool::new(false)),
            autosave_cleanup_pending: Arc::new(AtomicBool::new(false)),
            autosave_recovery: None,
            autosave_failed: Arc::new(AtomicBool::new(false)),
            autosave_notice_shown: false,
            startup_prompt_at: None,
            pending_crash_notice: false,
            pending_autosave_prompt: false,
            autosave_prompt_pending: false,
            autosave_preserve_on_exit: false,
            autosave_main_trusted: Arc::new(AtomicBool::new(false)),
            pending_drawer_return: None,
            mixer_open_requested: false,
        })
    }
}

impl RunnerInner {
    /// 本地保存是否进行中
    pub(crate) fn is_saving(&self) -> bool {
        self.saving.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// 云端上传是否进行中
    pub(crate) fn is_cloud_saving(&self) -> bool {
        self.cloud_saving.load(std::sync::atomic::Ordering::SeqCst)
    }
}
