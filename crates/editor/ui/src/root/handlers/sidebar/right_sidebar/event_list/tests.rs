//! 事件列表面板动作处理器单测：互斥切换、状态更新、跳转与居中滚动。

use crate::right_sidebar::RightSidebarPanel;
use crate::right_sidebar::event_list::EventListScope;
use crate::root::Root;
use lumino_core::storage::config::UiConfig;
use lumino_message::{EventListFilterField, EventListScopeTarget, RightSidebarAction};
use lumino_midi_model::{ChunkedList, MidiDocument, NoteEvent, TrackManager};

fn create_root() -> Root {
    Root::new(&UiConfig::default())
}

/// 构造最小 2 轨文档：两轨在 tick 480 各有 1 个音符。
fn two_track_doc() -> MidiDocument {
    MidiDocument {
        notes: vec![
            ChunkedList::from_sorted(vec![NoteEvent::new(480, 960, 60, 100, 0)]),
            ChunkedList::from_sorted(vec![NoteEvent::new(480, 960, 72, 90, 0)]),
        ],
        tempo_changes: vec![(0, 120.0)],
        time_signatures: vec![(0, 4, 4)],
        key_signatures: vec![],
        control_events: ChunkedList::new(),
        lyrics: vec![],
        markers: vec![],
        text_events: vec![],
        sys_ex: vec![],
        track_names: vec![Some("A".into()), Some("B".into())],
        total_ticks: 1920,
        track_count: 2,
        tracks: TrackManager::new(2),
        division: 480,
        track_ports: vec![0, 0],
        track_max_end_ticks: MidiDocument::new_track_max_ticks(2),
    }
}

#[test]
fn test_event_list_click_expands_and_toggles_panel() {
    let mut root = create_root();
    assert!(!root.right_sidebar.panel_visible, "默认右侧栏收起");
    assert!(root.handle_right_sidebar_action(RightSidebarAction::EventListClicked));
    assert!(root.right_sidebar.panel_visible);
    assert!(
        root.right_sidebar
            .is_panel_active(RightSidebarPanel::EventList),
        "点击事件列表应展开并点亮"
    );
    assert!(root.handle_right_sidebar_action(RightSidebarAction::EventListClicked));
    assert!(!root.right_sidebar.panel_visible);
    assert_eq!(
        root.right_sidebar.active_panel,
        RightSidebarPanel::EventList
    );
    assert!(
        !root
            .right_sidebar
            .is_panel_active(RightSidebarPanel::EventList)
    );
}

#[test]
fn test_event_list_click_switches_from_other_panels() {
    let mut root = create_root();
    assert!(root.handle_right_sidebar_action(RightSidebarAction::EventListClicked));
    // 切到图片转 MIDI：事件列表退出激活。
    assert!(root.handle_right_sidebar_action(RightSidebarAction::ImageToMidiClicked));
    assert!(
        root.right_sidebar
            .is_panel_active(RightSidebarPanel::ImageToMidi)
    );
    assert!(
        !root
            .right_sidebar
            .is_panel_active(RightSidebarPanel::EventList),
        "打开其他面板后事件列表不得仍处于激活"
    );
    // 切到素材库。
    assert!(root.handle_right_sidebar_action(RightSidebarAction::MaterialLibraryClicked));
    assert!(
        root.right_sidebar
            .is_panel_active(RightSidebarPanel::Materials)
    );
    assert!(
        !root
            .right_sidebar
            .is_panel_active(RightSidebarPanel::EventList)
    );
    // 再点事件列表：切回并保持展开。
    assert!(root.handle_right_sidebar_action(RightSidebarAction::EventListClicked));
    assert!(
        root.right_sidebar
            .is_panel_active(RightSidebarPanel::EventList)
    );
    assert!(root.right_sidebar.panel_visible);
}

#[test]
fn test_event_list_scope_actions_map_to_state() {
    let mut root = create_root();
    assert!(
        root.handle_right_sidebar_action(RightSidebarAction::EventListScopeChanged(
            EventListScopeTarget::Track(1)
        ))
    );
    assert!(
        matches!(
            root.right_sidebar.event_list.scope(),
            EventListScope::Track(1)
        ),
        "Track(track_id) 应映射为按轨范围"
    );
    assert!(
        root.handle_right_sidebar_action(RightSidebarAction::EventListScopeChanged(
            EventListScopeTarget::Conductor
        ))
    );
    assert!(
        matches!(
            root.right_sidebar.event_list.scope(),
            EventListScope::Conductor
        ),
        "Conductor 应映射为 conductor 轨范围"
    );
    assert!(
        root.handle_right_sidebar_action(RightSidebarAction::EventListScopeChanged(
            EventListScopeTarget::Global
        ))
    );
    assert!(
        matches!(
            root.right_sidebar.event_list.scope(),
            EventListScope::Global
        ),
        "Global 应映射为全局范围"
    );
}

