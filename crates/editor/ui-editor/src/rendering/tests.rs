//! rendering 模块单元测试
//!
//! 从 rendering.rs 主文件拆出，因为主文件接近 600 行限制。

use super::ghost::{
    copy_deltas_for_index, ghost_delta_for_index, has_active_ghost_delta, is_copy_ghosted,
    is_note_ghosted,
};
use crate::EditState;
use lumino_editor_state::DragState;

fn drag_state_with_selected(indices: &[usize], total: usize, dt: i64, dk: i16) -> DragState {
    let mut ds = DragState::from_indices(indices.iter().copied(), total, 0, 0);
    ds.set_delta(dt, dk);
    ds
}

#[test]
fn ghost_delta_idle_with_pending_returns_pending_delta() {
    let pending = Some(drag_state_with_selected(&[1], 4, 120, 3));
    let edit_state = EditState::Idle;

    assert_eq!(
        ghost_delta_for_index(1, &pending, &edit_state),
        Some((120, 3))
    );
    assert_eq!(ghost_delta_for_index(0, &pending, &edit_state), None);
}

#[test]
fn ghost_delta_dragging_returns_drag_state_delta() {
    let drag_state = drag_state_with_selected(&[2], 4, 240, -5);
    let edit_state = EditState::Dragging {
        note_index: 2,
        drag_state,
        last_played_key: 0,
    };

    assert_eq!(
        ghost_delta_for_index(2, &None, &edit_state),
        Some((240, -5))
    );
    assert_eq!(ghost_delta_for_index(1, &None, &edit_state), None);
}

#[test]
fn ghost_delta_dragging_selection_merges_pending_and_drag() {
    let pending = Some(drag_state_with_selected(&[1, 2], 4, 100, 2));
    let drag_state = drag_state_with_selected(&[1, 2], 4, 50, 3);
    let edit_state = EditState::DraggingSelection { drag_state };

    // 选中音符合并两个 delta
    assert_eq!(
        ghost_delta_for_index(1, &pending, &edit_state),
        Some((150, 5))
    );
    // 未选中音符无 delta
    assert_eq!(ghost_delta_for_index(0, &pending, &edit_state), None);
}

#[test]
fn ghost_delta_selecting_or_resizing_applies_pending() {
    // pending 代表已启动异步提交但尚未完成的数据更新，在异步完成前应始终可见，
    // 不应因进入 Selecting / Resizing 等状态而回撤。
    let pending = Some(drag_state_with_selected(&[0], 2, 10, 1));
    let selecting = EditState::Selecting {
        start_tick: 0.0,
        start_key: 0,
        current_tick: 0.0,
        current_key: 0,
        start_y: 0.0,
        current_y: 0.0,
    };
    let resizing = EditState::ResizingStart {
        note_index: 0,
        original_tick: 0.0,
        original_length: 100.0,
    };

    assert_eq!(
        ghost_delta_for_index(0, &pending, &selecting),
        Some((10, 1))
    );
    assert_eq!(ghost_delta_for_index(0, &pending, &resizing), Some((10, 1)));
    // 未在 pending 选中集合中的音符无 delta
    assert_eq!(ghost_delta_for_index(1, &pending, &selecting), None);
}

#[test]
fn ghost_delta_saturates_on_overflow() {
    let pending = Some(drag_state_with_selected(&[0], 1, i64::MAX, i16::MAX));
    let mut drag_state = drag_state_with_selected(&[0], 1, i64::MAX, i16::MAX);
    // 单独设置 delta 为 MAX，避免构造时相加溢出
    drag_state.set_delta(i64::MAX, i16::MAX);
    let edit_state = EditState::DraggingSelection { drag_state };

    assert_eq!(
        ghost_delta_for_index(0, &pending, &edit_state),
        Some((i64::MAX, i16::MAX))
    );
}

// ===== 复制模式（DraggingSelectionCopy / pending_copy）ghost 测试 =====

#[test]
fn copy_ghost_idle_with_pending_copy_marks_selected() {
    let pending_copy = Some(drag_state_with_selected(&[1, 3], 4, 120, 3));
    let edit_state = EditState::Idle;

    // 选中音符标记为复制 ghost（原位置 + 副本位置都要渲染）
    assert!(is_copy_ghosted(1, &pending_copy, &edit_state));
    assert!(is_copy_ghosted(3, &pending_copy, &edit_state));
    assert!(!is_copy_ghosted(0, &pending_copy, &edit_state));
    // Idle + pending_copy：仅旧副本（new 副本 = None）
    let (old, new) = copy_deltas_for_index(1, &pending_copy, &None, &edit_state);
    assert_eq!(old, Some((120, 3)));
    assert_eq!(new, None);
    let (old, new) = copy_deltas_for_index(0, &pending_copy, &None, &edit_state);
    assert_eq!(old, None);
    assert_eq!(new, None);
}

