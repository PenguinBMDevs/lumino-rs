//! Settings 事件子模块
//!
//! 设置面板的事件枚举（仅枚举，不包含面板逻辑）。

use lumino_core::locale::LanguagePreference;
use lumino_core::storage::config::{
    AudioEngineKind, EraserBehavior, GpuLoadDisplay, NoteCountDisplay, OnionSkinBackend,
    SelectionBoxMode, SynthBackend, TrackAddBehavior,
};

/// MIDI 输出类型（顶层选择）
///
/// 内置合成器（XSynth / LGS 等软件合成器）归为 `Builtin` 一类，其下再用
/// `SynthBackend` 选择具体引擎；KDMAPI / 系统 MIDI 为独立类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputType {
    /// 内置软件合成器
    Builtin,
    /// KDMAPI 系统驱动
    Kdmapi,
    /// Maestro 合成器宿主（AUD-009）
    Maestro,
    /// 系统 MIDI (WinMM)
    System,
    /// 无输出：禁用所有播放输出，仅保留播放时钟与可视化
    None,
}

/// 设置面板事件
#[derive(Debug, Clone)]
pub enum Event {
    /// 选择设置面板菜单项（菜单索引）
    MenuSelected(usize),
    /// 合成器后端变更
    SynthBackendChanged(SynthBackend),
    /// MIDI 输出类型变更（内置合成器 / KDMAPI / 系统 MIDI）
    OutputTypeChanged(OutputType),
    /// 音频引擎后端变更（当前仅 Realtime）
    AudioEngineChanged(AudioEngineKind),
    /// 音色库路径变更
    SoundfontPathChanged(String),
    /// 请求浏览选择音色库文件
    BrowseSoundfont,
    /// 是否使用系统标题栏
    NativeTitlebarChanged(bool),
    /// XSynth 渲染缓冲区大小变更（毫秒）
    XSynthBufferChanged(f64),
    /// XSynth 采样率变更
    XSynthSampleRateChanged(u32),
    /// XSynth 每键最大同音数变更（None 为不限）
    XSynthMaxVoicesChanged(Option<usize>),
    /// XSynth 每键最大同音数自定义输入变更
    XSynthMaxVoicesCustomInput(String),
    /// XSynth 全局最大复音数（硬上限）变更（0 = 自动）
    XSynthGlobalVoiceLimitChanged(usize),
    /// XSynth 复音软目标比例变更（0.5-0.9）
    XSynthVoiceTargetRatioChanged(f64),
    /// XSynth 过载保命闸（软 NPS 闸）开关变更
    XSynthSoftNpsGateChanged(bool),
    /// LGS (GPU) 缓冲区大小（GPU 块大小，2 的幂）变更
    LgsBlockSizeChanged(usize),
    /// LGS (GPU) 内部渲染采样率变更（Hz；0 = 跟随输出设备；AUD-003）
    LgsSampleRateChanged(u32),
    /// LGS (GPU) 离线导出块长（2 的幂）变更；REF-LGS-009
    LgsOfflineBlockSizeChanged(usize),
    /// LGS (GPU) 每键最大同音数变更（0=不限制）
    LgsMaxVoicesChanged(usize),
    /// LGS (GPU) 全局最大复音数（硬上限/量程）变更（0 = 自动；REND-016 #139）
    LgsGlobalVoiceLimitChanged(usize),
    /// LGS (GPU) 防爆闸（发送端软 NPS 闸）开关变更（REND-016 #139）
    LgsSoftNpsGateChanged(bool),
    /// LGS (GPU) 专属响度(力度)过滤阈值变更（0=关闭过滤，1-127）
    LgsVelocityFilterChanged(u8),
    /// 状态栏 GPU 缓冲状态指示器总开关
    GpuBufferStatusEnabledChanged(bool),
    /// 指示器 GOV/DROP 防爆治理指标段开关
    GpuGovernorMetricsEnabledChanged(bool),
    /// 状态栏 LOAD 显示口径（瞬时 / 3 秒平均）
    GpuLoadDisplayChanged(GpuLoadDisplay),
    /// 主题变更
    ThemeChanged(String),
    /// 橡皮擦工具行为变更
    EraserBehaviorChanged(EraserBehavior),
    /// 框选框显示模式变更
    SelectionBoxModeChanged(SelectionBoxMode),
    /// 程序字体名称变更
    ProgramFontNameChanged(String),
    /// 程序字体路径变更
    ProgramFontPathChanged(String),
    /// 请求浏览选择程序字体文件
    BrowseProgramFont,
    /// 自动滚动固定指示线位置变更
    AutoScrollFixedPositionChanged(String),
    /// 自动滚动翻页触发偏移变更
    AutoScrollPageTriggerOffsetChanged(String),
    /// 自动滚动翻页后指示线返回位置变更
    AutoScrollPageReturnPositionChanged(String),
    /// 力度过滤阈值变更（0-127）
    VelocityFilterThresholdChanged(String),
    /// 是否启用 HiDPI 图标渲染
    IconHiDPIChanged(bool),
    /// 是否启用 256 键扩展钢琴卷帘
    Enable256keyChanged(bool),
    /// 力度面板显示样式变更（曲线/柱状）
    VelocityCurveStyleChanged(bool),
    /// 力度颜色显示开关变更（按力度调整钢琴卷帘音符亮度，保留色相与饱和度）
    VelocityColorEnabledChanged(bool),
    /// 音符总量统计显示位置变更（工程设置面板 / 下边栏；UI-015）
    NoteCountDisplayChanged(NoteCountDisplay),
    /// 选中 MIDI 设备（设备序号）
    DeviceSelected(u32),
    /// 请求扫描 MIDI 输入设备（录制输入设备列表）
    ScanMidiDevices,
    /// 系统 MIDI (WinMM) 播表（输出设备）选择变更（设备序号）
    WinmmOutputSelected(u32),
    /// 请求扫描系统 MIDI (WinMM) 播表（输出设备列表，系统播表自动扫描）
    ScanWinmmOutputs,
    /// 音频播放输出设备（CPAL 音频设备）选择变更（设备名；空串/默认项表示系统默认）
    AudioOutputSelected(String),
    /// 请求扫描音频播放输出设备（CPAL 音频设备列表）
    ScanAudioOutputs,
    /// 界面语言偏好变更（跟随系统 / 固定语言；UI-018）
    LanguagePreferenceChanged(LanguagePreference),
    /// 洋葱皮渲染后端变更（GPU / CPU；加载 MIDI 后由面板锁定态拦截）
    OnionSkinBackendChanged(OnionSkinBackend),
    /// 播放时键盘颜色指示是否启用
    PlaybackKeyColorsEnabledChanged(bool),
    /// 事件列表拖动框选时自动缩放视图显示选中音符开关
    EventListAutoFitSelectionChanged(bool),
    /// 添加音轨行为变更
    TrackAddBehaviorChanged(TrackAddBehavior),
    /// 调色板名称变更
    PaletteChanged(String),
    // 编辑设置
    /// 操作日志总条数上限变更
    HistoryTotalLimitChanged(String),
    /// 单条日志条目上限变更
    HistoryEntryLimitChanged(String),
    /// 编辑历史合并窗口毫秒数变更
    MergeWindowMsChanged(String),
    /// 编辑拦截时是否显示 Toast 提示
    InterceptNotificationChanged(bool),
    /// 周期自动保存开关变更（默认关闭）
    AutosaveEnabledChanged(bool),
    /// 周期自动保存间隔变更（分钟；输入框原文，落盘前收敛到 1..=120）
    AutosaveIntervalMinsChanged(String),
    /// 自动化曲线连线粗细（像素，1-10）
    AutomationLineThicknessChanged(f32),
    /// Tempo 面板 BPM 绘制上限（预设值下拉选择，如 256/512/.../65536）
    TempoMaxBpmChanged(f64),
    /// 请求打开「自定义 BPM 上限」独立窗口（DRAW-045）
    ///
    /// 输入串与校验结果归对话框自己；本事件只是打开请求，
    /// 生效值仍走 [`Self::TempoMaxBpmChanged`]。
    TempoMaxBpmCustomOpen,
    /// 日志文件保留份数
    LogRetentionCountChanged(String),
    /// 底边栏监控数据刷新间隔（毫秒，50-2000）
    MonitorRefreshIntervalChanged(f32),
    /// 「无面板」默认第一屏不透明度（0..=1）
    FirstScreenOpacityChanged(f32),
    // 兼容性设置
    /// 每次启动检查 GPU 兼容性开关变更
    GpuCheckOnStartupChanged(bool),
    /// 启动 GPU 警告抑制开关变更（true = 不再弹窗；UI 开关显示为其取反）
    GpuWarningSuppressedChanged(bool),
    /// Domino（TAKABO SOFT）剪贴板互粘开关变更（仅 Windows 生效）
    DominoClipboardEnabledChanged(bool),
    /// 请求手动执行 GPU 兼容性检查
    RunGpuCompatibilityCheck,
    /// 请求复制 GPU 诊断信息
    CopyGpuDiagnostics,
    // 关于页 logo 彩蛋（UI-007）
    /// 点击「关于」页 Lumino logo（单击晃动 / 连点触发彩蛋序列）
    ///
    /// 指针位置由 `Host` 在路由本消息**之前**写入彩蛋状态
    /// （`AboutEggState::set_click_point`），故事件本身不携带坐标。
    AboutLogoClicked,
    // 关于页回声洞彩蛋（UI-006）
    /// 点击「关于」页「回声洞」彩蛋文本
    ///
    /// 语义：当前内容闪烁退出 → 下一条以打字机效果进入；闪烁期内的点击会被状态机忽略
    /// （`EchoCaveState::on_click` 返回 `false`），故本事件无需携带任何载荷。
    EchoCaveClicked,
}