#[test]
fn test_event_list_filter_actions_toggle_and_reset_page() {
    let mut root = create_root();
    let initial = root.right_sidebar.event_list.filter();
    assert_eq!(initial.bits(), 1, "默认仅勾选音符");
    let fields = [
        EventListFilterField::Notes,
        EventListFilterField::Automation,
        EventListFilterField::ProgramChange,
        EventListFilterField::Text,
        EventListFilterField::Tempo,
        EventListFilterField::TimeSignature,
        EventListFilterField::KeySignature,
        EventListFilterField::Markers,
    ];
    for field in fields {
        let action = RightSidebarAction::EventListFilterChanged {
            field,
            enabled: true,
        };
        assert!(root.handle_right_sidebar_action(action));
        assert_eq!(root.right_sidebar.event_list.page(), 0);
        let off = RightSidebarAction::EventListFilterChanged {
            field,
            enabled: false,
        };
        assert!(root.handle_right_sidebar_action(off));
    }
    assert!(!root.right_sidebar.event_list.filter().any_enabled());
}

#[test]
fn test_event_list_page_move_clamps_without_data() {
    let mut root = create_root();
    assert!(root.handle_right_sidebar_action(RightSidebarAction::EventListPageMoved(1)));
    assert!(root.handle_right_sidebar_action(RightSidebarAction::EventListPageMoved(-1)));
    assert_eq!(root.right_sidebar.event_list.page(), 0);
}

#[test]
fn test_event_list_jump_switches_track_selects_note_and_seeks() {
    let mut root = create_root();
    root.set_midi_document(two_track_doc());
    root.set_current_track(0, false);
    root.editor.editor_state.canvas.size_x = 1000.0;
    root.editor.editor_state.canvas.size_y = 600.0;

    let target_note = NoteEvent::new(480, 960, 72, 90, 0);
    let handled = root.handle_right_sidebar_action(RightSidebarAction::EventListJump {
        tick: 480,
        track: Some(1),
        note: Some(target_note),
    });
    assert!(handled);
    assert_eq!(root.editor.current_track(), 1, "应切换到目标文档音轨");
    assert!(
        root.editor
            .editor_state
            .interaction
            .selected_notes
            .contains(&0),
        "目标音轨的首个同值音符应被选中"
    );
    assert!(
        (root.editor.playback_position - 480.0).abs() < f32::EPSILON,
        "播放头应定位到目标 tick"
    );
}

#[test]
fn test_event_list_jump_without_note_keeps_track_and_selection() {
    let mut root = create_root();
    root.set_midi_document(two_track_doc());
    root.set_current_track(1, false);
    root.editor.selection_insert(0);

    let handled = root.handle_right_sidebar_action(RightSidebarAction::EventListJump {
        tick: 960,
        track: None,
        note: None,
    });
    assert!(handled);
    assert_eq!(root.editor.current_track(), 1, "无音轨目标时应保持当前轨");
    assert!(
        root.editor
            .editor_state
            .interaction
            .selected_notes
            .contains(&0),
        "无音符目标时不得改动选区"
    );
    assert!((root.editor.playback_position - 960.0).abs() < f32::EPSILON);
}

#[test]
fn test_event_list_jump_scrolls_target_tick_toward_center() {
    let mut root = create_root();
    root.editor.editor_state.canvas.size_x = 1000.0;
    root.editor.editor_state.canvas.size_y = 600.0;
    root.editor.editor_state.view.zoom_x = 0.1;
    root.editor.editor_state.view.keyboard_width = 120.0;
    root.editor.editor_state.view.total_ticks = 100_000;
    root.editor.editor_state.view.scroll_x = 0.0;

    assert!(
        root.handle_right_sidebar_action(RightSidebarAction::EventListJump {
            tick: 10_000,
            track: None,
            note: None,
        })
    );

    let expected = 10_000.0 * 0.1 + 120.0 - 1000.0 * 0.5;
    assert!(
        (root.editor.editor_state.view.scroll_x - expected).abs() < 0.01,
        "横向跳转应把目标 tick 滚到视口中心"
    );
}

#[test]
fn test_event_list_jump_vertical_roll_scrolls_time_axis() {
    let mut root = create_root();
    root.editor.editor_state.is_vertical_roll = true;
    root.editor.editor_state.canvas.size_x = 1000.0;
    root.editor.editor_state.canvas.size_y = 600.0;
    root.editor.editor_state.view.zoom_x = 0.1;
    root.editor.editor_state.view.keyboard_width = 120.0;
    root.editor.editor_state.view.total_ticks = 100_000;
    root.editor.editor_state.view.scroll_x = 0.0;

    assert!(
        root.handle_right_sidebar_action(RightSidebarAction::EventListJump {
            tick: 10_000,
            track: None,
            note: None,
        })
    );

    let expected = 10_000.0 * 0.1 - (600.0 - 120.0) + 600.0 * 0.5;
    assert!(
        (root.editor.editor_state.view.scroll_x - expected).abs() < 0.01,
        "纵向卷帘应沿转置后的时间轴居中目标 tick"
    );
}
