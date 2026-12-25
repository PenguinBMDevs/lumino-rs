//! 事件列表行组装：归并行 -> 分格模型（类型/格子/引用/锚）。
//!
//! 按 payload 类型分流：音符三格、CC 两格、Bend 一格带符号、空壳按已选类型
//! 产空格、其它事件一格只读整文本。格子值域与行引用在此一次产出，绘制层只读。

use std::collections::HashSet;

use lumino_core::automation::cc_value_range;
use lumino_core::i18n::{Language, tr_in};
use lumino_message::EventListRowKind as MessageRowKind;
use lumino_midi_model::NoteEvent;
use lumino_note_core::automation::AutomationTarget;
use lumino_ui_egui::chrome::{
    EventListDetailCellModel, EventListDetailField, EventListEditableKind, EventListNoteRef,
    EventListRowAnchorModel, EventListRowModel, EventListRowRef, EventListSelectionNote,
};

use super::super::ShellRow;
use super::super::format::{
    BarLookup, format_automation_detail, format_key_signature, format_program_change_detail,
    format_tempo_detail, format_text_event_detail, format_time_signature_detail,
};
use super::super::query::{EventKind, EventPayload, MergedRow};

/// 行组装中间产物（按 payload 类型分流填充格子与引用）。
struct RowParts {
    cells: Vec<EventListDetailCellModel>,
    row_ref: EventListRowRef,
    editable_kind: Option<EventListEditableKind>,
    /// 类型列文案（空壳取已选类型文案；真实行取 kind_label）。
    kind_text: String,
    /// 锚通道（物化/转壳继承；未知为 0）。
    channel: u8,
}

pub(super) fn row_from_merged(
    row: MergedRow,
    bar_lookup: &BarLookup,
    lang: Language,
    selected_notes: Option<&HashSet<EventListSelectionNote>>,
    max_key: u16,
    conductor_track: Option<u16>,
) -> EventListRowModel {
    let MergedRow {
        tick,
        kind,
        track,
        secondary,
        duration,
        payload,
    } = row;
    let position = bar_lookup.format(tick);
    let (parts, note_ref, anchor_kind_rank) =
        payload_parts(payload, kind, track, tick, lang, max_key);
    let selected = match (selected_notes, note_ref) {
        (Some(set), Some(note)) => set.contains(&EventListSelectionNote { track, note }),
        _ => false,
    };
    EventListRowModel {
        position,
        kind: parts.kind_text,
        cells: parts.cells,
        tick,
        track,
        note: note_ref,
        selected,
        editable_kind: parts.editable_kind,
        // 指挥轨禁 Bend（与力度面板同口径）：选择器隐藏项，处理器再拦截。
        allow_bend: match (track, conductor_track) {
            (Some(row_track), Some(conductor)) => row_track != conductor,
            _ => true,
        },
        row_ref: parts.row_ref,
        anchor: EventListRowAnchorModel {
            tick,
            track,
            channel: parts.channel,
            kind_rank: anchor_kind_rank,
            secondary,
            duration,
        },
    }
}

/// 按 payload 分流产出格子/引用/锚 rank（音符额外回传 note_ref 供选中匹配）。
fn payload_parts(
    payload: EventPayload,
    kind: EventKind,
    track: Option<u16>,
    tick: u32,
    lang: Language,
    max_key: u16,
) -> (RowParts, Option<EventListNoteRef>, u8) {
    let rank = kind.type_rank();
    match payload {
        EventPayload::Note(note) => {
            let (parts, note_ref) = note_parts(&note, track, kind, lang, max_key);
            (parts, Some(note_ref), rank)
        }
        EventPayload::Automation {
            target,
            value,
            channel,
        } => (
            automation_parts(&target, value, channel, track, tick, lang),
            None,
            rank,
        ),
        EventPayload::Shell(shell) => (shell_parts(&shell, lang, max_key), None, shell.kind_rank),
        EventPayload::ProgramChange { program, channel } => (
            simple_parts(
                format_program_change_detail(program, channel),
                kind,
                lang,
                channel,
            ),
            None,
            rank,
        ),
        EventPayload::TextEvent { meta_type, decoded } => (
            simple_parts(format_text_event_detail(meta_type, &decoded), kind, lang, 0),
            None,
            rank,
        ),
        EventPayload::Lyric { decoded } | EventPayload::Marker { decoded } => {
            (simple_parts(decoded, kind, lang, 0), None, rank)
        }
        EventPayload::Tempo { bpm } => (
            simple_parts(format_tempo_detail(bpm), kind, lang, 0),
            None,
            rank,
        ),
        EventPayload::TimeSignature {
            numerator,
            denominator,
        } => (
            simple_parts(
                format_time_signature_detail(numerator, denominator),
                kind,
                lang,
                0,
            ),
            None,
            rank,
        ),
        EventPayload::KeySignature { sharps, is_minor } => (
            simple_parts(format_key_signature(sharps, is_minor), kind, lang, 0),
            None,
            rank,
        ),
    }
}

