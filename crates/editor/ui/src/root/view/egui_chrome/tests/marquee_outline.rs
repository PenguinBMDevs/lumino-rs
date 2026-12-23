//! 选中音符描边叠加：逐音符输出，不再生成整体包围盒。

use crate::root::Root;
use crate::test_helpers::event_queue_lock;
use lumino_core::storage::config::UiConfig;
use lumino_midi_loader::{ChunkedList, MidiDocument, NoteEvent, TrackManager};

fn two_note_doc() -> MidiDocument {
    MidiDocument {
        notes: vec![ChunkedList::from_sorted(vec![
            NoteEvent::new(0, 480, 60, 100, 0),
            NoteEvent::new(480, 960, 64, 100, 0),
        ])],
        tempo_changes: vec![(0, 120.0)],
        time_signatures: vec![(0, 4, 4)],
        key_signatures: vec![],
        control_events: ChunkedList::new(),
        lyrics: vec![],
        markers: vec![],
        text_events: vec![],
        sys_ex: vec![],
        track_names: vec![Some("Piano".into())],
        total_ticks: 1920,
        track_count: 1,
        tracks: TrackManager::new(1),
        division: 480,
        track_ports: vec![0],
        track_max_end_ticks: MidiDocument::new_track_max_ticks(1),
    }
}

#[test]
fn test_marquee_model_outputs_per_note_outlines_without_group_box() {
    let _guard = event_queue_lock();
    let mut root = Root::new(&UiConfig::default());
    root.sidebar.panel_visible = false;
    root.editor.editor_state.canvas.size_x = 1280.0;
    root.editor.editor_state.canvas.size_y = 800.0;
    root.editor.editor_state.canvas.offset_x = 0.0;
    root.editor.editor_state.canvas.offset_y = 0.0;
    root.editor.editor_state.view.scroll_y = 1100.0;
    root.set_midi_document(two_note_doc());
    root.editor.editor_state.interaction.selected_notes.clear();
    for index in [0, 1] {
        root.editor
            .editor_state
            .interaction
            .selected_notes
            .insert(index);
    }

    let model = root.marquee_model();
    assert!(model.rects.is_empty(), "已选音符不得再画整体包围盒");
    assert_eq!(
        model.selected_note_rects.len(),
        2,
        "多选时每个选中音符各自输出描边矩形"
    );
    assert_ne!(
        model.selected_note_rects[0], model.selected_note_rects[1],
        "描边矩形应逐音符不同，而非并集框"
    );
    let union = model.selected_note_rects[0].union(model.selected_note_rects[1]);
    assert!(
        model.selected_note_rects[0].width() < union.width(),
        "单音符描边宽度应小于并集宽度"
    );
    assert!(model.clip.is_some(), "应携带画布内容区裁剪");
}
