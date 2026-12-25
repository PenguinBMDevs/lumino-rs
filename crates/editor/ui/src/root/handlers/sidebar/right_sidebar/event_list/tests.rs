//! 事件列表面板动作处理器单测：互斥切换、状态更新、跳转与居中滚动。

use crate::right_sidebar::RightSidebarPanel;
use crate::right_sidebar::event_list::EventListScope;
use crate::root::Root;
use lumino_core::storage::config::UiConfig;
use lumino_message::{
    EventListFilterField, EventListNoteTarget, EventListScopeTarget, RightSidebarAction,
};
use lumino_midi_model::{ChunkedList, MidiDocument, NoteEvent, TrackManager};

mod edit;
mod menu;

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

/// 两轨文档：轨 0 有 3 个音符，轨 1 有 1 个不同音高的音符。
fn multi_note_doc() -> MidiDocument {
    let mut document = two_track_doc();
    document.notes[0] = ChunkedList::from_sorted(vec![
        NoteEvent::new(480, 960, 60, 100, 0),
        NoteEvent::new(960, 1440, 62, 100, 0),
        NoteEvent::new(1440, 1920, 64, 100, 0),
    ]);
    document
}

#[test]
fn test_event_list_selection_syncs_current_track_note_multi_selection() {
    let mut root = create_root();
    root.set_midi_document(multi_note_doc());
    root.set_current_track(0, false);
    root.editor.selection_insert(1);

    let targets = vec![
        EventListNoteTarget {
            track: Some(0),
            note: NoteEvent::new(480, 960, 60, 100, 0),
        },
        EventListNoteTarget {
            track: Some(0),
            note: NoteEvent::new(1440, 1920, 64, 100, 0),
        },
        EventListNoteTarget {
            track: None,
            note: NoteEvent::new(0, 10, 50, 80, 0),
        },
    ];
    assert!(
        root.handle_right_sidebar_action(RightSidebarAction::EventListSelectionChanged {
            notes: targets,
            from_drag: true,
            drag_started: false,
        })
    );
    assert_eq!(root.editor.current_track(), 0);
    assert_eq!(
        root.editor.get_selected_indices(),
        vec![0, 2],
        "应替换旧选区并选中目标轨上的匹配音符，忽略无轨目标"
    );
}

#[test]
fn test_event_list_selection_prefers_current_track_when_present() {
    let mut root = create_root();
    root.set_midi_document(multi_note_doc());
    root.set_current_track(1, false);

    let targets = vec![
        EventListNoteTarget {
            track: Some(0),
            note: NoteEvent::new(480, 960, 60, 100, 0),
        },
        EventListNoteTarget {
            track: Some(1),
            note: NoteEvent::new(480, 960, 72, 90, 0),
        },
    ];
    assert!(
        root.handle_right_sidebar_action(RightSidebarAction::EventListSelectionChanged {
            notes: targets,
            from_drag: true,
            drag_started: false,
        })
    );
    assert_eq!(root.editor.current_track(), 1, "当前轨参与选区时不应切轨");
    assert_eq!(root.editor.get_selected_indices(), vec![0]);
    let selected = root
        .editor
        .editor_state
        .data
        .current_track_notes()
        .iter_window(0, 1)
        .next()
        .map(|(_, note)| *note);
    assert_eq!(selected, Some(NoteEvent::new(480, 960, 72, 90, 0)));
}