/// 真实音符行：三格可编辑 + 按值引用（回传 note_ref 供选中标记匹配）。
fn note_parts(
    note: &NoteEvent,
    track: Option<u16>,
    kind: EventKind,
    lang: Language,
    max_key: u16,
) -> (RowParts, EventListNoteRef) {
    let gate = note.end_tick.saturating_sub(note.start_tick);
    let this_note = EventListNoteRef {
        start_tick: note.start_tick,
        end_tick: note.end_tick,
        key: note.key,
        velocity: note.velocity,
        release_velocity: note.release_velocity,
        channel: note.channel,
    };
    let parts = RowParts {
        cells: note_cells(
            Some(i32::from(note.key)),
            Some(i32::from(note.velocity)),
            Some(i32::try_from(gate).unwrap_or(i32::MAX)),
            max_key,
        ),
        row_ref: match track {
            Some(track_id) => EventListRowRef::Note {
                track: track_id,
                note: this_note,
            },
            None => EventListRowRef::Other,
        },
        editable_kind: Some(EventListEditableKind::Note),
        kind_text: kind_label(kind, lang).to_string(),
        channel: note.channel,
    };
    (parts, this_note)
}

/// 只读整文本行（PC/文本/歌词/标记/速度/拍号/调号共用一格）。
fn simple_parts(text: String, kind: EventKind, lang: Language, channel: u8) -> RowParts {
    RowParts {
        cells: vec![readonly_cell(text)],
        row_ref: EventListRowRef::Other,
        editable_kind: None,
        kind_text: kind_label(kind, lang).to_string(),
        channel,
    }
}

/// 只读格（field=None，双击不进编辑；无类别标签）。
fn readonly_cell(text: String) -> EventListDetailCellModel {
    EventListDetailCellModel {
        label: String::new(),
        text,
        field: None,
        min: 0,
        max: 0,
    }
}

/// 可编辑格（左侧小类别文字由 `label` 给出；未填的空壳格 text 为空串）。
fn editable_cell(
    value: Option<i32>,
    field: EventListDetailField,
    label: &str,
    min: i32,
    max: i32,
) -> EventListDetailCellModel {
    EventListDetailCellModel {
        label: label.to_string(),
        text: value.map_or_else(String::new, |value| value.to_string()),
        field: Some(field),
        min,
        max,
    }
}

/// 音符三格：key / vel / gate（gate 下限 1 与批量编辑同口径）。
fn note_cells(
    key: Option<i32>,
    velocity: Option<i32>,
    gate: Option<i32>,
    max_key: u16,
) -> Vec<EventListDetailCellModel> {
    vec![
        editable_cell(key, EventListDetailField::Key, "key", 0, i32::from(max_key)),
        editable_cell(velocity, EventListDetailField::Velocity, "vel", 0, 127),
        editable_cell(gate, EventListDetailField::Gate, "gate", 1, i32::MAX),
    ]
}

