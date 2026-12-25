//! 事件列表查询层：事件源规划与 k 路堆归并。
//!
//! 性能约束：
//! - 不构建全量事件列表、不做全量排序；
//! - 每个事件源按游标惰性读取单条候选（`ChunkedList::iter_window`，禁止 `iter().skip(n)`）；
//! - 每页用 `BinaryHeap` 做 k 路归并，仅保留每源 1 条堆项，凑满一页即停；
//! - 总行数只取各源长度之和；PC / 文本采用按轨派生索引，查询 O(1)。

mod source;

use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::sync::Arc;

use lumino_editor_state::EditorData;
use lumino_midi_model::{MidiDocument, NoteEvent};
use lumino_note_core::automation::AutomationTarget;

use super::EVENT_PAGE_SIZE;
use super::ShellRow;
use super::state::{EventListFilter, EventListScope, PcEventRow};
use source::HeapEntry;
pub(crate) use source::SourceRef;

/// 模型层按作用域 / 过滤条件预先取出的辅助派生源。
#[derive(Default)]
pub(crate) struct AuxSources {
    pub(crate) pc_rows: Option<Arc<Vec<PcEventRow>>>,
    /// 当前作用域可见空壳（模型层按壳表 + 作用域预过滤排序）。
    pub(crate) shells: Option<Arc<Vec<ShellRow>>>,
    pub(crate) lyrics_indices: Option<Arc<Vec<usize>>>,
    pub(crate) text_event_indices: Option<Arc<Vec<usize>>>,
    pub(crate) markers_indices: Option<Arc<Vec<usize>>>,
}

/// 查询范围上下文：作用域、过滤条件与 conductor 轨 id（文档音轨索引）。
#[derive(Debug, Clone, Copy)]
pub(crate) struct QuerySpec {
    pub(crate) scope: EventListScope,
    pub(crate) filter: EventListFilter,
    pub(crate) conductor_track: Option<usize>,
}

/// 事件大类（决定排序 rank 与类型列显示）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EventKind {
    Notes,
    Automation,
    ProgramChange,
    Text,
    Tempo,
    TimeSignature,
    KeySignature,
    Markers,
    /// 会话空壳（排序 rank 取锚行 rank，见 source 的 sort_key 覆盖）。
    Shell,
}

impl EventKind {
    /// 同 tick 下的类型排序 rank（与过滤项固定顺序一致）。
    pub(crate) fn type_rank(self) -> u8 {
        match self {
            EventKind::Notes => 0,
            EventKind::Automation => 1,
            EventKind::ProgramChange => 2,
            EventKind::Text => 3,
            EventKind::Tempo => 4,
            EventKind::TimeSignature => 5,
            EventKind::KeySignature => 6,
            EventKind::Markers => 7,
            // 空壳占位：真实排序 rank 由锚行 rank 覆盖（见 source::sort_key）。
            EventKind::Shell => 0,
        }
    }
}

/// 候选事件负载（读取时解码 / 拷贝，脱离文档借用）。
#[derive(Debug, Clone)]
pub(crate) enum EventPayload {
    Note(NoteEvent),
    Automation {
        target: AutomationTarget,
        value: u16,
        /// lane 通道（行编辑物化继承用）。
        channel: u8,
    },
    /// 会话空壳快照（尚无真实事件对应）。
    Shell(ShellRow),
    ProgramChange {
        program: u8,
        channel: u8,
    },
    TextEvent {
        meta_type: u8,
        decoded: String,
    },
    Lyric {
        decoded: String,
    },
    Tempo {
        bpm: f32,
    },
    TimeSignature {
        numerator: u8,
        denominator: u8,
    },
    KeySignature {
        sharps: i8,
        is_minor: bool,
    },
    Marker {
        decoded: String,
    },
}

/// 归并后的单行（尚未格式化为 ui 模型）。
pub(crate) struct MergedRow {
    pub(crate) tick: u32,
    pub(crate) kind: EventKind,
    /// 该事件自身所属文档音轨（全局 / Conductor 元事件可能指向 conductor 轨）。
    pub(crate) track: Option<u16>,
    /// 排序次序分量（透传候选，供行锚构建：空壳插入/改型紧邻定位）。
    pub(crate) secondary: u32,
    /// 排序时长分量（音符为 gate，其余为 0）。
    pub(crate) duration: u32,
    pub(crate) payload: EventPayload,
}

