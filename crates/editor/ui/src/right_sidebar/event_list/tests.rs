//! 事件列表面板单元测试。

use std::collections::HashSet;
use std::sync::Arc;

use lumino_core::i18n::Language;
use lumino_editor_state::EditorData;
use lumino_midi_model::{ChunkedList, MidiDocument, NoteEvent, PackedControlEvent, TrackManager};
use lumino_note_core::automation::{
    AutomationEvent, AutomationLane, AutomationTarget, SegmentShape,
};
use lumino_ui_egui::chrome::{EventListFilterKind, EventListScopeModel};

use super::format::{
    BarLookup, decode_text, format_automation_detail, format_key_signature,
    format_program_change_detail, format_tempo_detail, format_text_event_detail,
    format_time_signature_detail, meta_type_label,
};
use super::{
    EVENT_PAGE_SIZE, EventListFilterField, EventListModelInput, EventListScope, EventListState,
};
use crate::sidebar::Track;

mod cache;
mod scope_choices;

fn make_document(track_count: usize) -> MidiDocument {
    MidiDocument {
        notes: (0..track_count).map(|_| ChunkedList::new()).collect(),
        tempo_changes: vec![(0, 120.0)],
        time_signatures: vec![(0, 4, 4)],
        key_signatures: Vec::new(),
        control_events: ChunkedList::new(),
        lyrics: Vec::new(),
        markers: Vec::new(),
        text_events: Vec::new(),
        sys_ex: Vec::new(),
        track_names: (0..track_count)
            .map(|index| Some(format!("Track {index}")))
            .collect(),
        total_ticks: 0,
        track_count: track_count as u16,
        tracks: TrackManager::new(track_count as u16),
        division: 480,
        track_ports: vec![0; track_count],
        track_max_end_ticks: MidiDocument::new_track_max_ticks(track_count),
    }
}

fn make_track(id: usize, name: &str, display_label: &str) -> Track {
    Track {
        id,
        name: name.to_string(),
        port: 0,
        channel: 0,
        display_label: display_label.to_string(),
        is_conductor: false,
        can_delete: true,
        is_muted: false,
        is_soloed: false,
        color: None,
    }
}

fn make_conductor(id: usize) -> Track {
    let mut track = make_track(id, "Conductor", "Conductor");
    track.is_conductor = true;
    track.can_delete = false;
    track
}

fn enable_all_filters(state: &mut EventListState) {
    for field in [
        EventListFilterField::Notes,
        EventListFilterField::Automation,
        EventListFilterField::ProgramChange,
        EventListFilterField::Text,
        EventListFilterField::Tempo,
        EventListFilterField::TimeSignature,
        EventListFilterField::KeySignature,
        EventListFilterField::Markers,
    ] {
        state.set_filter_field(field, true);
    }
}

fn make_input<'a>(
    data: &'a EditorData,
    tracks: &'a [Track],
    current_track: usize,
) -> EventListModelInput<'a> {
    EventListModelInput {
        data,
        tracks,
        tracks_revision: 0,
        language: Language::ZhCn,
        ppq: 480,
        max_key: 127,
        current_track,
        selected_notes: None,
        selection_epoch: 0,
        reveal_row: None,
    }
}

/// 只读详情行首格文本（PC/文本/歌词等单格行断言用）。
fn detail_text(row: &lumino_ui_egui::chrome::EventListRowModel) -> &str {
    row.cells.first().map_or("", |cell| cell.text.as_str())
}

fn data_with_document(document: MidiDocument) -> EditorData {
    let mut data = EditorData::new();
    data.document = Some(document);
    data.event_data_gen = 1;
    data.pc_index_gen = 1;
    data
}

fn make_lane(track: u16, controller: u8, events: Vec<(u32, u16)>) -> AutomationLane {
    AutomationLane {
        target: AutomationTarget::CC { controller },
        track,
        channel: 0,
        events: events
            .into_iter()
            .map(|(tick, value)| AutomationEvent::new(tick, value, SegmentShape::Step))
            .collect(),
    }
}

/// Bend lane（值域原始 0..=16383）。
fn make_bend_lane(track: u16, events: Vec<(u32, u16)>) -> AutomationLane {
    AutomationLane {
        target: AutomationTarget::PitchBend,
        track,
        channel: 0,
        events: events
            .into_iter()
            .map(|(tick, value)| AutomationEvent::new(tick, value, SegmentShape::Step))
            .collect(),
    }
}

