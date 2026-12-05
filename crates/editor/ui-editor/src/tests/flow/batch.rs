use super::setup_dragging;
use super::setup_dragging_selection;
use crate::Editor;
use crate::note::Note;
use crate::tests::test_helpers;

/// 断言指定音符的 `(tick, key)`（读 view 快照，不是文档存储）。
fn assert_note(editor: &Editor, index: usize, tick: f32, key: u16) {
    let view = editor
        .editor_state
        .data
        .get_note_view(index)
        .expect("音符视图应存在");
    assert_eq!(view.tick, tick, "第 {} 个音符 tick", index + 1);
    assert_eq!(view.key, key, "第 {} 个音符 key", index + 1);
}

/// 拖动第 1 个音符并提交（每次提交 = 独立 undo 节点）。
fn drag_and_commit(editor: &mut Editor, delta_tick: i64, delta_key: i16) {
    setup_dragging(editor, 0, delta_tick, delta_key);
    assert!(editor.commit_current_edit());
}

// ===== 批量拖动完整流程 =====

#[test]
fn test_batch_drag_commit_undo_redo_flow() {
    let mut editor = Editor::new();
    test_helpers::seed_notes(
        &mut editor,
        1,
        0,
        &[
            Note::new(0.0, 60, 240.0),
            Note::new(240.0, 62, 240.0),
            Note::new(480.0, 64, 240.0),
        ],
    );

    // 批量选中索引 0 和 2，拖动 +200, +7
    setup_dragging_selection(&mut editor, [0, 2], 200, 7);
    assert!(editor.commit_current_edit());
    assert_note(&editor, 0, 200.0, 67);
    assert_note(&editor, 1, 240.0, 62); // 未选中，不变
    assert_note(&editor, 2, 680.0, 71);

    // 撤销：所有选中音符恢复原位置
    assert!(editor.undo());
    assert_note(&editor, 0, 0.0, 60);
    assert_note(&editor, 2, 480.0, 64);

    // 重做
    assert!(editor.redo());
    assert_note(&editor, 0, 200.0, 67);
    assert_note(&editor, 2, 680.0, 71);
}

// ===== 连续多次拖动：每次拖动是独立的 undo 节点 =====

#[test]
fn test_multiple_drags_create_independent_undo_steps() {
    let mut editor = Editor::new();
    test_helpers::seed_notes(&mut editor, 1, 0, &[Note::new(0.0, 60, 480.0)]);

    // 第一次拖动：+100, +5；第二次：再 +50, +3
    drag_and_commit(&mut editor, 100, 5);
    assert_note(&editor, 0, 100.0, 65);
    drag_and_commit(&mut editor, 50, 3);
    assert_note(&editor, 0, 150.0, 68);

    // 每次撤销回退一次拖动，撤到底后不可再撤
    assert!(editor.undo());
    assert_note(&editor, 0, 100.0, 65);
    assert!(editor.undo());
    assert_note(&editor, 0, 0.0, 60);
    assert!(!editor.can_undo());

    // 两次重做
    assert!(editor.redo());
    assert_note(&editor, 0, 100.0, 65);
    assert!(editor.redo());
    assert_note(&editor, 0, 150.0, 68);
}
