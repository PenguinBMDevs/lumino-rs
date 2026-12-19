//! lumino-midi-model — MIDI 数据模型层（纯数据类型 + 文档模型，无 I/O、无音频后端依赖）
//!
//! 该 crate 从 `lumino-midi-loader` 中剥离出核心数据模型类型，位于 `crates/core` 基础设施层，
//! 使消息层、工程层与上层 crate 无需依赖加载器细节即可引用 MIDI 模型。
//!
//! 分层目标：
//! - `lumino-midi-model`（core 层数据模型）：`CompactEvent` / `EventKind` / `MidiDocument` /
//!   `MidiInfo` / `ParsedMidi` / `NoteEvent` ...
//! - `lumino-midi-loader`（audio 层加载器）：重新导出所有模型类型，并实现加载/解析/流式/量化逻辑。
//! - `lumino-message` / `lumino-project`：仅依赖 `lumino-midi-model` 而非加载器。

pub mod chunked_list;
pub mod clipboard;
pub mod compact;
pub mod document;
pub mod eot;
pub mod error;
pub mod info;
pub mod multi_port;
pub mod note_event;
pub mod note_info;
mod note_sort;
pub mod parsed_midi;
pub mod sysex;
pub mod track;

/// Tracy 剖析插桩（`tracy` feature，默认零开销）
mod profiling;

pub use chunked_list::{
    ChunkedList, EVENT_CHUNK_CAPACITY, EVENT_CHUNK_SPLIT, EventTick, SortedRestoreRanges,
    TickIndexedEvents, restore_sorted_vec, sorted_locally_in_slice,
};
pub use compact::{CompactEvent, EventKind};
/// MIDI 文本解码入口（轨名 / 歌词 / 标记 / 文本事件 / 压缩包条目名共用）。
///
/// `decode_midi_text` 带 Latin-1 兜底（永不失败）；`try_decode_midi_text` 只在
/// 多编码探测成功时返回 `Some`，供需要自定义回退策略的调用方使用。
pub use document::scan::{decode_midi_text, try_decode_midi_text};
pub use document::{MidiDocument, TICK_SEARCH_BUFFER, TrackInsertResult, TrackNoteView};
pub use eot::{LoadTimingReport, TrimReport};
pub use error::{LoaderError, LoaderResult};
pub use info::MidiInfo;
/// 控制事件元素类型（`MidiDocument::control_events` 的元素）——
/// 公开字段的类型应可被消费方命名（REND-003 测试需要构造控制事件）。
pub use midly::loader::PackedControlEvent;
pub use note_event::NoteEvent;
pub use note_info::NoteInfo;
pub use parsed_midi::ParsedMidi;
pub use track::{TrackManager, TrackView, TrackVisibility};
