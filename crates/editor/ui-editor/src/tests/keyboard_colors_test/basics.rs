//! 键盘颜色基础路径：二分定位、音符边界、功能开关、无文档与边界 tick

use super::*;

#[test]
fn test_keyboard_colors_binary_search_at_mid_note() {
    let doc = make_test_doc();
    let mut editor = Editor::new();
    editor.playback_key_state.key_colors.enabled = true;
    editor.editor_state.data.document = Some(doc);

    // 设置播放位置为 tick 240（在第一个音符中间）
    editor.playback_position = 240.0;
    editor.update_playback_key_colors();

    // 验证：C4 (key=60) 和 G4 (key=67) 应该被着色
    assert_ne!(
        editor.playback_key_state.key_colors.colors[60 * 4 + 3],
        0,
        "C4 should be colored at tick 240"
    );
    assert_ne!(
        editor.playback_key_state.key_colors.colors[67 * 4 + 3],
        0,
        "G4 should be colored at tick 240"
    );
    // E4 (key=64) 从 tick 480 开始，在 tick 240 不应该被着色
    assert_eq!(
        editor.playback_key_state.key_colors.colors[64 * 4 + 3],
        0,
        "E4 should NOT be colored at tick 240"
    );
}

#[test]
fn test_keyboard_colors_at_note_boundary() {
    let doc = make_test_doc();
    let mut editor = Editor::new();
    editor.playback_key_state.key_colors.enabled = true;
    editor.editor_state.data.document = Some(doc);

    // 在 tick 480：C4 刚结束 (end=480)，E4 刚开 始 (start=480)
    // 活动音符判断：start <= 480 < end
    // C4: 0 <= 480 < 480 → false（已结束）
    // E4: 480 <= 480 < 960 → true（刚开始）
    editor.playback_position = 480.0;
    editor.update_playback_key_colors();

    assert_eq!(
        editor.playback_key_state.key_colors.colors[60 * 4 + 3],
        0,
        "C4 should have ended at tick 480"
    );
    assert_ne!(
        editor.playback_key_state.key_colors.colors[64 * 4 + 3],
        0,
        "E4 should be active at tick 480"
    );
    assert_ne!(
        editor.playback_key_state.key_colors.colors[67 * 4 + 3],
        0,
        "G4 should still be active at tick 480"
    );
}

#[test]
fn test_keyboard_colors_with_disable() {
    let doc = make_test_doc();
    let mut editor = Editor::new();
    editor.playback_key_state.key_colors.enabled = false; // 功能关闭
    editor.editor_state.data.document = Some(doc);

    editor.playback_position = 240.0;
    editor.update_playback_key_colors();

    // 功能关闭时不生成颜色
    assert_eq!(editor.playback_key_state.key_colors.colors, [0u8; 1024]);
}

#[test]
fn test_keyboard_colors_no_document() {
    let mut editor = Editor::new();
    editor.playback_key_state.key_colors.enabled = true;
    // document 为 None

    editor.playback_position = 240.0;
    editor.update_playback_key_colors();

    // 无文档时不生成颜色（不应该 crash）
    assert_eq!(editor.playback_key_state.key_colors.colors, [0u8; 1024]);
}

#[test]
fn test_keyboard_colors_tick_0() {
    let doc = make_test_doc();
    let mut editor = Editor::new();
    editor.playback_key_state.key_colors.enabled = true;
    editor.editor_state.data.document = Some(doc);

    // 播放位置为 0（停止状态）
    editor.playback_position = 0.0;
    editor.update_playback_key_colors();

    // 停止时清空颜色
    assert_eq!(editor.playback_key_state.key_colors.colors, [0u8; 1024]);
}

#[test]
fn test_keyboard_colors_tick_after_all_notes_end() {
    let doc = make_test_doc();
    let mut editor = Editor::new();
    editor.playback_key_state.key_colors.enabled = true;
    editor.editor_state.data.document = Some(doc);

    // tick 2000：所有音符已结束（最大 end=1920）
    editor.playback_position = 2000.0;
    editor.update_playback_key_colors();

    // 所有音符应结束，没有颜色
    assert_eq!(editor.playback_key_state.key_colors.colors, [0u8; 1024]);
}

/// PFA 键色优先级：同键取 `(start_tick, 轨下标)` 最大者（与扫描/索引顺序无关）。
#[test]
fn test_keyboard_colors_latest_start_then_higher_track() {
    let track0 = vec![
        NoteEvent::new(100, 300, 60, 100, 0),
        NoteEvent::new(200, 1000, 64, 100, 0),
    ];
    let track1 = vec![
        NoteEvent::new(0, 1000, 60, 100, 1),
        NoteEvent::new(200, 1000, 64, 100, 1),
    ];
    let doc = MidiDocument {
        notes: vec![
            lumino_midi_loader::ChunkedList::from_sorted(track0),
            lumino_midi_loader::ChunkedList::from_sorted(track1),
        ],
        tempo_changes: vec![(0, 120.0)],
        time_signatures: vec![(0, 4, 4)],
        key_signatures: vec![(0, 0, false)],
        control_events: lumino_midi_loader::ChunkedList::new(),
        lyrics: vec![],
        markers: vec![],
        text_events: vec![],
        sys_ex: vec![],
        track_names: vec![Some("T0".into()), Some("T1".into())],
        total_ticks: 1000,
        track_count: 2,
        tracks: lumino_midi_loader::TrackManager::new(2),
        division: 480,
        track_ports: vec![],
        track_max_end_ticks: vec![],
    };
    let c0 = crate::onion_track_color(0);
    let c1 = crate::onion_track_color(1);
    let mut editor = Editor::new();
    editor.playback_key_state.key_colors.enabled = true;
    editor.editor_state.data.document = Some(doc);

    // tick 200：key60 由后起轨 0（start=100）胜出；key64 同起点由更高轨 1 胜出。
    editor.playback_position = 200.0;
    editor.update_playback_key_colors();
    assert_eq!(
        &editor.playback_key_state.key_colors.colors[60 * 4..60 * 4 + 4],
        &c0,
        "后起音符胜出（即使轨下标更小）"
    );
    assert_eq!(
        &editor.playback_key_state.key_colors.colors[64 * 4..64 * 4 + 4],
        &c1,
        "同起点由更高轨下标胜出"
    );

    // tick 400：轨 0 的后起短音符已结束，键色回到仍按住的长音符轨 1。
    editor.playback_position = 400.0;
    editor.update_playback_key_colors();
    assert_eq!(
        &editor.playback_key_state.key_colors.colors[60 * 4..60 * 4 + 4],
        &c1,
        "后起音符结束后应由仍活跃音符接管键色"
    );
}