#[test]
fn test_bar_lookup_four_four() {
    let lookup = BarLookup::new(480, &[(0, 4, 4)]);
    assert_eq!(lookup.format(0), "1/0");
    assert_eq!(lookup.format(479), "1/479");
    assert_eq!(lookup.format(480), "1/480");
    assert_eq!(lookup.format(1919), "1/1919");
    assert_eq!(lookup.format(1920), "2/0");
    assert_eq!(lookup.format(4000), "3/160");
}

#[test]
fn test_bar_lookup_default_and_three_four() {
    let default_lookup = BarLookup::new(480, &[]);
    assert_eq!(default_lookup.format(0), "1/0");
    assert_eq!(default_lookup.format(1920), "2/0");

    let lookup = BarLookup::new(480, &[(0, 3, 4)]);
    assert_eq!(lookup.format(0), "1/0");
    assert_eq!(lookup.format(1439), "1/1439");
    assert_eq!(lookup.format(1440), "2/0");
    assert_eq!(lookup.format(2880), "3/0");
}

#[test]
fn test_bar_lookup_six_eight() {
    let lookup = BarLookup::new(480, &[(0, 6, 8)]);
    assert_eq!(lookup.format(0), "1/0");
    assert_eq!(lookup.format(1439), "1/1439");
    assert_eq!(lookup.format(1440), "2/0");
    assert_eq!(lookup.format(2880), "3/0");
}

#[test]
fn test_bar_lookup_variable_signatures_and_invalid_inputs() {
    let lookup = BarLookup::new(480, &[(0, 4, 4), (3840, 3, 4), (3840, 3, 4)]);
    assert_eq!(lookup.format(3840), "3/0");
    assert_eq!(lookup.format(5280), "4/0");

    // 首个拍号不在 0：先补 (0, 4, 4)
    let shifted = BarLookup::new(480, &[(960, 3, 4)]);
    assert_eq!(shifted.format(0), "1/0");
    assert_eq!(shifted.format(960), "2/0");
    assert_eq!(shifted.format(2400), "3/0");

    // 非递增输入稳定处理，不 panic
    let unsorted = BarLookup::new(480, &[(1920, 3, 4), (480, 6, 8)]);
    assert_eq!(unsorted.format(0), "1/0");
    assert!(!unsorted.format(1920).is_empty());
}

#[test]
fn test_key_signature_names_and_clamp() {
    assert_eq!(format_key_signature(0, false), "C major");
    assert_eq!(format_key_signature(0, true), "A minor");
    assert_eq!(format_key_signature(2, false), "D major");
    assert_eq!(format_key_signature(-3, false), "Eb major");
    assert_eq!(format_key_signature(1, true), "E minor");
    assert_eq!(format_key_signature(7, false), "C# major");
    assert_eq!(format_key_signature(-7, true), "Ab minor");
    assert_eq!(format_key_signature(9, false), "C# major");
    assert_eq!(format_key_signature(-9, true), "Ab minor");
}

#[test]
fn test_text_decode_and_meta_labels() {
    assert_eq!(decode_text("钢琴".as_bytes()), "钢琴");
    assert_eq!(meta_type_label(0x01), "Text");
    assert_eq!(meta_type_label(0x02), "Copyright");
    assert_eq!(meta_type_label(0x04), "Instrument Name");
    assert_eq!(meta_type_label(0x07), "Cue Point");
    assert_eq!(meta_type_label(0x08), "Program Name");
    assert_eq!(meta_type_label(0x09), "Device Name");
    assert_eq!(meta_type_label(0x0A), "Meta 0x0A");
    assert_eq!(format_text_event_detail(0x01, "hello"), "Text: hello");
}

#[test]
fn test_event_detail_formats() {
    let target = AutomationTarget::CC { controller: 7 };
    assert_eq!(format_automation_detail(&target, 64), "CC 7 (Volume) = 64");
    assert_eq!(format_program_change_detail(5, 0), "program=5 ch=1");
    assert_eq!(format_tempo_detail(120.0), "120.00 BPM");
    assert_eq!(format_time_signature_detail(6, 8), "6/8");
}

