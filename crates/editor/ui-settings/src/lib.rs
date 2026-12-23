//! 设置面板模块：**只保留状态与事件处理**
//!
//! 视图（菜单 + 10 个设置页 + 关于页彩蛋）已全部迁到 egui
//! （`lumino-ui-egui::settings`）；上一代 侧的 `pages` / `components` / `menu`
//! 与 `view()` 已删除，本 crate 不再依赖任何 UI 框架类型。
//!
//! 保留：
//! - `panel`: 状态模型与事件处理（`SettingsPanel::new` / `update`）；
//! - `panel/file_pickers`: 系统文件对话框（与 上一代 无关）；
//! - `tests`: 状态机单元测试。

mod from_config;
mod panel;
#[cfg(test)]
mod tests;

use lumino_core::i18n::Language;
use lumino_core::locale::LanguagePreference;
use lumino_core::storage::config::{NoteCountDisplay, SynthBackend, TrackAddBehavior};
use lumino_message::gpu_compat_state::{GpuCheckRetryGate, GpuCheckUiState};

pub use lumino_message::settings_event::Event;

/// 「音频」页在设置菜单中的索引。
///
/// 热插拔自动刷新只在音频页可见时运行（见 `Host` 后台轮询），
/// 与页面模型共用本常量，避免菜单顺序调整后扫描偷偷停止。
pub const MENU_INDEX_AUDIO: usize = 1;

/// 「兼容性」页在设置菜单中的索引。
///
/// Runner 用该索引判定 GPU 检测结果是否仍属于当前页面：离开兼容性页即作废
/// 上一次结果（检测在后台完成也不回灌），避免切页后残留旧信息。索引与
/// `dialogs::support::settings_labels` 的菜单表绑定，漂移会让结果留在错误页面。
pub const MENU_INDEX_COMPATIBILITY: usize = 8;

/// 「关于」页在设置菜单中的索引（UI-006）
///
/// 该索引同时是**回声洞彩蛋的装填信号**：关于页永远不是设置面板的初始页
/// （`SettingsPanel::new` 中 `selected_menu_index` 硬编码为 0），因此打字机播放
/// 只能由「菜单切到关于页」触发。抽出常量避免字面量在多处漂移。
pub const MENU_INDEX_ABOUT: usize = 9;

/// 合成器与音频输出设置
#[derive(Debug, Clone)]
pub struct SynthSettings {
    /// 合成器后端类型
    pub backend: SynthBackend,
    /// 音频引擎后端（当前仅 Realtime）
    pub audio_engine: lumino_core::storage::config::AudioEngineKind,
    /// 音色库文件路径（SF2/SFZ）
    pub soundfont_path: String,
    /// 是否使用原生系统标题栏
    pub use_native_titlebar: bool,
    /// xsynth 缓冲时长（毫秒）
    pub xsynth_buffer_ms: f64,
    /// xsynth 采样率
    pub xsynth_sample_rate: u32,
    /// 【已废弃】xsynth 渲染线程数：线程策略由后端按机器核数强制决定，字段保留兼容
    pub xsynth_threads: i32,
    /// 每个键的最大并发音点数
    pub xsynth_max_voices_per_key: Option<usize>,
    /// 全局最大复音数（硬上限；None = 自动，引擎默认 10000）
    pub xsynth_global_voice_limit: Option<usize>,
    /// 复音软目标比例（运行目标 = 比例 × 硬上限，默认 1-1/e≈0.632）
    pub xsynth_voice_target_ratio: f64,
    /// 过载保命闸（软 NPS 闸，默认关闭）
    pub xsynth_soft_nps_gate: bool,
    /// LGS (GPU) 缓冲区大小（GPU 块大小，2 的幂，默认 512）
    pub lgs_block_size: usize,
    /// LGS (GPU) 内部渲染采样率（Hz；0 = 跟随输出设备；AUD-003）
    pub lgs_sample_rate: u32,
    /// 输出设备默认采样率（协商基准；None = 未探测到，仅用于显示）
    pub device_sample_rate: Option<u32>,
    /// LGS (GPU) 离线导出块长（2 的幂，默认 2048；REF-LGS-009，只影响导出）
    pub lgs_offline_block_size: usize,
    /// LGS (GPU) 每个 (通道, 键) 最大同音数（0=不限制，默认 4）
    pub lgs_max_voices_per_key: usize,
    /// LGS (GPU) 全局最大复音数（硬上限/量程；None = 自动 = 16384；REND-016 #139）
    pub lgs_global_voice_limit: Option<usize>,
    /// LGS (GPU) 防爆闸（发送端软 NPS 闸，默认开；REND-016 #139）
    pub lgs_soft_nps_gate: bool,
    /// LGS (GPU) 专属响度(力度)过滤阈值（0=关闭过滤，默认 1，与 XSynth 全局力度过滤相互独立）
    pub lgs_velocity_filter_threshold: u8,
    /// 状态栏 GPU 缓冲状态指示器总开关（默认开）
    pub gpu_buffer_status_enabled: bool,
    /// 指示器 GOV/DROP 防爆治理指标段开关（默认开）
    pub gpu_governor_metrics_enabled: bool,
    /// 状态栏 LOAD 显示口径（默认 3 秒平均）
    pub gpu_load_display: lumino_core::storage::config::GpuLoadDisplay,
    /// 音频播放输出设备（CPAL 音频设备）扫描结果列表（设备名）
    pub audio_output_devices: Vec<String>,
    /// 当前选中的音频播放输出设备（设备名；None = 系统默认输出设备）
    pub selected_audio_output_device: Option<String>,
}