/// 归并输出：当前页行数据与各源下一页起始游标。
pub(crate) struct MergedPage {
    pub(crate) rows: Vec<MergedRow>,
    pub(crate) next_cursors: Vec<usize>,
}

fn conductor_track_u16(conductor_track: Option<usize>) -> Option<u16> {
    conductor_track.and_then(|track_id| u16::try_from(track_id).ok())
}

/// 压入 conductor 元事件源（速度 / 拍号 / 调号），`track` 指向 conductor 轨。
fn push_meta_sources<'a>(
    sources: &mut Vec<SourceRef<'a>>,
    document: &'a MidiDocument,
    filter: EventListFilter,
    conductor_track: Option<usize>,
) {
    let track = conductor_track_u16(conductor_track);
    if filter.tempo && !document.tempo_changes.is_empty() {
        sources.push(SourceRef::Tempo {
            items: &document.tempo_changes,
            track,
        });
    }
    if filter.time_signature && !document.time_signatures.is_empty() {
        sources.push(SourceRef::TimeSignature {
            items: &document.time_signatures,
            track,
        });
    }
    if filter.key_signature && !document.key_signatures.is_empty() {
        sources.push(SourceRef::KeySignature {
            items: &document.key_signatures,
            track,
        });
    }
}

/// 压入全局文本与标记源（全轨不过滤）。
fn push_global_text<'a>(
    sources: &mut Vec<SourceRef<'a>>,
    document: &'a MidiDocument,
    filter: EventListFilter,
) {
    if filter.text && !document.lyrics.is_empty() {
        sources.push(SourceRef::LyricsAll {
            items: &document.lyrics,
        });
    }
    if filter.text && !document.text_events.is_empty() {
        sources.push(SourceRef::TextEventsAll {
            items: &document.text_events,
        });
    }
    if filter.markers && !document.markers.is_empty() {
        sources.push(SourceRef::Markers {
            items: &document.markers,
        });
    }
}

/// 压入全局作用域下的全轨音符 / 自动化 / PC 源。
fn push_global_tracks<'a>(
    sources: &mut Vec<SourceRef<'a>>,
    data: &'a EditorData,
    document: &'a MidiDocument,
    filter: EventListFilter,
    aux: &mut AuxSources,
) {
    if filter.notes {
        for (index, list) in document.notes.iter().enumerate() {
            if !list.is_empty() {
                sources.push(SourceRef::Notes {
                    list,
                    track: u16::try_from(index).ok(),
                });
            }
        }
    }
    if filter.automation {
        for lane in &data.automation_lanes {
            if !lane.events.is_empty() {
                sources.push(SourceRef::Automation {
                    lane: lane.as_ref(),
                });
            }
        }
    }
    if filter.program_change
        && let Some(rows) = aux.pc_rows.take().filter(|rows| !rows.is_empty())
    {
        sources.push(SourceRef::ProgramChange { rows });
    }
}

/// 压入单轨事件源（音符 / 自动化 / PC / 该轨歌词与文本元事件）。
fn push_track_events<'a>(
    sources: &mut Vec<SourceRef<'a>>,
    data: &'a EditorData,
    document: &'a MidiDocument,
    track_id: usize,
    filter: EventListFilter,
    aux: &mut AuxSources,
) {
    let track_u16 = u16::try_from(track_id).ok();
    if filter.notes
        && let Some(list) = document.notes.get(track_id).filter(|list| !list.is_empty())
    {
        sources.push(SourceRef::Notes {
            list,
            track: track_u16,
        });
    }
    if filter.automation
        && let Some(target_track) = track_u16
    {
        for lane in &data.automation_lanes {
            if lane.track == target_track && !lane.events.is_empty() {
                sources.push(SourceRef::Automation {
                    lane: lane.as_ref(),
                });
            }
        }
    }
    if filter.program_change
        && let Some(rows) = aux.pc_rows.take().filter(|rows| !rows.is_empty())
    {
        sources.push(SourceRef::ProgramChange { rows });
    }
    if filter.text {
        if let Some(indices) = aux
            .lyrics_indices
            .take()
            .filter(|indices| !indices.is_empty() && !document.lyrics.is_empty())
        {
            sources.push(SourceRef::LyricsTrack {
                items: &document.lyrics,
                indices,
            });
        }
        if let Some(indices) = aux
            .text_event_indices
            .take()
            .filter(|indices| !indices.is_empty() && !document.text_events.is_empty())
        {
            sources.push(SourceRef::TextEventsTrack {
                items: &document.text_events,
                indices,
            });
        }
    }
}