#[test]
fn test_same_tick_cluster_spans_pages_without_loss_or_duplicates() {
    let mut document = make_document(1);
    let notes: Vec<NoteEvent> = (0..350)
        .map(|index| {
            let key = (index % 128) as u8;
            let velocity = (index / 128 + 1) as u8;
            NoteEvent::new(0, 100, key, velocity, 0)
        })
        .collect();
    document.notes[0] = ChunkedList::from_sorted(notes);
    let data = data_with_document(document);
    let tracks = [make_track(0, "Piano", "A01")];
    let mut state = EventListState::new();
    state.set_filter_field(EventListFilterField::Notes, true);
    let first = state.panel_model(make_input(&data, &tracks, 0));
    assert_eq!(first.total_rows, 350);
    assert_eq!(first.total_pages, 2);
    assert_eq!(first.rows.len(), EVENT_PAGE_SIZE);
    assert!(!first.has_prev && first.has_next);
    assert_eq!(first.page_label, "第 1/2 页");
    assert_eq!(first.count_label, "共 350 条");

    state.move_page(1);
    let second = state.panel_model(make_input(&data, &tracks, 0));
    assert_eq!(second.rows.len(), 50);
    assert_eq!(second.page, 1);
    assert!(second.has_prev && !second.has_next);
    assert_eq!(second.page_label, "第 2/2 页");

    let mut seen: HashSet<(u8, u8, u8)> = HashSet::new();
    for row in first.rows.iter().chain(second.rows.iter()) {
        let note = row.note.as_ref().expect("音符行应携带 note 引用");
        assert_eq!(note.start_tick, 0);
        assert!(seen.insert((note.key, note.velocity, note.channel)));
    }
    assert_eq!(seen.len(), 350);
}

#[test]
fn test_mixed_tick_pages_have_unique_tick_key_pairs() {
    let mut document = make_document(1);
    let notes: Vec<NoteEvent> = (0..350)
        .map(|index| {
            let tick = (index / 100) as u32 * 10;
            let key = (index % 100) as u8;
            NoteEvent::new(tick, tick + 5, key, 100, 0)
        })
        .collect();
    document.notes[0] = ChunkedList::from_sorted(notes);
    let data = data_with_document(document);
    let tracks = [make_track(0, "Piano", "A01")];
    let mut state = EventListState::new();
    state.set_filter_field(EventListFilterField::Notes, true);
    let first = state.panel_model(make_input(&data, &tracks, 0));
    state.move_page(1);
    let second = state.panel_model(make_input(&data, &tracks, 0));
    let mut pairs: HashSet<(u32, u8)> = HashSet::new();
    for row in first.rows.iter().chain(second.rows.iter()) {
        let note = row.note.as_ref().expect("音符行应携带 note 引用");
        assert!(pairs.insert((note.start_tick, note.key)));
    }
    assert_eq!(pairs.len(), 350);
    assert!(pairs.contains(&(30, 49)));
}

#[test]
fn test_merge_notes_automation_and_program_change_with_filters() {
    let mut document = make_document(1);
    document.notes[0] = ChunkedList::from_sorted(vec![
        NoteEvent::new(0, 240, 60, 100, 0),
        NoteEvent::new(50, 150, 62, 90, 0),
    ]);
    document.control_events =
        ChunkedList::from_sorted(vec![PackedControlEvent::program_change(50, 0, 0, 5)]);
    let mut data = data_with_document(document);
    data.automation_lanes = vec![Arc::new(make_lane(0, 7, vec![(50, 64), (150, 100)]))];
    let tracks = [make_track(0, "Piano", "A01")];
    let mut state = EventListState::new();
    for field in [
        EventListFilterField::Notes,
        EventListFilterField::Automation,
        EventListFilterField::ProgramChange,
    ] {
        state.set_filter_field(field, true);
    }
    let model = state.panel_model(make_input(&data, &tracks, 0));
    assert_eq!(model.total_rows, 5);
    let kinds: Vec<&str> = model.rows.iter().map(|row| row.kind.as_str()).collect();
    assert_eq!(kinds, vec!["音符", "音符", "CC", "音色切换", "CC"]);
    // 详情分格：音符 key/vel/gate 三格、CC 号/值两格、PC 一格整文本。
    let texts = |row: usize| -> Vec<&str> {
        model.rows[row]
            .cells
            .iter()
            .map(|cell| cell.text.as_str())
            .collect()
    };
    assert_eq!(texts(0), vec!["60", "100", "240"]);
    assert_eq!(texts(2), vec!["7", "64"]);
    assert_eq!(texts(3), vec!["program=5 ch=1"]);
    let labels = |row: usize| -> Vec<&str> {
        model.rows[row]
            .cells
            .iter()
            .map(|cell| cell.label.as_str())
            .collect()
    };
    assert_eq!(labels(0), vec!["key", "vel", "gate"], "音符格应带类别小字");
    assert_eq!(labels(2), vec!["CC", "val"], "CC 格应带类别小字");
    assert_eq!(labels(3), vec![""], "只读整文本格无类别小字");
    assert_eq!(model.rows[0].track, Some(0));
    state.set_filter_field(EventListFilterField::ProgramChange, false);
    let filtered = state.panel_model(make_input(&data, &tracks, 0));
    assert_eq!(filtered.total_rows, 4);
    assert!(filtered.filter_active, "仍有其它类别勾选时筛选应保持激活");
    assert!(filtered.rows.iter().all(|row| row.kind != "音色切换"));
    let pc = filtered
        .filter_items
        .iter()
        .find(|item| item.kind == EventListFilterKind::ProgramChange);
    assert!(pc.is_some_and(|item| !item.checked));
}

