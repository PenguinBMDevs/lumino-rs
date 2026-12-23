use crate::locale::LanguagePreference;
use crate::types::Language;
use serde::{Deserialize, Serialize};

mod autoscroll;
mod defaults;
mod enums;
mod recent;

pub use autoscroll::{AutoScrollConfig, AutoScrollMode};
pub use enums::{
    AudioEngineKind, EraserBehavior, GpuLoadDisplay, NoteCountDisplay, OnionSkinBackend,
    SelectionBoxMode, SynthBackend, TrackAddBehavior,
};
pub use recent::{RECENT_FILES_LIMIT, RecentFile, forget, remember};

use defaults::*;

/// LGS (GPU) 全局复音上限的「自动」值（REND-016 #139）。
///
/// 与 CPU 的 auto=10000 同口径的硬上限（GPU 声部更廉价故略高）；
/// 用于防止黑 MIDI 声部风暴一次性全量进入 dispatch 导致实时欠载（无声/断续）。
pub const LGS_AUTO_MAX_VOICES: usize = 16_384;

/// 配置结构版本（AUD-003 引入）。
///
/// 字段缺失 = 0，表示本字段引入前的旧配置；`ConfigWrapper` 加载时按版本执行
/// 一次性迁移。默认值语义变更时递增本常量，已发布的版本号不复用。
pub const CONFIG_SCHEMA_VERSION: u32 = 1;

/// LGS (GPU) 内部渲染采样率的「跟随输出设备」哨兵值（AUD-003）。
///
/// 0 不是合法采样率：初始化 LGS 前由 `resolve_lgs_sample_rate` 解析为设备默认率
/// （探测失败回退 48000），因此不会进入 `SynthConfig::validate`。
pub const LGS_SAMPLE_RATE_FOLLOW_DEVICE: u32 = 0;

/// 用户界面配置
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    /// 配置结构版本；缺失 = 0（AUD-003 之前的配置）
    #[serde(default)]
    pub schema_version: u32,
    /// 用户界面配置
    pub ui: UiConfig,
}

/// 用户界面配置默认值
impl Default for Config {
    fn default() -> Self {
        Self {
            schema_version: CONFIG_SCHEMA_VERSION,
            ui: UiConfig::default(),
        }
    }
}

