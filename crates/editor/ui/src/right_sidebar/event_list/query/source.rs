//! 事件源描述符与单条候选读取：按游标惰性 peek，不做整页预加载。

use std::cmp::Ordering;
use std::sync::Arc;

use lumino_midi_model::{ChunkedList, NoteEvent};
use lumino_note_core::automation::AutomationLane;

use super::super::ShellRow;
use super::super::format::decode_text;
use super::super::state::PcEventRow;
use super::{EventKind, EventPayload};

/// 归并候选：携带固定总序排序键、自身音轨与负载。
pub(super) struct Candidate {
    pub(super) tick: u32,
    pub(super) kind: EventKind,
    pub(super) secondary: u32,
    pub(super) duration: u32,
    pub(super) track: Option<u16>,
    /// 前后偏置（真实事件恒 0；空壳 -1 = 锚行前、1 = 锚行后，见 CandidateKey）。
    pub(super) order_bias: i8,
    pub(super) source_index: usize,
    pub(super) cursor_index: usize,
    pub(super) payload: EventPayload,
}

/// 固定总序键：`(tick, type_rank, secondary, duration, track, order_bias, source_index, cursor_index)`。
/// `order_bias` 对真实事件恒 0，故既有真实事件相对次序与改造前逐位一致；
/// 空壳借 ±1 实现「紧邻锚行前/后」。
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct CandidateKey {
    tick: u32,
    kind_rank: u8,
    secondary: u32,
    duration: u32,
    track: Option<u16>,
    order_bias: i8,
    source_index: usize,
    cursor_index: usize,
}

impl Candidate {
    fn sort_key(&self) -> CandidateKey {
        // 空壳的 rank 取锚行 rank（保紧邻），不取 EventKind::Shell 的占位 0。
        let kind_rank = match &self.payload {
            EventPayload::Shell(shell) => shell.kind_rank,
            _ => self.kind.type_rank(),
        };
        CandidateKey {
            tick: self.tick,
            kind_rank,
            secondary: self.secondary,
            duration: self.duration,
            track: self.track,
            order_bias: self.order_bias,
            source_index: self.source_index,
            cursor_index: self.cursor_index,
        }
    }
}

/// 堆项只按固定总序键比较（键含源序号与游标，跨源唯一）。
pub(super) struct HeapEntry {
    key: CandidateKey,
    pub(super) candidate: Candidate,
}

impl HeapEntry {
    pub(super) fn new(candidate: Candidate) -> Self {
        let key = candidate.sort_key();
        Self { key, candidate }
    }
}

impl PartialEq for HeapEntry {
    fn eq(&self, other: &Self) -> bool {
        self.key == other.key
    }
}

impl Eq for HeapEntry {}

impl PartialOrd for HeapEntry {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for HeapEntry {
    fn cmp(&self, other: &Self) -> Ordering {
        self.key.cmp(&other.key)
    }
}

/// 单一事件源的只读描述符（按游标惰性读取单条候选）。
pub(crate) enum SourceRef<'a> {
    Notes {
        list: &'a ChunkedList<NoteEvent>,
        track: Option<u16>,
    },
    Automation {
        lane: &'a AutomationLane,
    },
    ProgramChange {
        rows: Arc<Vec<PcEventRow>>,
    },
    LyricsAll {
        items: &'a [(u32, u16, Vec<u8>)],
    },
    LyricsTrack {
        items: &'a [(u32, u16, Vec<u8>)],
        indices: Arc<Vec<usize>>,
    },
    TextEventsAll {
        items: &'a [(u32, u16, u8, Vec<u8>)],
    },
    TextEventsTrack {
        items: &'a [(u32, u16, u8, Vec<u8>)],
        indices: Arc<Vec<usize>>,
    },
    Tempo {
        items: &'a [(u32, f32)],
        track: Option<u16>,
    },
    TimeSignature {
        items: &'a [(u32, u8, u8)],
        track: Option<u16>,
    },
    KeySignature {
        items: &'a [(u32, i8, bool)],
        track: Option<u16>,
    },
    Markers {
        items: &'a [(u32, u16, Vec<u8>)],
    },
    MarkersTrack {
        items: &'a [(u32, u16, Vec<u8>)],
        indices: Arc<Vec<usize>>,
    },
    /// 会话空壳合成源（已按作用域过滤并按总序预排序）。
    Shells {
        rows: Arc<Vec<ShellRow>>,
    },
}