#[test]
fn test_default_filter_checks_only_notes() {
    let mut document = make_document(1);
    document.notes[0] = ChunkedList::from_sorted(vec![NoteEvent::new(0, 240, 60, 100, 0)]);
    document.control_events =
        ChunkedList::from_sorted(vec![PackedControlEvent::program_change(50, 0, 0, 5)]);
    let data = data_with_document(document);
    let tracks = [make_track(0, "Piano", "A01")];
    let state = EventListState::new();
    let model = state.panel_model(make_input(&data, &tracks, 0));
    assert_eq!(model.total_rows, 1, "默认仅显示音符");
    assert_eq!(model.rows[0].kind, "音符");
    assert_eq!(model.filter_items[0].kind, EventListFilterKind::Notes);
    assert!(model.filter_items[0].checked, "默认应勾选音符");
    assert!(
        model.filter_items[1..].iter().all(|item| !item.checked),
        "默认不应勾选其他类别"
    );
    assert!(model.filter_active, "默认勾选音符时筛选按钮应高亮");
    assert!(model.empty_hint.is_none());
}

#[test]
fn test_unchecking_all_filters_hides_rows_and_clears_active() {
    let mut document = make_document(1);
    document.notes[0] = ChunkedList::from_sorted(vec![NoteEvent::new(0, 240, 60, 100, 0)]);
    document.tempo_changes = vec![(0, 120.0)];
    let data = data_with_document(document);
    let tracks = [make_track(0, "Piano", "A01")];
    let mut state = EventListState::new();
    let notes_only = state.panel_model(make_input(&data, &tracks, 0));
    assert_eq!(notes_only.total_rows, 1);
    assert_eq!(notes_only.rows[0].kind, "音符");
    assert!(notes_only.filter_active);

    state.set_filter_field(EventListFilterField::Notes, false);
    let cleared = state.panel_model(make_input(&data, &tracks, 0));
    assert_eq!(cleared.total_rows, 0);
    assert!(cleared.rows.is_empty());
    assert!(!cleared.filter_active, "全部取消勾选后筛选按钮不得高亮");
    assert_eq!(cleared.empty_hint.as_deref(), Some("请勾选筛选类别"));
    assert!(cleared.filter_items.iter().all(|item| !item.checked));
}

#[test]
fn test_checked_category_filters_out_other_kinds() {
    let mut document = make_document(2);
    document.notes[1] = ChunkedList::from_sorted(vec![NoteEvent::new(0, 60, 60, 100, 0)]);
    document.tempo_changes = vec![(0, 120.0)];
    let data = data_with_document(document);
    let tracks = [make_conductor(0), make_track(1, "Piano", "A01")];
    let mut state = EventListState::new();
    state.set_scope(EventListScope::Global);
    state.set_filter_field(EventListFilterField::Notes, false);
    state.set_filter_field(EventListFilterField::Tempo, true);
    let only_tempo = state.panel_model(make_input(&data, &tracks, 1));
    assert_eq!(only_tempo.total_rows, 1);
    assert_eq!(only_tempo.rows[0].kind, "速度");
    assert!(only_tempo.filter_active);

    state.set_filter_field(EventListFilterField::Notes, true);
    let both = state.panel_model(make_input(&data, &tracks, 1));
    assert_eq!(both.total_rows, 2);
    let kinds: HashSet<&str> = both.rows.iter().map(|row| row.kind.as_str()).collect();
    assert_eq!(kinds, HashSet::from(["速度", "音符"]));
}