/// 编辑行为设置（橡皮/框选/字体/历史/自动化/Tempo/音轨）
#[derive(Debug, Clone)]
pub struct EditingSettings {
    /// 橡皮擦行为
    pub eraser_behavior: lumino_core::storage::config::EraserBehavior,
    /// 框选模式
    pub selection_box_mode: lumino_core::storage::config::SelectionBoxMode,
    /// 程序界面字体名称
    pub program_font_name: String,
    /// 程序界面字体文件路径
    pub program_font_path: String,
    /// 操作日志总条数上限（建议 50-200，默认 100）
    pub history_total_limit: usize,
    /// 单条日志条目上限（建议 500-2000，默认 1000）
    pub history_entry_limit: usize,
    /// 合并窗口毫秒（仅 Pencil 绘制，0=不合并，默认 300）
    pub merge_window_ms: u64,
    /// 编辑拦截时是否显示 Toast 提示
    pub intercept_notification_enabled: bool,
    /// 周期自动保存开关（默认关闭）
    pub autosave_enabled: bool,
    /// 周期自动保存间隔（分钟，输入框原文；落盘前收敛到 1..=120）
    pub autosave_interval_mins: String,
    /// 自动化曲线连线粗细（像素，1-10）
    pub automation_line_thickness: f32,
    /// Tempo 面板 BPM 绘制上限（默认 512）
    ///
    /// DRAW-045：自定义输入在独立对话框中完成，面板不再保存编辑中的临时态。
    pub tempo_max_bpm: f64,
    /// 添加音轨行为
    pub track_add_behavior: TrackAddBehavior,
    /// 事件列表拖动框选时自动缩放视图显示选中音符（默认关闭，存在性能开销）
    pub event_list_auto_fit_selection: bool,
}

/// 界面显示设置（HiDPI/256键/力度样式/语言/键色/调色板）
#[derive(Debug, Clone)]
pub struct DisplaySettings {
    /// HiDPI 图标渲染（true=2x 清晰，false=1x 零额外开销）
    pub icon_hidpi: bool,
    /// 256键扩展钢琴卷帘
    pub enable_256key: bool,
    /// 音符总量统计显示位置（工程设置面板 / 下边栏；UI-015）
    pub note_count_display: NoteCountDisplay,
    /// 力度面板显示样式（true=曲线折线图，false=柱状图）
    pub velocity_curve_style: bool,
    /// 力度颜色显示：按 MIDI 力度（0-127）缩放钢琴卷帘音符亮度（50-100%，保留色相与饱和度，默认开启）
    pub velocity_color_enabled: bool,
    /// 界面语言（已解析的生效值）
    pub language: Language,
    /// 界面语言偏好（跟随系统 / 固定语言；UI-018）
    pub language_preference: LanguagePreference,
    /// 播放键盘颜色指示
    pub playback_key_colors_enabled: bool,
    /// 当前选中的调色板名称
    pub selected_palette: String,
    /// 可用调色板名称列表
    pub available_palettes: Vec<&'static str>,
    /// 「无面板」默认第一屏不透明度（0..=1，默认 20%）
    pub first_screen_opacity: f32,
}

/// 自动滚动设置
#[derive(Debug, Clone)]
pub struct AutoScrollSettings {
    /// 固定指示器位置
    pub fixed_position: u32,
    /// 翻页触发偏移
    pub page_trigger_offset: u32,
    /// 翻页返回位置
    pub page_return_position: u32,
}

