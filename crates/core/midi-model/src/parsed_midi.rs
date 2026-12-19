//! 解析后的 MIDI 数据模型。
//!
//! `ParsedMidi` 与 `MidiInfo` 只承载加载结果与元数据，不做文件 I/O 或解析；
//! 加载器（`lumino-midi-loader`）负责填充它们，消息层与工程层只依赖本 crate。

use std::sync::Arc;

use crate::info::MidiInfo;
use crate::multi_port::PortSoundfontMap;
use crate::{LoadTimingReport, MidiDocument};

/// 解析后的MIDI数据
#[derive(Debug, Clone)]
pub struct ParsedMidi {
    /// MIDI 元信息（路径、音轨数、音符数、时长等）。
    pub info: MidiInfo,
    /// 紧凑内存解析结果（常规 MIDI 文件使用）
    ///
    /// 使用 `Arc<MidiDocument>` 而非裸 `MidiDocument`，使得 UI 可以通过 Arc::clone
    /// 共享同一份事件数据而无需深拷贝 `document.clone()`（后者会复制 `Vec<CompactEvent>`，
    /// 对 10M 事件的黑乐谱来说就是额外 120MB）。
    pub document: Option<Arc<MidiDocument>>,
    /// 历史累计创作时间（秒）
    ///
    /// 从 `.lmpj` 工程文件 `metadata.stats.working_time_seconds` 加载，
    /// 供 Runner 注入 `SessionTracker.accumulated_editing_secs`，实现跨会话累计；
    /// 常规 MIDI 文件加载时为 0。
    /// 不参与序列化（旧格式兼容：反序列化后为 0）。
    pub accumulated_editing_secs: f64,
    /// 工程作者（仅 `.lmpj` 工程文件携带，常规 MIDI 文件加载时为空）。
    ///
    /// 由 `project_to_parsed_midi` 从工程元数据 `metadata.project.author` 回填，
    /// 供 Runner 加载后恢复工程设置面板的作者字段。不参与序列化。
    pub author: String,
    /// 工程版权信息（仅 `.lmpj` 工程文件携带，常规 MIDI 文件加载时为空）。
    ///
    /// 由 `project_to_parsed_midi` 从工程元数据 `metadata.project.copyright` 回填，
    /// 供 Runner 加载后恢复工程设置面板的版权字段。不参与序列化。
    pub copyright: String,
    /// 工程级「启用通道 10」（DRAW-032）：仅 `.lmpj` 工程文件携带。
    ///
    /// 由 `project_to_parsed_midi` 从 `metadata.settings.use10` 回填；
    /// 常规 MIDI 文件与旧工程为 `false`。不参与序列化。
    pub use10: bool,
    /// 图片转 MIDI 参数（DRAW-030）：仅 `.lmpj` 工程文件携带。
    ///
    /// 由 `project_to_parsed_midi` 从 `metadata.settings.i2m` 回填；
    /// 常规 MIDI 文件与旧工程为 `None`（面板保持默认值）。不参与序列化。
    pub i2m: Option<lumino_core::I2mSettings>,
    /// 端口 → 音色库覆盖映射（REND-005）：仅 `.lmpj` 工程文件携带。
    ///
    /// 由 `project_to_parsed_midi` 从 `metadata.settings.port_soundfonts` 回填；
    /// 常规 MIDI 文件与旧工程为空映射（全部使用全局库）。不参与序列化。
    pub port_soundfonts: PortSoundfontMap,
    /// 逐轨 EOT / 悬挂音符诊断（加载期报告）。
    ///
    /// 工程文件（`.lmpj`）与纯字节路径通常为空报告；导入 MIDI 文件时填充。
    /// 不参与序列化——它是解析副产物，不是工程数据。
    pub timing_report: LoadTimingReport,
}

impl serde::Serialize for ParsedMidi {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(serde::Serialize)]
        struct Helper<'a> {
            info: &'a MidiInfo,
        }
        Helper { info: &self.info }.serialize(serializer)
    }
}

impl<'de> serde::Deserialize<'de> for ParsedMidi {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(serde::Deserialize)]
        struct Helper {
            info: MidiInfo,
        }
        let helper = Helper::deserialize(deserializer)?;
        Ok(ParsedMidi {
            info: helper.info,
            document: None,
            // 旧数据没有该字段，反序列化后按 0 处理
            accumulated_editing_secs: 0.0,
            // 旧数据没有作者/版权字段，反序列化后按空处理
            author: String::new(),
            copyright: String::new(),
            // 旧数据没有 use10，反序列化后按 false 处理
            use10: false,
            // 旧数据没有 i2m 参数，反序列化后按 None 处理
            i2m: None,
            // 旧数据没有端口音色库映射，反序列化后按空映射处理
            port_soundfonts: PortSoundfontMap::default(),
            // 反序列化不携带解析期 EOT 诊断
            timing_report: LoadTimingReport::default(),
        })
    }
}
