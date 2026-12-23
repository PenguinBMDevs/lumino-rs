//! 事件列表右键菜单处理器单测：打开同步 / 条目可用性 / 删除分发。

use super::*;
use lumino_message::PianoRollContextMenuItem;
use lumino_ui_egui::chrome::EventListMenuItemKind;

fn menu_item(
    menu: &lumino_ui_egui::chrome::EventListContextMenuModel,
    kind: EventListMenuItemKind,
) -> &lumino_ui_egui::chrome::EventListMenuItemModel {
    menu.items
        .iter()
        .find(|item| item.kind == kind)
        .expect("应有对应菜单项")
}

fn open_empty_action() -> RightSidebarAction {
    RightSidebarAction::EventListContextMenuOpened {
        notes: vec![],
        tick: 0,
        track: None,
        note: None,
        x: 1.0,
        y: 2.0,
    }
}

fn open_action(note: NoteEvent) -> RightSidebarAction {
    RightSidebarAction::EventListContextMenuOpened {
        notes: vec![EventListNoteTarget {
            track: Some(0),
            note,
        }],
        tick: note.start_tick,
        track: Some(0),
        note: Some(note),
        x: 12.0,
        y: 34.0,
    }
}

/// 打开菜单：右键行选区先同步到编辑器（当前轨音符），条目随之可用，
/// 粘贴锚点冻结为右键行音符结束 tick。
#[test]
fn test_event_list_context_menu_open_syncs_selection_and_anchor() {
    let mut root = create_root();
    root.set_midi_document(two_track_doc());
    root.set_current_track(0, false);
    let note = NoteEvent::new(480, 960, 60, 100, 0);

    assert!(root.handle_right_sidebar_action(open_action(note)));
    assert_eq!(
        root.editor.selected_notes_count(),
        1,
        "右键行音符应同步为编辑器选区"
    );
    let menu = root
        .right_sidebar
        .event_list
        .context_menu_model()
        .expect("打开后应有菜单模型");
    let cut = menu
        .items
        .iter()
        .find(|item| item.kind == EventListMenuItemKind::Cut)
        .expect("应有剪切项");
    assert!(cut.enabled, "有选区时剪切应可用");
    let taken = root
        .right_sidebar
        .event_list
        .close_context_menu()
        .expect("应有打开态菜单");
    assert_eq!(
        taken.anchor_tick,
        Some(960),
        "粘贴锚点应为右键行音符结束 tick"
    );
}

/// 无选区打开（非音符行）：剪切/复制/删除/批量编辑置灰带说明，粘贴始终可用，
/// 锚点为空（回退演奏指示线）。
#[test]
fn test_event_list_context_menu_items_disabled_without_selection() {
    let mut root = create_root();
    root.set_midi_document(two_track_doc());
    root.set_current_track(0, false);

    assert!(root.handle_right_sidebar_action(open_empty_action()));
    let menu = root
        .right_sidebar
        .event_list
        .context_menu_model()
        .expect("应打开菜单");
    for kind in [
        EventListMenuItemKind::Cut,
        EventListMenuItemKind::Copy,
        EventListMenuItemKind::Delete,
        EventListMenuItemKind::BatchEdit,
    ] {
        let item = menu_item(&menu, kind);
        assert!(!item.enabled, "无选区时 {kind:?} 应置灰");
        assert!(!item.hint.is_empty(), "置灰项应带原因说明");
    }
    assert!(
        menu_item(&menu, EventListMenuItemKind::Paste).enabled,
        "粘贴与选区无关应始终可用"
    );
    let taken = root
        .right_sidebar
        .event_list
        .close_context_menu()
        .expect("应有打开态菜单");
    assert_eq!(taken.anchor_tick, None, "非音符行锚点应回退指示线");
}

/// 删除分发：删除同步选区中的音符并关闭菜单（与卷帘菜单删除同一路径）。
#[test]
fn test_event_list_context_menu_delete_removes_synced_notes() {
    let mut root = create_root();
    root.set_midi_document(two_track_doc());
    root.set_current_track(0, false);
    let note = NoteEvent::new(480, 960, 60, 100, 0);
    assert!(root.handle_right_sidebar_action(open_action(note)));
    assert_eq!(
        root.editor.editor_state.data.current_track_notes().len(),
        1,
        "前置：当前轨应有 1 个音符"
    );

    assert!(
        root.handle_right_sidebar_action(RightSidebarAction::EventListContextMenuItemClicked(
            PianoRollContextMenuItem::Delete
        ))
    );
    assert_eq!(
        root.editor.editor_state.data.current_track_notes().len(),
        0,
        "删除应删掉已同步选区的音符"
    );
    assert!(
        root.right_sidebar.event_list.context_menu_model().is_none(),
        "项点击后菜单应关闭"
    );
    assert_eq!(
        root.editor.selected_notes_count(),
        0,
        "删除后编辑器选区应清空"
    );
}