#[test]
fn copy_ghost_dragging_copy_state_marks_selected() {
    let drag_state = drag_state_with_selected(&[2], 4, 240, -5);
    let edit_state = EditState::DraggingSelectionCopy { drag_state };
    let pending_copy = None;

    assert!(is_copy_ghosted(2, &pending_copy, &edit_state));
    assert!(!is_copy_ghosted(0, &pending_copy, &edit_state));
    // 首次复制（无 pending_copy）：仅新副本
    let (old, new) = copy_deltas_for_index(2, &pending_copy, &None, &edit_state);
    assert_eq!(old, None);
    assert_eq!(new, Some((240, -5)));
}

#[test]
fn copy_ghost_merges_pending_copy_and_current_drag() {
    // 连续复制拖动中：旧副本（pending_copy=100）保持原位 + 新副本（=150）跟手——
    // 两条副本并存（"复制下一份"，旧副本不再被吞并）
    let pending_copy = Some(drag_state_with_selected(&[1], 4, 100, 2));
    let drag_state = drag_state_with_selected(&[1], 4, 50, 3);
    let edit_state = EditState::DraggingSelectionCopy { drag_state };

    let (old, new) = copy_deltas_for_index(1, &pending_copy, &None, &edit_state);
    assert_eq!(
        old,
        Some((100, 2)),
        "旧副本保持在上次复制位置（不含当前拖动）"
    );
    assert_eq!(new, Some((150, 5)), "新副本从旧副本位置继续偏移");
    let (old, new) = copy_deltas_for_index(0, &pending_copy, &None, &edit_state);
    assert_eq!(old, None);
    assert_eq!(new, None);
}

#[test]
fn copy_ghost_does_not_affect_move_ghost_semantics() {
    // 复制模式与移动模式互斥：复制中音符不被「移走」（is_note_ghosted = false），
    // 原始位置保留渲染；而普通移动中音符被移走（is_note_ghosted = true）
    let pending_copy = Some(drag_state_with_selected(&[0], 2, 100, 0));
    let copy_state = EditState::DraggingSelectionCopy {
        drag_state: drag_state_with_selected(&[0], 2, 200, 0),
    };
    assert!(
        !is_note_ghosted(0, &None, &copy_state),
        "复制中原始音符不移动"
    );

    let move_state = EditState::DraggingSelection {
        drag_state: drag_state_with_selected(&[0], 2, 200, 0),
    };
    assert!(is_note_ghosted(0, &None, &move_state), "移动中音符被移走");
    assert!(is_copy_ghosted(0, &pending_copy, &copy_state));
}

#[test]
fn has_active_ghost_delta_includes_copy_states() {
    let pending_copy = Some(drag_state_with_selected(&[0], 2, 50, 0));
    let copy_state = EditState::DraggingSelectionCopy {
        drag_state: drag_state_with_selected(&[0], 2, 60, 0),
    };
    // pending_copy 存在 → 需要 ghost 路径（副本渲染）
    assert!(has_active_ghost_delta(
        &None,
        &pending_copy,
        &EditState::Idle
    ));
    // DraggingSelectionCopy 状态 → 需要 ghost 路径
    assert!(has_active_ghost_delta(&None, &None, &copy_state));
    // 无任何 ghost 状态 → false
    assert!(!has_active_ghost_delta(&None, &None, &EditState::Idle));
}

// ===== 复制副本跟随原件移动（move delta 叠加） =====

#[test]
fn copy_delta_stacks_move_delta_pending_drag() {
    // 场景：复制松手（pending_copy=100）→ 普通拖动移动原件（pending_drag=50）
    // 副本应跟随原件移动：副本位置 = 原件 + 100 + 50 = 150
    let pending_copy = Some(drag_state_with_selected(&[1], 4, 100, 2));
    let pending_drag = Some(drag_state_with_selected(&[1], 4, 50, 3));
    let edit_state = EditState::Idle;

    // Idle：仅旧副本（唯一副本跟随移动），无新副本
    let (old, new) = copy_deltas_for_index(1, &pending_copy, &pending_drag, &edit_state);
    assert_eq!(old, Some((150, 5)));
    assert_eq!(new, None);
}