fn note_candidate(
    note: &NoteEvent,
    track: Option<u16>,
    source_index: usize,
    cursor_index: usize,
) -> Candidate {
    Candidate {
        tick: note.start_tick,
        kind: EventKind::Notes,
        secondary: u32::from(note.key),
        duration: note.end_tick.saturating_sub(note.start_tick),
        track,
        order_bias: 0,
        source_index,
        cursor_index,
        payload: EventPayload::Note(*note),
    }
}

fn lyric_candidate(
    item: &(u32, u16, Vec<u8>),
    source_index: usize,
    cursor_index: usize,
) -> Candidate {
    Candidate {
        tick: item.0,
        kind: EventKind::Text,
        secondary: 0,
        duration: 0,
        track: Some(item.1),
        order_bias: 0,
        source_index,
        cursor_index,
        payload: EventPayload::Lyric {
            decoded: decode_text(&item.2),
        },
    }
}

fn text_event_candidate(
    item: &(u32, u16, u8, Vec<u8>),
    source_index: usize,
    cursor_index: usize,
) -> Candidate {
    Candidate {
        tick: item.0,
        kind: EventKind::Text,
        secondary: 0,
        duration: 0,
        track: Some(item.1),
        order_bias: 0,
        source_index,
        cursor_index,
        payload: EventPayload::TextEvent {
            meta_type: item.2,
            decoded: decode_text(&item.3),
        },
    }
}

fn marker_candidate(
    item: &(u32, u16, Vec<u8>),
    source_index: usize,
    cursor_index: usize,
) -> Candidate {
    Candidate {
        tick: item.0,
        kind: EventKind::Markers,
        secondary: 0,
        duration: 0,
        track: Some(item.1),
        order_bias: 0,
        source_index,
        cursor_index,
        payload: EventPayload::Marker {
            decoded: decode_text(&item.2),
        },
    }
}