#[test]
fn test_global_scope_aggregates_all_tracks_and_conductor() {
    let mut document = make_document(2);
    document.notes[0] = ChunkedList::from_sorted(vec![NoteEvent::new(10, 50, 60, 100, 0)]);
    document.notes[1] = ChunkedList::from_sorted(vec![NoteEvent::new(20, 60, 64, 100, 0)]);
    document.tempo_changes = vec![(0, 120.0), (480, 140.0)];
    document.time_signatures = vec![(0, 4, 4)];
    document.key_signatures = vec![(0, 2, false)];
    document.markers = vec![(240, 0, b"Section A".to_vec())];
    document.lyrics = vec![(120, 0, b"la".to_vec()), (120, 1, b"other".to_vec())];
    document.text_events = vec![(300, 0, 0x01, b"hello".to_vec())];
    let mut data = data_with_document(document);
    // 自动化含 CC 与 Bend 两子类：两条 lane 并列（CC7@30、PB@40 raw 8292=+100）。
    data.automation_lanes = vec![
        Arc::new(make_lane(1, 7, vec![(30, 64)])),
        Arc::new(make_bend_lane(1, vec![(40, 8292)])),
    ];
    let tracks = [make_conductor(0), make_track(1, "Piano", "A01")];
    let mut state = EventListState::new();
    enable_all_filters(&mut state);
    state.set_scope(EventListScope::Global);
    let model = state.panel_model(make_input(&data, &tracks, 1));
    assert_eq!(model.scope, EventListScopeModel::Global);
    assert_eq!(model.total_rows, 12);
    let kinds: HashSet<&str> = model.rows.iter().map(|row| row.kind.as_str()).collect();
    for expected in ["音符", "CC", "Bend", "文本", "速度", "拍号", "调号", "标记"] {
        assert!(kinds.contains(expected), "全局视图应包含 {expected}");
    }
    let bend = model
        .rows
        .iter()
        .find(|row| row.kind == "Bend")
        .expect("应有 Bend 行");
    assert_eq!(detail_text(bend), "100", "Bend 详情应为带符号值");
    assert!(model.rows.iter().any(|row| detail_text(row) == "other"));
    assert!(
        model
            .rows
            .iter()
            .any(|row| row.track == Some(1) && row.kind == "音符")
    );
    let tempo = model
        .rows
        .iter()
        .find(|row| row.kind == "速度")
        .expect("应有速度事件");
    assert_eq!(tempo.track, Some(0));
}

#[test]
fn test_global_scope_aggregates_program_changes_from_all_tracks() {
    let mut document = make_document(2);
    document.control_events = ChunkedList::from_sorted(vec![
        PackedControlEvent::program_change(10, 0, 0, 1),
        PackedControlEvent::program_change(20, 1, 0, 2),
    ]);
    let data = data_with_document(document);
    let tracks = [make_conductor(0), make_track(1, "Piano", "A01")];
    let mut state = EventListState::new();
    state.set_scope(EventListScope::Global);
    state.set_filter_field(EventListFilterField::ProgramChange, true);
    let model = state.panel_model(make_input(&data, &tracks, 1));
    assert_eq!(model.total_rows, 2);
    assert_eq!(detail_text(&model.rows[0]), "program=1 ch=1");
    assert_eq!(model.rows[0].track, Some(0));
    assert_eq!(detail_text(&model.rows[1]), "program=2 ch=1");
    assert_eq!(model.rows[1].track, Some(1));
}