#[test]
fn copy_delta_stacks_move_delta_dragging_selection() {
    // 场景：复制松手（pending_copy=100）→ 用户正在普通拖动（DraggingSelection，drag=50）
    // 副本跟随原件移动：唯一副本（old）位置 = 原件 + 100 + 50 = 150
    let pending_copy = Some(drag_state_with_selected(&[0], 4, 100, 0));
    let move_state = EditState::DraggingSelection {
        drag_state: drag_state_with_selected(&[0], 4, 50, 0),
    };

    let (old, new) = copy_deltas_for_index(0, &pending_copy, &None, &move_state);
    assert_eq!(
        old,
        Some((150, 0)),
        "移动中副本跟随原件（旧副本 + 移动 delta）"
    );
    assert_eq!(new, None, "移动状态无新副本");
    // 未选中的音符无副本偏移
    let (old, new) = copy_deltas_for_index(2, &pending_copy, &None, &move_state);
    assert_eq!(old, None);
    assert_eq!(new, None);
}

#[test]
fn copy_delta_merges_all_three_sources() {
    // 极端组合：pending_drag + pending_copy + DraggingSelectionCopy 同时生效
    let pending_copy = Some(drag_state_with_selected(&[0], 2, 100, 0));
    let pending_drag = Some(drag_state_with_selected(&[0], 2, 10, 0));
    let copy_state = EditState::DraggingSelectionCopy {
        drag_state: drag_state_with_selected(&[0], 2, 5, 0),
    };

    // 旧副本 = 移动 + 旧复制（不含当前复制拖动）
    assert_eq!(
        copy_deltas_for_index(0, &pending_copy, &pending_drag, &copy_state).0,
        Some((110, 0))
    );
    // 新副本 = 移动 + 旧复制 + 当前复制拖动
    assert_eq!(
        copy_deltas_for_index(0, &pending_copy, &pending_drag, &copy_state).1,
        Some((115, 0))
    );
}

// ── 悬浮层互斥优先级（rendering::pick_overlay） ──

use super::{ViewOverlay, pick_overlay};

#[test]
fn overlay_priority_context_menu_wins() {
    assert_eq!(
        pick_overlay(true, true),
        Some(ViewOverlay::ContextMenu),
        "右键菜单与文字输入同时激活时菜单胜出"
    );
}

#[test]
fn overlay_priority_text_tool_when_no_menu() {
    assert_eq!(
        pick_overlay(false, true),
        Some(ViewOverlay::TextToolInput),
        "无菜单时文字输入覆盖层生效"
    );
}

#[test]
fn overlay_priority_none_when_idle() {
    assert_eq!(
        pick_overlay(false, false),
        None,
        "两者都不激活时不渲染悬浮层"
    );
}

// ===== 选中音符逐音符描边矩形 =====

#[test]
fn selected_note_screen_rects_returns_each_selected_note_separately() {
    use crate::note::Note;
    use crate::tests::test_helpers;

    let mut editor = crate::Editor::new();
    test_helpers::seed_notes(
        &mut editor,
        1,
        0,
        &[Note::new(0.0, 60, 480.0), Note::new(480.0, 64, 480.0)],
    );
    assert!(editor.selected_note_screen_rects().is_empty());
    editor.editor_state.interaction.selected_notes.insert(0);
    editor.editor_state.interaction.selected_notes.insert(1);
    let rects = editor.selected_note_screen_rects();
    assert_eq!(rects.len(), 2, "多选应返回每个选中音符各自的矩形");
    let view = &editor.editor_state.view;
    assert_eq!(
        rects[0],
        (
            view.tick_to_x(0.0),
            view.tick_to_x(480.0),
            view.key_to_y(60),
            view.key_to_y(60) + view.zoom_y
        )
    );
    assert_eq!(
        rects[1],
        (
            view.tick_to_x(480.0),
            view.tick_to_x(960.0),
            view.key_to_y(64),
            view.key_to_y(64) + view.zoom_y
        )
    );
}

#[test]
fn selected_note_screen_rects_follow_selection_drag_ghost() {
    use crate::note::Note;
    use crate::tests::test_helpers;

    let mut editor = crate::Editor::new();
    test_helpers::seed_notes(&mut editor, 1, 0, &[Note::new(0.0, 60, 480.0)]);
    editor.editor_state.interaction.selected_notes.insert(0);
    editor.editor_state.interaction.edit_state = EditState::DraggingSelection {
        drag_state: drag_state_with_selected(&[0], 1, 120, 3),
    };
    let rects = editor.selected_note_screen_rects();
    assert_eq!(rects.len(), 1);
    let view = &editor.editor_state.view;
    assert_eq!(rects[0].0, view.tick_to_x(120.0), "描边应跟随拖动 ghost");
    assert_eq!(rects[0].2, view.key_to_y(63), "描边应跟随 key ghost");
}