impl SourceRef<'_> {
    /// 该源总长度（O(1)）。
    pub(crate) fn len(&self) -> usize {
        match self {
            SourceRef::Notes { list, .. } => list.len(),
            SourceRef::Automation { lane } => lane.events.len(),
            SourceRef::ProgramChange { rows } => rows.len(),
            SourceRef::Shells { rows } => rows.len(),
            SourceRef::LyricsAll { items } | SourceRef::Markers { items } => items.len(),
            SourceRef::LyricsTrack { indices, .. } | SourceRef::MarkersTrack { indices, .. } => {
                indices.len()
            }
            SourceRef::TextEventsAll { items } => items.len(),
            SourceRef::TextEventsTrack { indices, .. } => indices.len(),
            SourceRef::Tempo { items, .. } => items.len(),
            SourceRef::TimeSignature { items, .. } => items.len(),
            SourceRef::KeySignature { items, .. } => items.len(),
        }
    }

    /// 读取游标处的单条候选（惰性 peek，不预加载整页窗口）。
    pub(super) fn candidate_at(
        &self,
        cursor_index: usize,
        source_index: usize,
    ) -> Option<Candidate> {
        match self {
            SourceRef::Notes { list, track } => {
                let (_, note) = list
                    .iter_window(cursor_index, cursor_index.saturating_add(1))
                    .next()?;
                Some(note_candidate(note, *track, source_index, cursor_index))
            }
            SourceRef::Automation { lane } => {
                let event = lane.events.get(cursor_index)?;
                Some(Candidate {
                    tick: event.tick,
                    kind: EventKind::Automation,
                    secondary: u32::from(event.value),
                    duration: 0,
                    track: Some(lane.track),
                    order_bias: 0,
                    source_index,
                    cursor_index,
                    payload: EventPayload::Automation {
                        target: lane.target.clone(),
                        value: event.value,
                        channel: lane.channel,
                    },
                })
            }
            SourceRef::ProgramChange { rows } => {
                let row = rows.get(cursor_index)?;
                Some(Candidate {
                    tick: row.tick,
                    kind: EventKind::ProgramChange,
                    secondary: u32::from(row.program),
                    duration: 0,
                    track: Some(row.track),
                    order_bias: 0,
                    source_index,
                    cursor_index,
                    payload: EventPayload::ProgramChange {
                        program: row.program,
                        channel: row.channel,
                    },
                })
            }
            SourceRef::LyricsAll { items } => Some(lyric_candidate(
                items.get(cursor_index)?,
                source_index,
                cursor_index,
            )),
            SourceRef::LyricsTrack { items, indices } => {
                let item = items.get(*indices.get(cursor_index)?)?;
                Some(lyric_candidate(item, source_index, cursor_index))
            }
            SourceRef::TextEventsAll { items } => Some(text_event_candidate(
                items.get(cursor_index)?,
                source_index,
                cursor_index,
            )),
            SourceRef::TextEventsTrack { items, indices } => {
                let item = items.get(*indices.get(cursor_index)?)?;
                Some(text_event_candidate(item, source_index, cursor_index))
            }
            SourceRef::Tempo { items, track } => {
                let item = items.get(cursor_index)?;
                Some(Candidate {
                    tick: item.0,
                    kind: EventKind::Tempo,
                    secondary: 0,
                    duration: 0,
                    track: *track,
                    order_bias: 0,
                    source_index,
                    cursor_index,
                    payload: EventPayload::Tempo { bpm: item.1 },
                })
            }
            SourceRef::TimeSignature { items, track } => {
                let item = items.get(cursor_index)?;
                Some(Candidate {
                    tick: item.0,
                    kind: EventKind::TimeSignature,
                    secondary: (u32::from(item.1) << 8) | u32::from(item.2),
                    duration: 0,
                    track: *track,
                    order_bias: 0,
                    source_index,
                    cursor_index,
                    payload: EventPayload::TimeSignature {
                        numerator: item.1,
                        denominator: item.2,
                    },
                })
            }
            SourceRef::KeySignature { items, track } => {
                let item = items.get(cursor_index)?;
                let sharps_order = (i32::from(item.1) + 128) as u32;
                Some(Candidate {
                    tick: item.0,
                    kind: EventKind::KeySignature,
                    secondary: (sharps_order << 1) | u32::from(item.2),
                    duration: 0,
                    track: *track,
                    order_bias: 0,
                    source_index,
                    cursor_index,
                    payload: EventPayload::KeySignature {
                        sharps: item.1,
                        is_minor: item.2,
                    },
                })
            }
            SourceRef::Markers { items } => Some(marker_candidate(
                items.get(cursor_index)?,
                source_index,
                cursor_index,
            )),
            SourceRef::MarkersTrack { items, indices } => {
                let item = items.get(*indices.get(cursor_index)?)?;
                Some(marker_candidate(item, source_index, cursor_index))
            }
            SourceRef::Shells { rows } => {
                let shell = rows.get(cursor_index)?;
                Some(Candidate {
                    tick: shell.tick,
                    kind: EventKind::Shell,
                    secondary: shell.secondary,
                    duration: shell.duration,
                    track: Some(shell.track),
                    order_bias: shell.bias,
                    source_index,
                    cursor_index,
                    payload: EventPayload::Shell(shell.clone()),
                })
            }
        }
    }
}