#[test]
fn test_conductor_scope_filters_meta_and_own_track_events() {
    let mut document = make_document(2);
    document.notes[0] = ChunkedList::from_sorted(vec![NoteEvent::new(10, 50, 60, 100, 0)]);
    document.notes[1] = ChunkedList::from_sorted(vec![NoteEvent::new(20, 60, 64, 100, 0)]);
    document.tempo_changes = vec![(0, 120.0), (480, 140.0)];
    document.time_signatures = vec![(0, 4, 4)];
    document.key_signatures = vec![(0, 2, false)];
    document.markers = vec![(240, 0, b"A".to_vec()), (260, 1, b"B".to_vec())];
    document.lyrics = vec![(120, 0, b"la".to_vec()), (120, 1, b"other".to_vec())];
    document.text_events = vec![(300, 0, 0x01, b"hello".to_vec())];
    document.control_events = ChunkedList::from_sorted(vec![
        PackedControlEvent::program_change(40, 0, 0, 1),
        PackedControlEvent::program_change(50, 1, 0, 2),
    ]);
    let mut data = data_with_document(document);
    data.automation_lanes = vec![
        Arc::new(make_lane(0, 7, vec![(60, 64)])),
        Arc::new(make_lane(1, 7, vec![(70, 32)])),
    ];
    let tracks = [make_conductor(0), make_track(1, "Piano", "A01")];
    let mut state = EventListState::new();
    enable_all_filters(&mut state);
    state.set_scope(EventListScope::Conductor);
    let model = state.panel_model(make_input(&data, &tracks, 1));

    assert_eq!(model.scope, EventListScopeModel::Conductor);
    assert_eq!(model.total_rows, 10);
    assert!(model.rows.iter().all(|row| row.track == Some(0)));
    assert!(
        model
            .rows
            .iter()
            .any(|row| detail_text(row) == "Text: hello")
    );
    assert!(
        model
            .rows
            .iter()
            .any(|row| detail_text(row) == "program=1 ch=1")
    );
    assert!(!model.rows.iter().any(|row| detail_text(row) == "other"));
    assert!(!model.rows.iter().any(|row| detail_text(row) == "B"));
    assert!(
        !model
            .rows
            .iter()
            .any(|row| detail_text(row) == "program=2 ch=1")
    );
}

#[test]
fn test_scope_choices_put_global_then_conductor_then_normal_tracks() {
    let data = data_with_document(make_document(2));
    let tracks = [make_conductor(0), make_track(1, "Piano", "A01")];
    let state = EventListState::new();
    let model = state.panel_model(make_input(&data, &tracks, 1));
    assert_eq!(model.scope_choices.len(), 3);
    assert_eq!(model.scope_choices[0].scope, EventListScopeModel::Global);
    assert_eq!(model.scope_choices[0].label, "全局");
    assert_eq!(model.scope_choices[1].scope, EventListScopeModel::Conductor);
    assert_eq!(model.scope_choices[1].label, "Conductor");
    assert_eq!(model.scope_choices[2].scope, EventListScopeModel::Track(1));
    assert_eq!(model.scope_choices[2].label, "A01 Piano");
}

#[test]
fn test_auto_follow_resolves_conductor_and_normal_track() {
    let data = data_with_document(make_document(2));
    let tracks = [make_conductor(0), make_track(1, "Piano", "A01")];
    let mut state = EventListState::new();
    let conductor = state.panel_model(make_input(&data, &tracks, 0));
    assert_eq!(conductor.scope, EventListScopeModel::Conductor);
    let piano = state.panel_model(make_input(&data, &tracks, 1));
    assert_eq!(piano.scope, EventListScopeModel::Track(1));
    state.set_scope(EventListScope::Track(0));
    let normalized = state.panel_model(make_input(&data, &tracks, 1));
    assert_eq!(normalized.scope, EventListScopeModel::Conductor);
}

#[test]
fn test_track_scope_excludes_markers_and_other_track_text() {
    let mut document = make_document(2);
    document.markers = vec![(100, 0, b"Marker".to_vec())];
    document.lyrics = vec![(100, 0, b"track0".to_vec()), (200, 1, b"track1".to_vec())];
    document.text_events = vec![
        (300, 0, 0x01, b"t0".to_vec()),
        (400, 1, 0x01, b"t1".to_vec()),
    ];
    let data = data_with_document(document);
    let tracks = [make_track(0, "Piano", "A01"), make_track(1, "Bass", "A02")];
    let mut state = EventListState::new();
    state.set_filter_field(EventListFilterField::Text, true);

    let model = state.panel_model(make_input(&data, &tracks, 0));
    assert_eq!(model.scope, EventListScopeModel::Track(0));
    assert_eq!(model.total_rows, 2);
    assert_eq!(detail_text(&model.rows[0]), "track0");
    assert_eq!(detail_text(&model.rows[1]), "Text: t0");
    assert!(model.rows.iter().all(|row| row.track == Some(0)));
    assert!(model.rows.iter().all(|row| row.kind != "标记"));
}