/// 用户界面配置
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UiConfig {
    /// 主题名称（例如 "Light"）
    #[serde(default)]
    pub theme: String,
    /// 界面语言（**始终是已解析的生效值**，全仓 UI 直接读它；UI-018）
    #[serde(default)]
    pub language: Language,
    /// 界面语言偏好（UI-018）：`None` = 老配置（未声明偏好，语义等同「固定为当前
    /// `language`」）；全新安装由 [`UiConfig::default`] 写 `Some(System)`。
    ///
    /// 与 `language` 分开存是刻意的：`language` 只表示「现在用哪种语言」，
    /// 本字段记住用户「要不要跟随系统」的**意图**——否则用户手动选定的英文
    /// 会在下次启动被系统语言检测悄悄覆盖。
    #[serde(default)]
    pub language_preference: Option<LanguagePreference>,
    /// 用户偏好的合成器后端（用户设置中选择的）
    #[serde(default = "default_synth_backend")]
    pub preferred_backend: SynthBackend,
    /// 音色库路径
    #[serde(default)]
    pub soundfont_path: String,
    /// 是否使用经典系统标题栏（默认使用自定义标题栏）
    #[serde(default)]
    pub use_native_titlebar: bool,
    /// XSynth 渲染缓冲区大小(毫秒)，影响延迟与音符时值量化（默认 30ms）
    #[serde(default = "default_synth_buffer")]
    pub xsynth_buffer_ms: f64,
    /// XSynth 采样率
    #[serde(default = "default_synth_sample_rate")]
    pub xsynth_sample_rate: u32,
    /// 【已废弃】XSynth 多线程设置：线程策略改由后端按机器核数强制决定，
    /// 本字段不再被读取，保留仅为兼容旧配置文件
    #[serde(default = "default_synth_threads")]
    pub xsynth_threads: i32,
    /// XSynth 每个键允许的最大同音数（None=不限，默认 4）
    /// 调高可减少密集钢琴/快速重复音符/拖音过程中的 voice stealing，但渲染负载线性增加
    #[serde(default = "default_max_voices_per_key")]
    pub xsynth_max_voices_per_key: Option<usize>,
    /// 框选框显示模式
    #[serde(default)]
    pub selection_box_mode: SelectionBoxMode,
    /// 橡皮擦工具行为模式
    #[serde(default)]
    pub eraser_behavior: EraserBehavior,
    /// 程序字体名称（系统字体名称）
    #[serde(default)]
    pub program_font_name: String,
    /// 程序字体路径（自定义字体路径，优先于 program_font_name）
    #[serde(default)]
    pub program_font_path: String,
    /// 自动滚动配置
    #[serde(default)]
    pub auto_scroll: AutoScrollConfig,
    /// 已看过的帮助首次提示（topic id；DRAW-038）
    ///
    /// 新增字段用 `serde(default)`，旧配置无需迁移；「全部重现」清空此列表。
    #[serde(default)]
    pub seen_help_tips: Vec<String>,
    /// 力度过滤阈值（力度 <= 此值的音符不播放，0=关闭过滤，最大127）
    #[serde(default = "default_velocity_filter_threshold")]
    pub velocity_filter_threshold: u8,
    /// XSynth 全局最大并发 voice 数（硬上限/量程）
    /// 设置越低，渲染越快，但并发发音数越少。
    /// None = 自动（引擎默认硬上限 10000，由负载治理器决定运行目标）
    #[serde(default)]
    pub xsynth_global_voice_limit: Option<usize>,
    /// XSynth 复音软目标比例：运行目标 = 比例 × 硬上限（负载反馈只会更低、不会更高）
    /// 默认 1-1/e≈0.632（约 37% 暂态余量）；1-1/e²≈0.865 更激进
    #[serde(default = "default_xsynth_voice_target_ratio")]
    pub xsynth_voice_target_ratio: f64,
    /// XSynth 过载保命闸（软 NPS 闸）：仅在重度过载时临时限速，默认关闭。
    /// 关闭时不存在任何 NoteOn 丢弃路径。
    #[serde(default)]
    pub xsynth_soft_nps_gate: bool,
    /// LGS (GPU) 渲染采样率（Hz），GPU 合成管线以此速率渲染。
    ///
    /// [`LGS_SAMPLE_RATE_FOLLOW_DEVICE`]（0）= 跟随输出设备的默认采样率；
    /// 标准档为 44100 / 48000 / 64000 / 88200 / 96000 / 192000。设备率与内部率
    /// 不同时由 `SincResampler` 转换输出（AUD-003）。
    #[serde(default = "default_lgs_sample_rate")]
    pub lgs_sample_rate: u32,
    /// LGS (GPU) 每块渲染帧数（GPU 一次 dispatch 的帧数，2 的幂，至少 16）
    #[serde(default = "default_lgs_block_size")]
    pub lgs_block_size: usize,
    /// LGS (GPU) **离线导出**块长（帧，2 的幂，512..8192；REF-LGS-009）。
    ///
    /// 只影响离线导出（`lumino-export` 的 GPU 后端），实时播放仍用
    /// [`Self::lgs_block_size`]。默认 2048；脏值在导出侧归一化并告警。
    #[serde(default = "default_lgs_offline_block_size")]
    pub lgs_offline_block_size: usize,
    /// LGS (GPU) 每个 (通道, 键) 最大同音数
    #[serde(default = "default_lgs_max_voices_per_key")]
    pub lgs_max_voices_per_key: usize,
    /// LGS (GPU) 全局最大复音数（硬上限/量程；None = 自动，见 [`LGS_AUTO_MAX_VOICES`]）
    #[serde(default)]
    pub lgs_global_voice_limit: Option<usize>,
    /// LGS (GPU) 防爆闸（发送端软 NPS 闸；REND-016 #139，默认开启）
    #[serde(default = "default_lgs_soft_nps_gate")]
    pub lgs_soft_nps_gate: bool,
    /// LGS (GPU) 是否使用 64 点 sinc 高质量插值（否则线性插值）
    #[serde(default)]
    pub lgs_use_sinc: bool,
    /// LGS (GPU) 专属响度(力度)过滤阈值：力度 <= 此值的音符不渲染（0=关闭过滤），与 XSynth 全局力度过滤相互独立
    #[serde(default = "default_lgs_velocity_filter_threshold")]
    pub lgs_velocity_filter_threshold: u8,
    /// 状态栏 GPU 缓冲状态指示器总开关（默认开启）
    #[serde(default = "default_true")]
    pub gpu_buffer_status_enabled: bool,
    /// 指示器中的 GOV/DROP 防爆治理指标段（默认开启；总开关关闭时整体隐藏）
    #[serde(default = "default_true")]
    pub gpu_governor_metrics_enabled: bool,
    /// 状态栏 LOAD 显示口径（默认 3 秒短窗平均）
    #[serde(default)]
    pub gpu_load_display: GpuLoadDisplay,
    /// 是否启用 HiDPI 图标渲染（关闭时使用1x获得零性能开销，开启时使用2x获得视网膜清晰度）
    #[serde(default = "default_true")]
    pub icon_hidpi: bool,
    /// 是否启用 256 键扩展钢琴卷帘（默认关闭）
    #[serde(default)]
    pub enable_256key: bool,
    /// 音符总量统计的显示位置（默认工程设置对话框；UI-015）
    #[serde(default)]
    pub note_count_display: NoteCountDisplay,
    /// 力度面板显示样式（默认曲线=折线图，false=柱状图）
    #[serde(default = "default_true")]
    pub velocity_curve_style: bool,
    /// 力度颜色显示：按 MIDI 力度（0-127）缩放钢琴卷帘音符亮度（50-100%，保留色相与饱和度，默认开启）
    ///
    /// 仅作用于钢琴卷帘文档音符层（主轨 + GPU 洋葱皮）；预览层、走带、
    /// 视频导出与 CPU 洋葱皮后端不受本开关影响。
    #[serde(default = "default_true")]
    pub velocity_color_enabled: bool,
    /// 洋葱皮渲染后端（默认 GPU，旧配置缺字段时落回 GPU，行为不变）
    ///
    /// Step 3 只提供运行时开关（无设置页 UI）；持久化与设置项由 Step 4 接入。
    #[serde(default)]
    pub onion_skin_backend: OnionSkinBackend,
    /// 播放时键盘颜色指示（默认关闭以节省内存和性能）
    #[serde(default)]
    pub playback_key_colors_enabled: bool,
    /// 事件列表拖动框选时自动缩放并滚动视图以显示选中音符（默认关闭）
    ///
    /// 仅作用于列表的拖动批量选中；单点行仍使用默认跳转。开启后每次选区
    /// 变化都可能调整视口并触发重绘，存在性能开销，因此默认关闭。
    #[serde(default)]
    pub event_list_auto_fit_selection: bool,
    /// 添加音轨时的行为（自动跳转到新音轨 / 保持当前音轨）
    #[serde(default)]
    pub track_add_behavior: TrackAddBehavior,
    /// 当前选中的调色板名称（空字符串表示使用默认）
    #[serde(default)]
    pub selected_palette: String,
    /// 编辑历史：操作日志总条数上限（默认 100）
    #[serde(default = "default_history_total_limit")]
    pub history_total_limit: usize,
    /// 编辑历史：单条日志条目上限（默认 1000，超限自动分割）
    #[serde(default = "default_history_entry_limit")]
    pub history_entry_limit: usize,
    /// 编辑历史：合并窗口毫秒数（仅 Pencil 绘制，默认 300ms，0=不合并）
    #[serde(default = "default_merge_window_ms")]
    pub merge_window_ms: u64,
    /// 编辑拦截：是否显示 Toast 提示（默认 true）
    #[serde(default = "default_true")]
    pub intercept_notification_enabled: bool,
    /// 自动化曲线连线粗细（像素，1-10，默认 2）
    #[serde(default = "default_automation_line_thickness")]
    pub automation_line_thickness: f32,
    /// Tempo 面板 BPM 绘制上限（默认 512，可配置 256~65536 或自定义）
    #[serde(default = "default_tempo_max_bpm")]
    pub tempo_max_bpm: f64,
    /// 日志文件保留份数（默认 10，0 = 不限制）
    #[serde(default = "default_log_retention_count")]
    pub log_retention_count: usize,
    /// 底边栏监控数据刷新间隔（毫秒，50-2000，默认 100）
    #[serde(default = "default_monitor_refresh_interval_ms")]
    pub monitor_refresh_interval_ms: f32,
    /// 「无面板」默认第一屏（品牌图标 + 字标）的不透明度（0..=1，默认 20%）
    #[serde(default = "default_first_screen_opacity")]
    pub first_screen_opacity: f32,
    /// 音频引擎后端（当前仅 Realtime）
    #[serde(default)]
    pub audio_engine: AudioEngineKind,
    /// 系统 MIDI (WinMM) 输出设备 ID（None = 使用系统默认/第一个输出设备）
    #[serde(default)]
    pub system_output_device_id: Option<u32>,
    /// 音频播放输出设备（CPAL 音频设备名；None = 使用系统默认输出设备）
    ///
    /// 仅对软件合成器后端（XSynth / LGS）生效；系统 MIDI / KDMAPI 走 WinMM 播表
    /// （见 `system_output_device_id`），不受此字段影响。设备名来自 CPAL 枚举，
    /// 跨会话不保证稳定，但单次运行内唯一可识别。
    #[serde(default)]
    pub audio_output_device: Option<String>,
    /// 是否在每次启动时执行 GPU 兼容性检查（默认开启；设置页可关闭）
    #[serde(default = "default_true")]
    pub gpu_check_on_startup: bool,
    /// 启动 GPU 兼容性警告是否被抑制（`None` = 全新配置按未抑制处理；
    /// 旧版配置在加载时归一化为 `Some(true)`，实现"老用户升级静默"）
    #[serde(default)]
    pub gpu_warning_suppressed: Option<bool>,
    /// 上次 GPU 检测的适配器指纹（启动缓存比对，避免每次全量试画）
    #[serde(default)]
    pub gpu_last_fingerprint: Option<String>,
    /// 上次 GPU 检测是否通过（配合指纹决定是否可跳过全量检测）
    #[serde(default)]
    pub gpu_last_passed: Option<bool>,
    /// 上次完整 GPU 检测完成时刻（Unix 秒；配合 TTL 决定缓存是否仍可复用）
    ///
    /// 适配器指纹在 macOS（Metal）上恒为常量（`driver` / `driver_info` 均为空串），
    /// 仅靠指纹无法感知系统 / 驱动大版本升级，故缓存必须带时间兜底。
    /// `None` = 旧配置缺该字段或系统时钟异常，一律按"缓存过期"处理（宁可多检不漏检）。
    #[serde(default)]
    pub gpu_last_check_time: Option<u64>,
    /// 是否启用 Domino（TAKABO SOFT）剪贴板互粘（默认关闭；仅 Windows 生效）
    ///
    /// 开启后 Windows 下复制会额外编码一份 `MidiPortalSequence` 格式、粘贴会额外
    /// 尝试解码 Domino 载荷。该编码在 20 万音符选中档位上额外阻塞 UI 线程
    /// 60~150ms 并抬高约 26MB 堆峰值，而多数用户从不与 Domino 互粘，故默认关闭。
    /// 旧配置缺该字段时落 `false`（由 `#[serde(default)]` 提供），升级后保持关闭。
    #[serde(default)]
    pub domino_clipboard_enabled: bool,
    /// 是否启用周期性自动保存（默认关闭）。
    ///
    /// 开启后按 [`UiConfig::autosave_interval_mins`] 间隔，把当前工程异步写入
    /// 独立的自动保存文件（配置目录 `autosave/autosave.lmpj`），**不改动用户
    /// 手动保存的 `.lmpj` 源文件**。崩溃/强杀后文件留存，下次启动询问恢复；
    /// 正常退出时删除（用户已明确处置过更改，文件失去意义）。
    #[serde(default)]
    pub autosave_enabled: bool,
    /// 自动保存间隔（分钟；读取时经 [`UiConfig::effective_autosave_interval_mins`]
    /// 收敛到 1..=120，防止手输越界值）。
    #[serde(default = "default_autosave_interval_mins")]
    pub autosave_interval_mins: u32,
    /// 最近打开/保存的文件（文件菜单「最近打开」子菜单；最新在前）。
    ///
    /// 旧配置缺字段时由 `serde(default)` 落为空列表，无需迁移。
    #[serde(default)]
    pub recent_files: Vec<RecentFile>,
}