#[test]
fn test_event_list_selection_never_switches_track_or_clears_on_other_track() {
    let mut root = create_root();
    root.set_midi_document(multi_note_doc());
    root.set_current_track(1, false);
    root.editor.selection_insert(0);

    // 只包含轨 0 音符：拖拽不得切轨，也不得改动当前轨（轨 1）选区。
    let targets = vec![
        EventListNoteTarget {
            track: Some(0),
            note: NoteEvent::new(1440, 1920, 64, 100, 0),
        },
        EventListNoteTarget {
            track: Some(0),
            note: NoteEvent::new(480, 960, 60, 100, 0),
        },
    ];
    assert!(
        root.handle_right_sidebar_action(RightSidebarAction::EventListSelectionChanged {
            notes: targets,
            from_drag: true,
            drag_started: false,
        })
    );
    assert_eq!(root.editor.current_track(), 1, "列表拖拽不得触发音轨跳转");
    assert_eq!(root.editor.get_selected_indices(), vec![0]);

    // 空选区（仅非音符行）同样保持当前轨与选区不变。
    assert!(
        root.handle_right_sidebar_action(RightSidebarAction::EventListSelectionChanged {
            notes: Vec::new(),
            from_drag: true,
            drag_started: false,
        })
    );
    assert_eq!(root.editor.current_track(), 1);
    assert_eq!(root.editor.get_selected_indices(), vec![0]);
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

/// 自动适配测试基线：横向卷帘画布/视口参数与开启开关。
fn auto_fit_root() -> Root {
    let mut root = create_root();
    root.set_midi_document(multi_note_doc());
    root.set_current_track(0, false);
    root.settings.editing.event_list_auto_fit_selection = true;
    root.editor.editor_state.canvas.size_x = 1000.0;
    root.editor.editor_state.canvas.size_y = 600.0;
    root.editor.editor_state.view.keyboard_width = 120.0;
    root.editor.editor_state.view.total_ticks = 100_000;
    root.editor.editor_state.view.zoom_y = 20.0;
    root
}

fn note_target(start: u32, end: u32, key: u8) -> EventListNoteTarget {
    EventListNoteTarget {
        track: Some(0),
        note: NoteEvent::new(start, end, key, 100, 0),
    }
}

fn selection_changed(
    notes: Vec<EventListNoteTarget>,
    from_drag: bool,
    drag_started: bool,
) -> RightSidebarAction {
    RightSidebarAction::EventListSelectionChanged {
        notes,
        from_drag,
        drag_started,
    }
}

/// 批量选中自动适配视图：默认关闭；开启后拖拽选区把画面外音符缩小并居中显示。
#[test]
fn test_event_list_auto_fit_scrolls_and_zooms_offscreen_selection() {
    let mut root = auto_fit_root();
    root.settings.editing.event_list_auto_fit_selection = false;
    root.editor.editor_state.view.zoom_x = 1.0;
    root.editor.editor_state.view.scroll_x = 20_000.0;
    let targets = vec![note_target(480, 960, 60), note_target(1440, 1920, 64)];
    // 默认关闭：拖拽同步选区但不调整视口。
    assert!(root.handle_right_sidebar_action(selection_changed(targets.clone(), true, true)));
    assert_eq!(root.editor.editor_state.view.scroll_x, 20_000.0);
    assert_eq!(root.editor.editor_state.view.zoom_x, 1.0);
    // 开启后：缩小并居中到选中音符（tick 480..1920，key 60..64）。
    root.settings.editing.event_list_auto_fit_selection = true;
    assert!(root.handle_right_sidebar_action(selection_changed(targets, true, true)));
    let view = &root.editor.editor_state.view;
    assert!(
        (view.zoom_x - 848.0 / 1440.0).abs() < 1e-4,
        "应缩小到容纳选中 tick 范围"
    );
    assert!((view.scroll_x - (1200.0 * view.zoom_x - 440.0)).abs() < 0.01);
    assert!(
        (view.scroll_y - 1022.0).abs() < 0.01,
        "选中音高范围应纵向居中"
    );
    assert_eq!(root.editor.get_selected_indices(), vec![0, 2]);
}

/// 选区缩小时视图应回缩：恢复拖拽基线缩放并居中到缩小后的选区。
#[test]
fn test_event_list_auto_fit_retracts_when_selection_shrinks() {
    let mut root = auto_fit_root();
    root.editor.editor_state.view.zoom_x = 1.0;
    let wide = vec![note_target(480, 960, 60), note_target(1440, 1920, 64)];
    assert!(root.handle_right_sidebar_action(selection_changed(wide, true, true)));
    assert!(
        root.editor.editor_state.view.zoom_x < 1.0,
        "大选区应先缩小视图"
    );
    let narrow = vec![note_target(480, 960, 60)];
    assert!(root.handle_right_sidebar_action(selection_changed(narrow, true, false)));
    let view = &root.editor.editor_state.view;
    assert!(
        (view.zoom_x - 1.0).abs() < 1e-4,
        "选区缩小应回缩到拖拽基线缩放"
    );
    assert!(
        (view.scroll_x - (720.0 * view.zoom_x - 440.0)).abs() < 0.01,
        "应居中缩小后的选区"
    );
    assert_eq!(root.editor.get_selected_indices(), vec![0]);
}

/// 自动适配仅限拖动框选：单点不触发；选区已在画面内时也不改动视口。
#[test]
fn test_event_list_auto_fit_ignores_single_click_and_visible_selection() {
    let mut root = auto_fit_root();
    root.editor.editor_state.view.zoom_x = 0.1;
    root.editor.editor_state.view.scroll_x = 20_000.0;
    let targets = vec![note_target(480, 960, 60)];
    // 单点（from_drag=false）：即使音符在画面外也不自动适配视图。
    assert!(root.handle_right_sidebar_action(selection_changed(targets.clone(), false, false)));
    assert_eq!(
        root.editor.editor_state.view.scroll_x, 20_000.0,
        "单点不得自动缩放"
    );
    // 选中音符已在画面内：拖动开始不调整视口。
    root.editor.editor_state.view.scroll_x = 0.0;
    root.editor.editor_state.view.scroll_y = 1022.0;
    let before = (
        root.editor.editor_state.view.zoom_x,
        root.editor.editor_state.view.scroll_x,
        root.editor.editor_state.view.scroll_y,
    );
    assert!(root.handle_right_sidebar_action(selection_changed(targets, true, true)));
    assert_eq!(
        (
            root.editor.editor_state.view.zoom_x,
            root.editor.editor_state.view.scroll_x,
            root.editor.editor_state.view.scroll_y,
        ),
        before
    );
}

/// 纵向卷帘：自动适配时沿转置后的时间轴与音高轴居中选中音符。
#[test]
fn test_event_list_auto_fit_vertical_roll_scrolls_time_and_key() {
    let mut root = auto_fit_root();
    root.editor.editor_state.is_vertical_roll = true;
    root.editor.editor_state.view.zoom_x = 0.1;
    root.editor.editor_state.view.scroll_x = 5_000.0;
    let targets = vec![note_target(480, 960, 60), note_target(1440, 1920, 64)];
    assert!(root.handle_right_sidebar_action(selection_changed(targets, true, true)));
    let view = &root.editor.editor_state.view;
    assert!(
        (view.zoom_x - 0.1).abs() < 1e-6,
        "当前缩放已能容纳 tick 范围"
    );
    assert!(
        (view.zoom_y - 20.0).abs() < 1e-6,
        "当前缩放已能容纳音高范围"
    );
    assert!(
        (view.scroll_x - 0.0).abs() < 0.01,
        "时间轴应滚回可见选中 tick"
    );
    assert!((view.scroll_y - 750.0).abs() < 0.01, "音高轴应居中选中 key");
}

/// 卷帘单选后检测器把事件列表从显式全局作用域跳到当前轨，并建快照/递代次。
/// 建基线帧只记录不跳；同组内容变化不重复跳作用域（手动全局得以保留）。
#[test]
fn test_editor_selection_sync_jumps_scope_to_current_track_once() {
    let mut root = create_root();
    root.set_midi_document(multi_note_doc());
    root.set_current_track(0, false);
    root.right_sidebar
        .event_list
        .set_scope(EventListScope::Global);
    root.sync_event_list_selection_from_editor();
    assert_eq!(
        root.state.event_list_selection_sync.epoch, 0,
        "建基线帧不得递增代次"
    );
    root.editor.selection_insert(0);
    root.sync_event_list_selection_from_editor();
    assert!(
        matches!(
            root.right_sidebar.event_list.scope(),
            EventListScope::Track(0)
        ),
        "卷帘单选应把事件列表跳到当前轨列表"
    );
    assert_eq!(root.state.event_list_selection_sync.epoch, 1);
    assert_eq!(root.state.event_list_selection_sync.snapshot.len(), 1);
    // 用户手动回全局后，同轨再加选一个音符：分组未跃迁，不重复跳转
    assert!(
        root.handle_right_sidebar_action(RightSidebarAction::EventListScopeChanged(
            EventListScopeTarget::Global
        ))
    );
    root.editor.selection_insert(2);
    root.sync_event_list_selection_from_editor();
    assert_eq!(
        root.right_sidebar.event_list.scope(),
        EventListScope::Global,
        "同组内容变化不得把用户手动作用域拉回"
    );
    assert_eq!(root.state.event_list_selection_sync.epoch, 2);
    assert_eq!(root.state.event_list_selection_sync.snapshot.len(), 2);
}

/// 跨轨选区（走带回退命中多轨）→ 自动切全局并保存先前作用域；取消后恢复。
#[test]
fn test_editor_cross_track_selection_switches_global_then_restores() {
    let mut root = create_root();
    root.set_midi_document(two_track_doc());
    root.set_current_track(0, false);
    root.right_sidebar
        .event_list
        .set_scope(EventListScope::Track(1));
    root.sync_event_list_selection_from_editor();
    assert!(root.editor.arrange_select_all_notes());
    root.sync_event_list_selection_from_editor();
    assert_eq!(
        root.right_sidebar.event_list.scope(),
        EventListScope::Global,
        "跨轨命中应切到全局作用域"
    );
    assert_eq!(root.state.event_list_selection_sync.snapshot.len(), 2);
    root.editor.editor_state.data.arrange_selection.clear();
    root.sync_event_list_selection_from_editor();
    assert!(
        matches!(
            root.right_sidebar.event_list.scope(),
            EventListScope::Track(1)
        ),
        "取消跨轨选区应恢复到先前所在轨的列表"
    );
    assert!(root.state.event_list_selection_sync.snapshot.is_empty());
}

/// 跨轨期间用户手动改作用域 = 接管：其后清空选区不再恢复旧作用域。
#[test]
fn test_manual_scope_change_cancels_cross_track_restore() {
    let mut root = create_root();
    root.set_midi_document(two_track_doc());
    root.set_current_track(0, false);
    root.right_sidebar
        .event_list
        .set_scope(EventListScope::Track(1));
    root.sync_event_list_selection_from_editor();
    assert!(root.editor.arrange_select_all_notes());
    root.sync_event_list_selection_from_editor();
    assert_eq!(
        root.right_sidebar.event_list.scope(),
        EventListScope::Global
    );
    assert!(
        root.handle_right_sidebar_action(RightSidebarAction::EventListScopeChanged(
            EventListScopeTarget::Track(0)
        ))
    );
    root.editor.editor_state.data.arrange_selection.clear();
    root.sync_event_list_selection_from_editor();
    assert!(
        matches!(
            root.right_sidebar.event_list.scope(),
            EventListScope::Track(0)
        ),
        "手动接管后取消选区不得恢复旧作用域"
    );
}

/// 列表拖拽同步卷帘后，检测器不反向跳转作用域、不递增代次（基线已刷新）。
#[test]
fn test_list_drag_selection_does_not_trigger_scope_jump() {
    let mut root = create_root();
    root.set_midi_document(multi_note_doc());
    root.set_current_track(0, false);
    root.right_sidebar
        .event_list
        .set_scope(EventListScope::Global);
    root.sync_event_list_selection_from_editor();
    let targets = vec![note_target(480, 960, 60), note_target(1440, 1920, 64)];
    assert!(root.handle_right_sidebar_action(selection_changed(targets, true, true)));
    root.sync_event_list_selection_from_editor();
    assert_eq!(
        root.right_sidebar.event_list.scope(),
        EventListScope::Global,
        "列表拖拽不得触发作用域跳转（会打断框选）"
    );
    assert_eq!(root.state.event_list_selection_sync.epoch, 0);
    assert_eq!(
        root.state.event_list_selection_sync.snapshot.len(),
        2,
        "列表拖拽后基线快照应已刷新为新选区"
    );
}

/// 以 Root 字段组装面板模型输入（与视图层 content() 同形）。
fn panel_input<'a>(
    root: &'a Root,
    with_snapshot: bool,
) -> crate::right_sidebar::event_list::EventListModelInput<'a> {
    crate::right_sidebar::event_list::EventListModelInput {
        data: &root.editor.editor_state.data,
        tracks: root.sidebar.tracks.as_slice(),
        tracks_revision: root.sidebar.tracks.revision(),
        language: root.settings.display.language,
        ppq: root.editor.editor_state.view.ppq,
        max_key: root
            .editor
            .editor_state
            .view
            .visible_key_count
            .saturating_sub(1),
        current_track: root.editor.current_track(),
        selected_notes: with_snapshot.then_some(&root.state.event_list_selection_sync.snapshot),
        selection_epoch: root.state.event_list_selection_sync.epoch,
        reveal_row: root.right_sidebar.event_list.reveal_row(),
    }
}