#[test]
fn test_scope_fallback_when_track_missing() {
    let data = data_with_document(make_document(1));
    let mut state = EventListState::new();
    state.set_scope(EventListScope::Track(3));

    let tracks_without_current = [make_track(5, "Lead", "B01")];
    let model = state.panel_model(make_input(&data, &tracks_without_current, 9));
    assert_eq!(model.scope, EventListScopeModel::Global);

    let tracks_with_current = [make_track(9, "Lead", "B01")];
    let model_current = state.panel_model(make_input(&data, &tracks_with_current, 9));
    assert_eq!(model_current.scope, EventListScopeModel::Track(9));
}

#[test]
fn test_empty_hints_for_missing_and_empty_document() {
    let tracks = [make_track(0, "Piano", "A01")];
    let mut state = EventListState::new();

    let missing_data = EditorData::new();
    let no_document = state.panel_model(make_input(&missing_data, &tracks, 0));
    assert_eq!(no_document.total_rows, 0);
    assert_eq!(no_document.total_pages, 1);
    assert_eq!(no_document.empty_hint.as_deref(), Some("请先打开工程"));
    assert!(!no_document.has_prev);
    assert!(!no_document.has_next);

    let empty_data = data_with_document(make_document(1));
    let default_empty = state.panel_model(make_input(&empty_data, &tracks, 0));
    assert_eq!(default_empty.total_rows, 0);
    assert_eq!(default_empty.empty_hint.as_deref(), Some("暂无事件"));
    state.set_filter_field(EventListFilterField::Notes, false);
    let no_filter_empty = state.panel_model(make_input(&empty_data, &tracks, 0));
    assert_eq!(
        no_filter_empty.empty_hint.as_deref(),
        Some("请勾选筛选类别")
    );
}

#[test]
fn test_en_us_labels_switch_to_english() {
    let mut document = make_document(1);
    document.notes[0] = ChunkedList::from_sorted(vec![NoteEvent::new(0, 480, 60, 100, 0)]);
    let data = data_with_document(document);
    let tracks = [make_track(0, "Piano", "A01")];
    let mut input = make_input(&data, &tracks, 0);
    input.language = Language::EnUs;
    let mut state = EventListState::new();

    let model = state.panel_model(input);
    assert_eq!(model.filter_items[0].kind, EventListFilterKind::Notes);
    assert_eq!(model.filter_items[0].label, "Notes");
    assert_eq!(model.filter_items[1].label, "Automation");
    assert_eq!(model.filter_items[2].label, "Program Change");
    assert_eq!(model.filter_title, "Filter");
    assert_eq!(model.column_position, "Position");
    assert_eq!(model.column_kind, "Type");
    assert_eq!(model.column_detail, "Detail");
    assert_eq!(model.scope_choices[0].label, "Global");
    assert_eq!(model.page_label, "Page 1/1");
    assert_eq!(model.count_label, "1 events");
    assert_eq!(model.rows[0].kind, "Notes");
    state.set_filter_field(EventListFilterField::Notes, false);
    let empty = state.panel_model(input);
    assert_eq!(
        empty.empty_hint.as_deref(),
        Some("Select event types to display")
    );
}

#[test]
fn test_move_page_clamps_and_filter_change_resets_page() {
    let mut document = make_document(1);
    let notes: Vec<NoteEvent> = (0..700)
        .map(|index| NoteEvent::new(index as u32, index as u32 + 1, 60, 100, 0))
        .collect();
    document.notes[0] = ChunkedList::from_sorted(notes);
    let data = data_with_document(document);
    let tracks = [make_track(0, "Piano", "A01")];
    let mut state = EventListState::new();
    state.set_filter_field(EventListFilterField::Notes, true);

    let first = state.panel_model(make_input(&data, &tracks, 0));
    assert_eq!(first.total_pages, 3);
    assert_eq!(state.page(), 0);
    state.move_page(i32::MAX);
    assert_eq!(state.page(), 2);
    state.move_page(1);
    assert_eq!(state.page(), 2);
    state.move_page(i32::MIN);
    assert_eq!(state.page(), 0);
    state.move_page(-1);
    assert_eq!(state.page(), 0);
    state.move_page(1);
    assert_eq!(state.page(), 1);

    state.set_filter_field(EventListFilterField::Notes, false);
    assert_eq!(state.page(), 0);
    let filtered = state.panel_model(make_input(&data, &tracks, 0));
    assert_eq!(filtered.total_rows, 0);
    assert_eq!(filtered.total_pages, 1);
    assert_eq!(state.page(), 0);
}