/// 界面语言偏好的实际语义（UI-018）。
///
/// 老配置（`language_preference == None`）视为「用户固定为当前 `language`」，而不是
/// 「跟随系统」——这样升级不会把用户手动选过的英文改回中文；想跟随系统的人
/// 只需在设置面板显式选一次「跟随系统」。
impl UiConfig {
    /// 生效的语言偏好（把老配置的 `None` 归一化为 `Fixed(language)`）。
    pub fn effective_language_preference(&self) -> LanguagePreference {
        self.language_preference
            .unwrap_or(LanguagePreference::Fixed(self.language))
    }

    /// 生效的自动保存间隔（分钟）：手输越界值收敛到 1..=120。
    pub fn effective_autosave_interval_mins(&self) -> u32 {
        self.autosave_interval_mins.clamp(1, 120)
    }
}

/// 用户界面配置默认值
impl Default for UiConfig {
    fn default() -> Self {
        Self {
            theme: "Light".into(),
            language: Language::default(),
            // 全新安装默认跟随系统语言（UI-018）；老配置反序列化得到 `None`，
            // 走「保留既有 language」分支，不受此处默认值影响。
            language_preference: Some(LanguagePreference::System),
            preferred_backend: SynthBackend::XSynth,
            soundfont_path: String::new(),
            use_native_titlebar: false,
            xsynth_buffer_ms: default_synth_buffer(),
            xsynth_sample_rate: default_synth_sample_rate(),
            xsynth_threads: default_synth_threads(),
            xsynth_max_voices_per_key: default_max_voices_per_key(),
            lgs_sample_rate: default_lgs_sample_rate(),
            lgs_block_size: default_lgs_block_size(),
            lgs_offline_block_size: default_lgs_offline_block_size(),
            lgs_max_voices_per_key: default_lgs_max_voices_per_key(),
            lgs_global_voice_limit: None,
            lgs_soft_nps_gate: true,
            lgs_use_sinc: false,
            lgs_velocity_filter_threshold: default_lgs_velocity_filter_threshold(),
            gpu_buffer_status_enabled: true,
            gpu_governor_metrics_enabled: true,
            gpu_load_display: GpuLoadDisplay::default(),
            selection_box_mode: SelectionBoxMode::default(),
            eraser_behavior: EraserBehavior::default(),
            program_font_name: String::from("Microsoft YaHei"),
            program_font_path: String::new(),
            auto_scroll: AutoScrollConfig::default(),
            seen_help_tips: Vec::new(),
            velocity_filter_threshold: default_velocity_filter_threshold(),
            xsynth_global_voice_limit: None,
            xsynth_voice_target_ratio: default_xsynth_voice_target_ratio(),
            xsynth_soft_nps_gate: false,
            icon_hidpi: true,
            enable_256key: false,
            note_count_display: NoteCountDisplay::default(),
            velocity_curve_style: true,
            velocity_color_enabled: true,
            onion_skin_backend: OnionSkinBackend::Gpu,
            playback_key_colors_enabled: false,
            event_list_auto_fit_selection: false,
            track_add_behavior: TrackAddBehavior::default(),
            selected_palette: String::new(),
            history_total_limit: default_history_total_limit(),
            history_entry_limit: default_history_entry_limit(),
            merge_window_ms: default_merge_window_ms(),
            intercept_notification_enabled: true,
            automation_line_thickness: default_automation_line_thickness(),
            tempo_max_bpm: default_tempo_max_bpm(),
            log_retention_count: default_log_retention_count(),
            monitor_refresh_interval_ms: default_monitor_refresh_interval_ms(),
            first_screen_opacity: default_first_screen_opacity(),
            audio_engine: AudioEngineKind::default(),
            system_output_device_id: None,
            audio_output_device: None,
            gpu_check_on_startup: true,
            gpu_warning_suppressed: None,
            gpu_last_fingerprint: None,
            gpu_last_passed: None,
            gpu_last_check_time: None,
            domino_clipboard_enabled: false,
            autosave_enabled: false,
            autosave_interval_mins: default_autosave_interval_mins(),
            recent_files: Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests;