/// 按作用域与过滤开关构建有序事件源列表。
///
/// - 全局：所有音轨的音符 / 自动化 / PC / 全部歌词、文本与标记，加 conductor 元事件；
/// - Conductor：速度 / 拍号 / 调号 / 该轨标记 / 歌词 / 文本及 conductor 轨自身事件；
/// - 轨道：该轨音符 / 自动化 lanes / PC / 该轨歌词与文本元事件，不含标记与全局元事件；
/// - 无文档：返回空源列表。
pub(crate) fn build_sources<'a>(
    data: &'a EditorData,
    document: Option<&'a MidiDocument>,
    spec: QuerySpec,
    mut aux: AuxSources,
) -> Vec<SourceRef<'a>> {
    let Some(document) = document else {
        return Vec::new();
    };
    let QuerySpec {
        scope,
        filter,
        conductor_track,
    } = spec;
    let mut sources = Vec::new();
    match scope {
        EventListScope::Global => {
            push_meta_sources(&mut sources, document, filter, conductor_track);
            push_global_text(&mut sources, document, filter);
            push_global_tracks(&mut sources, data, document, filter, &mut aux);
        }
        EventListScope::Conductor => {
            let Some(track_id) = conductor_track else {
                return sources;
            };
            push_meta_sources(&mut sources, document, filter, Some(track_id));
            if filter.markers
                && let Some(indices) = aux
                    .markers_indices
                    .take()
                    .filter(|indices| !indices.is_empty() && !document.markers.is_empty())
            {
                sources.push(SourceRef::MarkersTrack {
                    items: &document.markers,
                    indices,
                });
            }
            push_track_events(&mut sources, data, document, track_id, filter, &mut aux);
        }
        EventListScope::Track(track_id) => {
            push_track_events(&mut sources, data, document, track_id, filter, &mut aux);
        }
    }
    // 空壳合成源恒置末位（源序号稳定，缓存键含 shell_gen 变化即重建）；
    // 筛选类别不参与过滤——未物化空壳只看作用域（见 shell 子模块）。
    if let Some(shells) = aux.shells.take().filter(|rows| !rows.is_empty()) {
        sources.push(SourceRef::Shells { rows: shells });
    }
    sources
}

/// 从给定各源起始游标归并出下一页（最多 `EVENT_PAGE_SIZE` 行）并返回下一页游标。
///
/// 每个源只保留当前游标 1 条候选在 `BinaryHeap` 中，弹出后再惰性 peek 下一条，
/// 避免按源预加载整页窗口造成的内存与比较开销。
pub(crate) fn merge_page(sources: &[SourceRef<'_>], start_cursors: &[usize]) -> MergedPage {
    let mut cursors: Vec<usize> = sources
        .iter()
        .enumerate()
        .map(|(source_index, source)| {
            start_cursors
                .get(source_index)
                .copied()
                .unwrap_or(0)
                .min(source.len())
        })
        .collect();
    let mut heap: BinaryHeap<Reverse<HeapEntry>> = BinaryHeap::with_capacity(sources.len());
    for (source_index, source) in sources.iter().enumerate() {
        if let Some(candidate) = source.candidate_at(cursors[source_index], source_index) {
            heap.push(Reverse(HeapEntry::new(candidate)));
        }
    }

    let mut rows: Vec<MergedRow> = Vec::with_capacity(EVENT_PAGE_SIZE);
    for _ in 0..EVENT_PAGE_SIZE {
        let Some(Reverse(entry)) = heap.pop() else {
            break;
        };
        let source_index = entry.candidate.source_index;
        let next_cursor = entry.candidate.cursor_index.saturating_add(1);
        cursors[source_index] = next_cursor;
        rows.push(MergedRow {
            tick: entry.candidate.tick,
            kind: entry.candidate.kind,
            track: entry.candidate.track,
            secondary: entry.candidate.secondary,
            duration: entry.candidate.duration,
            payload: entry.candidate.payload,
        });
        if let Some(next) = sources[source_index].candidate_at(next_cursor, source_index) {
            heap.push(Reverse(HeapEntry::new(next)));
        }
    }

    MergedPage {
        rows,
        next_cursors: cursors,
    }
}