#[test]
fn test_view_key_tracks_page_and_data_generation() {
    let mut document = make_document(1);
    let notes: Vec<NoteEvent> = (0..350)
        .map(|index| NoteEvent::new(index as u32, index as u32 + 1, 60, 100, 0))
        .collect();
    document.notes[0] = ChunkedList::from_sorted(notes);
    let mut data = data_with_document(document);
    let tracks = [make_track(0, "Piano", "A01")];
    let mut state = EventListState::new();
    let first = state.panel_model(make_input(&data, &tracks, 0));
    let same = state.panel_model(make_input(&data, &tracks, 0));
    assert_eq!(first.view_key, same.view_key, "同一缓存页版本号应稳定");
    state.move_page(1);
    let page_one = state.panel_model(make_input(&data, &tracks, 0));
    assert_ne!(first.view_key, page_one.view_key, "翻页后版本号应变化");
    state.move_page(-1);
    let back = state.panel_model(make_input(&data, &tracks, 0));
    assert_eq!(first.view_key, back.view_key, "返回原页应复用原版本号");
    data.event_data_gen += 1;
    let edited = state.panel_model(make_input(&data, &tracks, 0));
    assert_ne!(first.view_key, edited.view_key, "数据代次变化应换版本号");
}

#[test]
fn test_panel_model_cache_hit_and_generation_invalidation() {
    let mut document = make_document(1);
    document.notes[0] = ChunkedList::from_sorted(vec![NoteEvent::new(0, 480, 60, 100, 0)]);
    let mut data = data_with_document(document);
    let tracks = [make_track(0, "Piano", "A01")];
    let mut state = EventListState::new();
    state.set_filter_field(EventListFilterField::Notes, true);

    let first = state.panel_model(make_input(&data, &tracks, 0));
    let same = state.panel_model(make_input(&data, &tracks, 0));
    assert!(Arc::ptr_eq(&first, &same));

    data.event_data_gen += 1;
    let after_event = state.panel_model(make_input(&data, &tracks, 0));
    assert!(!Arc::ptr_eq(&first, &after_event));

    data.track_notes_gen += 1;
    let after_notes = state.panel_model(make_input(&data, &tracks, 0));
    assert!(!Arc::ptr_eq(&after_event, &after_notes));
}

#[test]
fn test_pc_index_cache_rebuilds_on_pc_index_gen_bump() {
    let mut document = make_document(1);
    document.control_events =
        ChunkedList::from_sorted(vec![PackedControlEvent::program_change(0, 0, 0, 1)]);
    let mut data = data_with_document(document);
    let tracks = [make_track(0, "Piano", "A01")];
    let mut state = EventListState::new();
    state.set_filter_field(EventListFilterField::ProgramChange, true);

    let first = state.panel_model(make_input(&data, &tracks, 0));
    assert_eq!(first.total_rows, 1);
    assert_eq!(detail_text(&first.rows[0]), "program=1 ch=1");

    let document = data.document.as_mut().expect("测试文档应存在");
    document.control_events = ChunkedList::from_sorted(vec![
        PackedControlEvent::program_change(0, 0, 0, 1),
        PackedControlEvent::program_change(100, 0, 0, 2),
    ]);
    data.pc_index_gen += 1;

    let rebuilt = state.panel_model(make_input(&data, &tracks, 0));
    assert_eq!(rebuilt.total_rows, 2);
    assert!(
        rebuilt
            .rows
            .iter()
            .any(|row| detail_text(row) == "program=2 ch=1")
    );
    assert!(!Arc::ptr_eq(&first, &rebuilt));
}

#[test]
fn test_visited_pages_return_cached_arc() {
    let mut document = make_document(1);
    let notes: Vec<NoteEvent> = (0..350)
        .map(|index| NoteEvent::new(index as u32, index as u32 + 1, 60, 100, 0))
        .collect();
    document.notes[0] = ChunkedList::from_sorted(notes);
    let data = data_with_document(document);
    let tracks = [make_track(0, "Piano", "A01")];
    let mut state = EventListState::new();
    state.set_filter_field(EventListFilterField::Notes, true);

    let page_zero = state.panel_model(make_input(&data, &tracks, 0));
    state.move_page(1);
    let page_one = state.panel_model(make_input(&data, &tracks, 0));
    assert_eq!(page_one.rows.len(), 50);
    state.move_page(-1);
    let page_zero_again = state.panel_model(make_input(&data, &tracks, 0));
    assert!(Arc::ptr_eq(&page_zero, &page_zero_again));
}