/// 自动化行分流：CC 两格可编辑、Bend 一格带符号可编辑、RPN/NRPN 整文本只读。
fn automation_parts(
    target: &AutomationTarget,
    value: u16,
    channel: u8,
    track: Option<u16>,
    tick: u32,
    lang: Language,
) -> RowParts {
    let kind_text = kind_label(EventKind::Automation, lang).to_string();
    match target {
        AutomationTarget::CC { controller } => {
            let (lo, hi) = cc_value_range(*controller);
            RowParts {
                cells: vec![
                    editable_cell(
                        Some(i32::from(*controller)),
                        EventListDetailField::CcNumber,
                        "CC",
                        0,
                        127,
                    ),
                    editable_cell(
                        Some(i32::from(value)),
                        EventListDetailField::CcValue,
                        "val",
                        i32::from(lo),
                        i32::from(hi),
                    ),
                ],
                row_ref: match track {
                    Some(track_id) => EventListRowRef::Cc {
                        track: track_id,
                        channel,
                        tick,
                        controller: *controller,
                        value,
                    },
                    None => EventListRowRef::Other,
                },
                editable_kind: Some(EventListEditableKind::Cc),
                // 类型列对可编辑行显示三类名（与类型选择器选项一致）；
                // RPN/NRPN 不可编辑仍归「自动化」。
                kind_text: "CC".to_string(),
                channel,
            }
        }
        AutomationTarget::PitchBend => {
            let signed = i32::from(value).saturating_sub(8192).clamp(-8192, 8191);
            RowParts {
                cells: vec![editable_cell(
                    Some(signed),
                    EventListDetailField::BendValue,
                    "Bend",
                    -8192,
                    8191,
                )],
                row_ref: match track {
                    Some(track_id) => EventListRowRef::Bend {
                        track: track_id,
                        channel,
                        tick,
                        value,
                    },
                    None => EventListRowRef::Other,
                },
                editable_kind: Some(EventListEditableKind::Bend),
                kind_text: "Bend".to_string(),
                channel,
            }
        }
        AutomationTarget::Rpn { .. } | AutomationTarget::Nrpn { .. } => RowParts {
            cells: vec![readonly_cell(format_automation_detail(target, value))],
            row_ref: EventListRowRef::Other,
            editable_kind: None,
            kind_text,
            channel,
        },
    }
}

/// 空壳行分流：未定型一格留空；已定型按类型产空格（已填值回显）。
fn shell_parts(shell: &ShellRow, lang: Language, max_key: u16) -> RowParts {
    let (cells, editable_kind, kind_text) = match shell.kind {
        Some(MessageRowKind::Note) => (
            note_cells(shell.key, shell.velocity, shell.gate, max_key),
            Some(EventListEditableKind::Note),
            kind_label(EventKind::Notes, lang).to_string(),
        ),
        Some(MessageRowKind::Cc) => {
            let controller = shell.cc_number.unwrap_or(0).clamp(0, 127) as u8;
            let (lo, hi) = cc_value_range(controller);
            (
                vec![
                    editable_cell(
                        shell.cc_number,
                        EventListDetailField::CcNumber,
                        "CC",
                        0,
                        127,
                    ),
                    editable_cell(
                        shell.cc_value,
                        EventListDetailField::CcValue,
                        "val",
                        i32::from(lo),
                        i32::from(hi),
                    ),
                ],
                Some(EventListEditableKind::Cc),
                "CC".to_string(),
            )
        }
        Some(MessageRowKind::Bend) => (
            vec![editable_cell(
                shell.bend_value,
                EventListDetailField::BendValue,
                "Bend",
                -8192,
                8191,
            )],
            Some(EventListEditableKind::Bend),
            "Bend".to_string(),
        ),
        None => (vec![readonly_cell(String::new())], None, String::new()),
    };
    RowParts {
        cells,
        row_ref: EventListRowRef::Shell(shell.id),
        editable_kind,
        kind_text,
        channel: shell.channel,
    }
}

fn kind_label(kind: EventKind, lang: Language) -> &'static str {
    match kind {
        EventKind::Notes => tr_in("音符", lang),
        EventKind::Automation => tr_in("自动化", lang),
        EventKind::ProgramChange => tr_in("音色切换", lang),
        EventKind::Text => tr_in("文本", lang),
        EventKind::Tempo => tr_in("速度", lang),
        EventKind::TimeSignature => tr_in("拍号", lang),
        EventKind::KeySignature => tr_in("调号", lang),
        EventKind::Markers => tr_in("标记", lang),
        // 空壳类型文案由 shell_parts 按已选类型给出（未定型为空串）。
        EventKind::Shell => "",
    }
}
