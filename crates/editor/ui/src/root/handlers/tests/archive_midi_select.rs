//! 压缩包多文件选择对话框处理器测试（MIDI-LOADER-001）。

use super::*;
use crate::host::DialogResult;
use crate::message::{ArchiveMidiSelectAction, Message};
use crate::state::root_state::DialogType;

/// 打开对话框并注入两个候选条目；默认不选中。
fn setup_archive_dialog() -> Root {
    let mut root = create_root();
    root.set_archive_midi_select_dialog(vec!["first.mid".to_owned(), "sub/second.mid".to_owned()]);
    root
}

#[test]
fn test_open_defaults_to_no_selection() {
    let root = setup_archive_dialog();
    let state = &root.state.dialogs.archive_midi_select_dialog;
    assert!(state.is_open);
    assert_eq!(
        root.state.dialogs.dialog_type,
        DialogType::ArchiveMidiSelect
    );
    assert_eq!(state.selected_index, None, "打开时默认不选中");
    assert_eq!(state.entries.len(), 2);
}

#[test]
fn test_selection_changed_updates_and_rejects_out_of_range() {
    let mut root = setup_archive_dialog();
    let mut handler = DialogHandler::new();

    handler.handle(
        &mut root,
        Message::ArchiveMidiSelect(ArchiveMidiSelectAction::SelectionChanged(1)),
    );
    assert_eq!(
        root.state.dialogs.archive_midi_select_dialog.selected_index,
        Some(1)
    );

    handler.handle(
        &mut root,
        Message::ArchiveMidiSelect(ArchiveMidiSelectAction::SelectionChanged(9)),
    );
    assert_eq!(
        root.state.dialogs.archive_midi_select_dialog.selected_index,
        Some(1),
        "越界下标不得改变选中态"
    );
}

#[test]
fn test_confirm_valid_entry_emits_result_and_closes() {
    let mut root = setup_archive_dialog();
    let mut handler = DialogHandler::new();

    handler.handle(
        &mut root,
        Message::ArchiveMidiSelect(ArchiveMidiSelectAction::Confirm {
            name: "sub/second.mid".to_owned(),
        }),
    );

    match root.state.dialog_result.as_ref() {
        Some(DialogResult::ArchiveMidiSelect { name }) => {
            assert_eq!(name, "sub/second.mid");
        }
        other => panic!("应产出 ArchiveMidiSelect 结果，实际：{other:?}"),
    }
    assert_eq!(root.state.dialogs.dialog_type, DialogType::None);
    assert!(!root.state.dialogs.archive_midi_select_dialog.is_open);
}

#[test]
fn test_confirm_unknown_entry_is_ignored() {
    let mut root = setup_archive_dialog();
    let mut handler = DialogHandler::new();

    handler.handle(
        &mut root,
        Message::ArchiveMidiSelect(ArchiveMidiSelectAction::Confirm {
            name: "not-in-list.mid".to_owned(),
        }),
    );

    assert!(
        root.state.dialog_result.is_none(),
        "未知条目不得交给 Runner"
    );
    assert_eq!(
        root.state.dialogs.dialog_type,
        DialogType::ArchiveMidiSelect,
        "对话框应保持打开"
    );
}

#[test]
fn test_cancel_emits_cancel_and_closes() {
    let mut root = setup_archive_dialog();
    let mut handler = DialogHandler::new();

    handler.handle(
        &mut root,
        Message::ArchiveMidiSelect(ArchiveMidiSelectAction::Cancel),
    );

    assert!(matches!(
        root.state.dialog_result,
        Some(DialogResult::Cancel)
    ));
    assert_eq!(root.state.dialogs.dialog_type, DialogType::None);
    assert!(!root.state.dialogs.archive_midi_select_dialog.is_open);
}