/// MIDI 设备设置
#[derive(Debug, Clone)]
pub struct MidiSettings {
    /// 可用的 MIDI 输入设备列表
    pub devices: Vec<(u32, String)>,
    /// 当前选中的 MIDI 输入设备 ID
    pub selected_device: Option<u32>,
    /// 力度过滤阈值
    pub velocity_filter_threshold: u8,
    /// 系统 MIDI (WinMM) 输出设备列表（系统播表自动扫描结果）
    pub winmm_outputs: Vec<(u32, String)>,
    /// 当前选中的系统 MIDI (WinMM) 输出设备 ID（None = 使用系统默认/第一个）
    pub selected_winmm_output: Option<u32>,
}

/// 洋葱皮设置（渲染后端 + 会话锁定态）
#[derive(Debug, Clone)]
pub struct OnionSkinSettings {
    /// 洋葱皮渲染后端（GPU / CPU；初始化自 `UiConfig::onion_skin_backend`）
    pub backend: lumino_core::storage::config::OnionSkinBackend,
    /// 后端选择是否锁定（**会话态**，不来自 `UiConfig`：主窗口加载 MIDI 后为 true）。
    ///
    /// 锁定期间 `OnionSkinBackendChanged` 被忽略、设置页只读展示当前后端——
    /// 这是「加载 MIDI 后禁止切换后端」用户硬约束的第一道闸（第二道在
    /// `Host::apply_settings`，第三道在 runner 持久化守卫）。
    pub backend_locked: bool,
}

/// 日志与监控设置
#[derive(Debug, Clone)]
pub struct LoggingSettings {
    /// 日志文件保留份数
    pub log_retention_count: usize,
    /// 底边栏监控数据刷新间隔（毫秒，50-2000，默认 100）
    pub monitor_refresh_interval_ms: f32,
}

/// 云存储设置
#[derive(Debug, Clone)]
pub struct CloudSettings {
    /// 云存储连接列表（云管理页，由 runner 注入快照）
    pub connections: Vec<CloudConnItem>,
    /// 云存储断连/失败提醒（始终显示，实时更新）
    pub alert: Option<String>,
}

/// GPU 兼容性设置（启动检查开关 / 启动警告 / 手动检查状态）
#[derive(Debug, Clone)]
pub struct CompatSettings {
    /// 每次启动执行 GPU 兼容性检测
    pub check_on_startup: bool,
    /// 抑制启动警告（"启动时显示警告"开关的反向值）
    pub warning_suppressed: bool,
    /// 是否启用 Domino（TAKABO SOFT）剪贴板互粘（仅 Windows 生效，默认关闭）
    pub domino_clipboard_enabled: bool,
    /// 手动检查状态（会话内瞬态，不持久化；真源在 Runner，面板只读展示）
    pub check_state: GpuCheckUiState,
    /// 重试门控（冷却 / 会话锁定由 Runner 注入；面板只读）
    pub retry_gate: GpuCheckRetryGate,
    /// 复制按钮的瞬时"已复制"状态
    pub copied: bool,
}

/// 设置面板状态（按配置类别分组的子结构聚合）。
#[derive(Debug, Clone)]
pub struct SettingsPanel {
    /// 当前选中的菜单索引
    pub selected_menu_index: usize,
    /// 合成器与音频输出
    pub synth: SynthSettings,
    /// 编辑行为（橡皮/框选/字体/历史/自动化/Tempo/音轨）
    pub editing: EditingSettings,
    /// 界面显示（HiDPI/256键/力度样式/语言/键色/调色板）
    pub display: DisplaySettings,
    /// 自动滚动
    pub auto_scroll: AutoScrollSettings,
    /// MIDI 设备
    pub midi: MidiSettings,
    /// 洋葱皮（渲染后端 + 锁定态）
    pub onion_skin: OnionSkinSettings,
    /// 日志与监控
    pub logging: LoggingSettings,
    /// 云存储
    pub cloud: CloudSettings,
    /// GPU 兼容性
    pub compat: CompatSettings,
}

/// 云存储连接条目（设置面板云管理页展示）
#[derive(Debug, Clone)]
pub struct CloudConnItem {
    /// 连接 ID
    pub id: String,
    /// 显示名称
    pub name: String,
    /// 协议显示名
    pub protocol: String,
    /// 服务器地址
    pub address: String,
    /// 是否在线
    pub online: bool,
}
