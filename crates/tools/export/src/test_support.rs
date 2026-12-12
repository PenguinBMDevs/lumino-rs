//! 测试辅助夹具 — 仅供 `#[cfg(test)]` 使用
//!
//! 构造测试用 `MidiDocument`，供 export crate 内多个单元测试共用，
//! 避免各测试模块重复手搓同一份 14 字段文档。

use lumino_midi_loader::MidiDocument;
use lumino_midi_model::{NoteEvent, track::TrackManager};

/// 构造测试用 `MidiDocument`（字段值与原各测试模块内的副本逐字一致）。
///
/// # 参数
/// * `notes` — 按轨道分组的音符列表
/// * `total_ticks` — 文档总 tick 数
///
/// # 返回值
/// 由给定音符与总 tick 构造的 `MidiDocument`。
pub(crate) fn test_doc(notes: Vec<Vec<NoteEvent>>, total_ticks: u32) -> MidiDocument {
    let track_count = notes.len() as u16;
    MidiDocument {
        notes: notes
            .into_iter()
            .map(lumino_midi_model::ChunkedList::from_sorted)
            .collect(),
        time_signatures: vec![(0, 4, 4)],
        tempo_changes: vec![(0, 120.0)],
        key_signatures: vec![(0, 0, false)],
        control_events: lumino_midi_model::ChunkedList::new(),
        lyrics: vec![],
        markers: vec![],
        text_events: vec![],
        sys_ex: vec![],
        track_names: (0..track_count).map(|_| None).collect(),
        total_ticks,
        track_count,
        tracks: TrackManager::new(track_count),
        division: 480,
        track_ports: vec![],

        track_max_end_ticks: vec![],
    }
}
