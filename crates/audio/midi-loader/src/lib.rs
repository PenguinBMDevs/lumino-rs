//! MIDI 加载器 crate。
//!
//! 负责 MIDI / LMPJ 文件的解析、压缩包解压、流式/全量加载，
//! 以及工程数据的序列化（`LmpjData`）。`load_parsed_midi` 是主要入口。

pub mod archive;
pub mod constants;
pub mod event;
pub mod loader;
pub mod quantize;
pub mod streaming;
#[cfg(test)]
mod tests;

// 重新导出 lumino-midi-model 中的类型（调用链保持 lumino_midi_loader::Xxx 不变）
pub use lumino_midi_model::info;
pub use lumino_midi_model::multi_port::PortSoundfontMap;
pub use lumino_midi_model::{
    ChunkedList, CompactEvent, EventKind, LoadTimingReport, LoaderError, LoaderResult,
    MidiDocument, MidiInfo, NoteEvent, NoteInfo, ParsedMidi, TICK_SEARCH_BUFFER, TrackManager,
    TrackNoteView, TrackView, TrackVisibility,
};

pub use event::MidiEvent;
pub use streaming::StreamingMidiPlayer;

/// 将 BPM 转换为微秒每拍（tempo）
#[inline]
pub fn bpm_to_tempo(bpm: f64) -> u32 {
    (60_000_000.0 / bpm).round() as u32
}

/// 将微秒每拍（tempo）转换为 BPM
#[inline]
pub fn tempo_to_bpm(tempo: u32) -> f64 {
    60_000_000.0 / tempo as f64
}

/// LMPJ 文件数据结构（用于序列化/反序列化）
///
/// LMPJ 是 Lumino 原生工程格式。`midi_data` 存储从内存中 `MidiDocument` 重建的
/// MIDI 字节（含用户编辑的 tempo 等变动），加载时从中重建 `MidiDocument`。
///
/// **关键原则**：LMPJ 保存/加载完全不依赖原始 .mid 文件——工程数据自包含。
/// 保存时重建 midi_data 从内存 document，加载时从 midi_data 重建 document。
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct LmpjData {
    /// MIDI 元信息（路径、音轨数、音符数、时长等）。
    pub info: MidiInfo,
    /// 从内存 MidiDocument 重建的 MIDI 字节（含用户编辑）。
    /// 保存时由 lumino-export 从 document 导出，加载时由 loader 重建 document。
    pub midi_data: Option<Vec<u8>>,
}

impl LmpjData {
    /// 转换为 ParsedMidi，不保留 midi_data。
    ///
    /// 调用方应在加载 LMPJ 文件后调用此方法，然后使用 `midi_data` 构建 `MidiDocument`。
    /// 见 `loader::parsed_midi::build_document_from_midi_bytes`。
    pub fn to_parsed_midi(self) -> ParsedMidi {
        ParsedMidi {
            info: self.info,
            document: None,
            // 旧 LMPJ 格式无 stats 段，历史累计时间按 0 处理
            accumulated_editing_secs: 0.0,
            // 旧 LMPJ 格式无作者/版权字段，按空处理
            author: String::new(),
            copyright: String::new(),
            use10: false,
            // 旧 LMPJ 格式无 i2m 参数，按默认处理
            i2m: None,
            // 旧 LMPJ 格式无端口音色库映射，按默认（全部回退全局）处理
            port_soundfonts: PortSoundfontMap::default(),
            // LMPJ 不含解析期 EOT 诊断（非工程数据）
            timing_report: LoadTimingReport::default(),
        }
    }
}