/// 面板模型行标记随卷帘快照 overlay：首次构建无标记、快照到来后行被点亮，
/// 再次构建命中缓存返回同一 Arc（零克隆）；代次透传。
#[test]
fn test_panel_model_rows_follow_editor_selection_snapshot() {
    let mut root = create_root();
    root.set_midi_document(multi_note_doc());
    root.set_current_track(0, false);
    root.sync_event_list_selection_from_editor();
    let plain = root
        .right_sidebar
        .event_list
        .panel_model(panel_input(&root, false));
    assert!(plain.rows.iter().all(|row| !row.selected));
    root.editor.selection_insert(1);
    root.sync_event_list_selection_from_editor();
    let marked = root
        .right_sidebar
        .event_list
        .panel_model(panel_input(&root, true));
    let flagged: Vec<bool> = marked.rows.iter().map(|row| row.selected).collect();
    assert_eq!(flagged.iter().filter(|&&f| f).count(), 1, "仅命中行应点亮");
    assert_eq!(marked.selection_epoch, 1);
    let again = root
        .right_sidebar
        .event_list
        .panel_model(panel_input(&root, true));
    assert!(
        std::sync::Arc::ptr_eq(&again, &marked),
        "标记无变化时应命中缓存返回同一模型（零克隆）"
    );
}

/// 350 音符单轨：深处音符被单选时列表跳页并给出页内显露行。
#[test]
fn test_editor_selection_deep_note_jumps_page_and_reveal_row() {
    let mut document = two_track_doc();
    document.notes[0] = ChunkedList::from_sorted(
        (0..350u32)
            .map(|i| NoteEvent::new(i * 10, i * 10 + 5, 60, 100, 0))
            .collect::<Vec<_>>(),
    );
    let mut root = create_root();
    root.set_midi_document(document);
    root.set_current_track(0, false);
    root.right_sidebar
        .event_list
        .set_scope(EventListScope::Global);
    root.sync_event_list_selection_from_editor();
    root.editor.selection_insert(320);
    root.sync_event_list_selection_from_editor();
    assert!(matches!(
        root.right_sidebar.event_list.scope(),
        EventListScope::Track(0)
    ));
    assert_eq!(
        root.right_sidebar.event_list.page(),
        1,
        "应跳到目标行所在页"
    );
    assert_eq!(
        root.right_sidebar.event_list.reveal_row(),
        Some(20),
        "应请求显露页内第 20 行（320 = 1*300 + 20）"
    );
}
