use serde::{Deserialize, Serialize};

use crate::tr;

// 音轨标签格式同 yinhe：{通道字母}{通道号+1:02}，音轨始终按原始序号排列。
// 通道字母 ch0=A, ch1=B, ..., ch15=P，通道号 1-16（零填充两位数）。

/// 添加音轨时的行为
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum TrackAddBehavior {
    /// 自动跳转到被添加的新音轨
    #[default]
    AutoSwitch,
    /// 保持当前音轨位置不变
    StayCurrent,
}

impl std::fmt::Display for TrackAddBehavior {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            TrackAddBehavior::AutoSwitch => write!(f, "{}", tr!("自动跳转到新音轨")),
            TrackAddBehavior::StayCurrent => write!(f, "{}", tr!("保持当前音轨")),
        }
    }
}

/// 合成器后端类型
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum SynthBackend {
    /// 内置 XSynth 合成器（默认）
    #[default]
    XSynth,
    /// KDMAPI 合成器（调用系统 KDMAPI）
    Kdmapi,
    /// 系统 MIDI 合成器
    System,
    /// LGS (GPU) 合成器（基于 lumino-gpu-synth 的 GPU 加速渲染）
    Lgs,
    /// Maestro 合成器宿主（AUD-009；经 maestro-api-rs 运行时加载）
    Maestro,
    /// 无输出模式：禁用所有播放输出（不初始化音频合成器与 MIDI 输出连接，
    /// 播放线程只走时钟，供纯可视化播放/性能排查使用）
    #[serde(rename = "none", alias = "None")]
    None,
}

/// 框选框显示模式
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum SelectionBoxMode {
    /// 弹簧动画模式：框选框边界有弹性动画效果
    Spring,
    /// 直接跟随模式：框选框直接跟随鼠标，无动画延迟
    #[default]
    Direct,
}

impl std::fmt::Display for SelectionBoxMode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SelectionBoxMode::Spring => write!(f, "{}", tr!("弹簧动画")),
            SelectionBoxMode::Direct => write!(f, "{}", tr!("直接跟随")),
        }
    }
}

/// 橡皮擦工具行为模式
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum EraserBehavior {
    /// 默认模式：Shift+拖动框选删除，普通点击删除单个
    #[default]
    Default,
    /// 直接框选模式：拖动框选删除，Shift+点击删除单个
    DirectSelect,
}

impl std::fmt::Display for EraserBehavior {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            EraserBehavior::Default => write!(f, "{}", tr!("默认 (Shift+拖动框选)")),
            EraserBehavior::DirectSelect => write!(f, "{}", tr!("直接框选 (无需Shift)")),
        }
    }
}

/// 音符总量统计的显示位置（UI-015）
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum NoteCountDisplay {
    /// 在工程设置对话框中显示（默认）
    #[default]
    ProjectSettings,
    /// 在下边栏（状态栏）中显示
    StatusBar,
}

impl std::fmt::Display for NoteCountDisplay {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            NoteCountDisplay::ProjectSettings => write!(f, "{}", tr!("工程设置面板")),
            NoteCountDisplay::StatusBar => write!(f, "{}", tr!("下边栏")),
        }
    }
}

impl std::fmt::Display for SynthBackend {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SynthBackend::XSynth => write!(f, "{}", tr!("XSynth (内置)")),
            // KDMAPI / LGS (GPU) 为专有名词，两种语言写法相同
            SynthBackend::Kdmapi => write!(f, "KDMAPI"),
            SynthBackend::System => write!(f, "{}", tr!("系统 MIDI")),
            SynthBackend::Lgs => write!(f, "LGS (GPU)"),
            SynthBackend::Maestro => write!(f, "Maestro"),
            SynthBackend::None => write!(f, "{}", tr!("无 (None)")),
        }
    }
}

/// 音频引擎后端（当前仅 Realtime：xsynth-realtime 多线程 + BufferedRenderer）
///
/// 旧配置文件可能残留 `"Core"` 取值，反序列化时通过 `#[serde(other)]` 回落到 `Realtime`，
/// 避免历史配置加载失败（ring 引擎已被整体移除）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum AudioEngineKind {
    /// Realtime：xsynth-realtime 多线程 + BufferedRenderer（lumino 原有）
    #[default]
    #[serde(other)]
    Realtime,
}

impl std::fmt::Display for AudioEngineKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AudioEngineKind::Realtime => write!(f, "Realtime (xsynth)"),
        }
    }
}

/// 洋葱皮渲染后端（Step 3：Q3 B 方案）
///
/// - `Gpu`（默认）：全轨常驻 GPU + ViewState 切轨，行为与改动前完全一致；
/// - `Cpu`：非当前轨/非静音轨由 CPU 渲染成透明叠加层（`lumino-cpu-onion`），
///   GPU 洋葱皮 buffer 只保留当前轨（省显存、省全量上传）。
///
/// `#[serde(rename_all = "snake_case")]`：落盘为 `"gpu"` / `"cpu"`；
/// 旧配置缺该字段时由 `#[serde(default)]` 落回 `Gpu`（默认后端不变）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum OnionSkinBackend {
    /// GPU 洋葱皮（全轨常驻，默认）
    #[default]
    Gpu,
    /// CPU 洋葱皮（仅当前轨常驻 GPU）
    Cpu,
}

impl std::fmt::Display for OnionSkinBackend {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // GPU / CPU 为专有名词，两种语言写法相同（与 SynthBackend::Lgs 同口径）
        match self {
            OnionSkinBackend::Gpu => write!(f, "GPU"),
            OnionSkinBackend::Cpu => write!(f, "CPU"),
        }
    }
}

/// 状态栏渲染负载(LOAD)的显示口径
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum GpuLoadDisplay {
    /// 短窗平均：最近 3 秒（按块周期换算）滚动平均，数值稳定（默认）
    #[default]
    ShortAverage,
    /// 瞬时：最近一块的 render_load，可抓单块尖峰，数值/颜色变化快
    Instant,
}

impl std::fmt::Display for GpuLoadDisplay {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // 设置页下拉走 `LocalizedGpuLoadDisplay`（带 `Language` 参数）；这里同步取词，
        // 保证同一个枚举的两条显示路径不会一条中文一条英文。
        match self {
            GpuLoadDisplay::ShortAverage => write!(f, "{}", tr!("3 秒平均")),
            GpuLoadDisplay::Instant => write!(f, "{}", tr!("瞬时")),
        }
    }
}
