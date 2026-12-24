//! 事件列表右键菜单处理器单测：打开同步 / 条目可用性 / 删除分发。

use super::*;
use lumino_message::{EventListInsertPosition, PianoRollContextMenuItem};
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

/// 把系统剪贴板置为纯文本（非音符内容）并等它可读回：
/// 与 `clipboard_io` 同一纪律——正向建立成功后再做负向断言；
/// 无显示环境下读写都失败时探测同样落「无」，两种路径终点一致。
fn set_plain_text_clipboard() {
    for attempt in 0..5 {
        let _ = lumino_platform::clipboard::set_text("普通文本，不是音符");
        if lumino_platform::clipboard::get_text().is_ok_and(|t| t == "普通文本，不是音符")
        {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(20 * (attempt + 1)));
    }
}

/// 无选区打开（非音符行）且剪贴板无可粘贴音符：五项全置灰带说明，
/// 锚点为空（回退演奏指示线）。「插入」入口恒启用、不在此列（本轮仅入口）。
#[test]
fn test_event_list_context_menu_items_disabled_without_selection() {
    set_plain_text_clipboard();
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
    let paste = menu_item(&menu, EventListMenuItemKind::Paste);
    assert!(
        !paste.enabled,
        "剪贴板没有可粘贴音符时粘贴应置灰（与卷帘菜单同一判据）"
    );
    assert!(!paste.hint.is_empty(), "粘贴置灰应带原因说明");
    let taken = root
        .right_sidebar
        .event_list
        .close_context_menu()
        .expect("应有打开态菜单");
    assert_eq!(taken.anchor_tick, None, "非音符行锚点应回退指示线");
}

/// 剪贴板有可粘贴音符时粘贴可用（内容经生产复制路径写入系统剪贴板）。
/// 仅 Windows：无显示环境里复制写不进剪贴板、正向建立不起来，与
/// `clipboard_io` 用例同闸；该用例触碰系统剪贴板，由 nextest 的
/// `clipboard-serial` 组串行（见 `.config/nextest.toml`）。
#[cfg(windows)]
#[test]
fn test_event_list_context_menu_paste_enabled_with_clipboard_notes() {
    use crate::message::EditorAction;

    let mut root = create_root();
    root.set_midi_document(two_track_doc());
    root.set_current_track(0, false);
    let note = NoteEvent::new(480, 960, 60, 100, 0);
    assert!(root.handle_right_sidebar_action(open_action(note)));
    root.right_sidebar.event_list.close_context_menu();

    for attempt in 0..5 {
        let _ = root.handle_editor_action(EditorAction::Copy);
        if root.editor.has_pasteable_note_clipboard() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20 * (attempt + 1)));
    }
    assert!(
        root.editor.has_pasteable_note_clipboard(),
        "前置：复制后系统剪贴板应有可粘贴音符"
    );

    root.editor.selection_clear();
    assert!(root.handle_right_sidebar_action(open_empty_action()));
    let menu = root
        .right_sidebar
        .event_list
        .context_menu_model()
        .expect("应打开菜单");
    assert!(
        menu_item(&menu, EventListMenuItemKind::Paste).enabled,
        "剪贴板有可粘贴音符时粘贴应可用（不依赖选区）"
    );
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

/// 打开菜单后的根（两轨文档 + 右键行音符已同步选区），供插入入口用例复用。
fn root_with_open_menu() -> Root {
    let mut root = create_root();
    root.set_midi_document(two_track_doc());
    root.set_current_track(0, false);
    let note = NoteEvent::new(480, 960, 60, 100, 0);
    assert!(
        root.handle_right_sidebar_action(open_action(note)),
        "打开菜单应成功"
    );
    root
}

/// 「插入」入口快照：父项恒启用、位于删除与批量编辑之间，子项为在前/在后；
/// 点击子项本轮仅关菜单，文档与选区不变（占位语义）。
#[test]
fn test_event_list_insert_entry_snapshot_and_placeholder_click() {
    let mut root = root_with_open_menu();
    let menu = root
        .right_sidebar
        .event_list
        .context_menu_model()
        .expect("应有菜单模型");
    let insert = menu_item(&menu, EventListMenuItemKind::Insert);
    assert!(insert.enabled, "插入父项应恒启用（入口阶段）");
    assert_eq!(insert.label, "插入");
    assert_eq!(insert.submenu.len(), 2, "子菜单应有在前/在后两项");
    assert_eq!(insert.submenu[0].kind, EventListMenuItemKind::InsertBefore);
    assert_eq!(insert.submenu[0].label, "在前方插入");
    assert_eq!(insert.submenu[1].kind, EventListMenuItemKind::InsertAfter);
    assert_eq!(insert.submenu[1].label, "在后方插入");
    // 顺序全表：Cut/Copy/Paste/Delete/Insert/BatchEdit（下标 3/4/5 锁插入位置）。
    assert_eq!(menu.items[3].kind, EventListMenuItemKind::Delete);
    assert_eq!(menu.items[4].kind, EventListMenuItemKind::Insert);
    assert_eq!(menu.items[5].kind, EventListMenuItemKind::BatchEdit);
    assert!(root.handle_right_sidebar_action(
        RightSidebarAction::EventListContextMenuInsertClicked(EventListInsertPosition::Before)
    ));
    assert!(
        root.right_sidebar.event_list.context_menu_model().is_none(),
        "插入子项点击应关闭菜单"
    );
    assert_eq!(
        root.editor.editor_state.data.current_track_notes().len(),
        1,
        "占位不得改文档"
    );
    assert_eq!(
        root.editor.selected_notes_count(),
        1,
        "占位点击不得改动选区"
    );
}
