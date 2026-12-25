//! 事件列表行编辑处理器单测：改型转换 / 改值钳制 / 空壳物化 / 指挥轨禁 Bend。

use super::menu::root_with_open_menu;
use super::*;
use lumino_message::{
    EventListDetailField, EventListInsertPosition, EventListRowAnchor, EventListRowKind,
    EventListRowTarget,
};
use lumino_note_core::automation::{AutomationEdit, AutomationTarget, SegmentShape};
use lumino_ui_egui::chrome::EventListRowRef;

/// 右键行音符（480..960, key60, vel100, ch0）的消息层引用与排序锚。
fn note_target() -> (EventListRowTarget, EventListRowAnchor, NoteEvent) {
    let note = NoteEvent::new(480, 960, 60, 100, 0);
    let anchor = EventListRowAnchor {
        tick: 480,
        track: Some(0),
        channel: 0,
        kind_rank: 0,
        secondary: 60,
        duration: 480,
    };
    (EventListRowTarget::Note { track: 0, note }, anchor, note)
}

/// 取面板模型中唯一的空壳行引用 id。
fn only_shell_id(root: &Root) -> u64 {
    let model = root
        .right_sidebar
        .event_list
        .panel_model(panel_input(root, false));
    let shells: Vec<u64> = model
        .rows
        .iter()
        .filter_map(|row| match row.row_ref {
            EventListRowRef::Shell(id) => Some(id),
            _ => None,
        })
        .collect();
    assert_eq!(
        shells.len(),
        1,
        "应有且仅有一个空壳，行引用: {:?}",
        model.rows.iter().map(|row| row.row_ref).collect::<Vec<_>>()
    );
    shells[0]
}

/// 发出一个右侧栏动作并断言被处理（压缩测试行数）。
fn send(root: &mut Root, action: RightSidebarAction) {
    assert!(
        root.handle_right_sidebar_action(action),
        "动作应被处理器接纳"
    );
}

/// 改型动作构造（压缩测试行数，格式化开销不进测试体）。
fn type_changed(
    target: EventListRowTarget,
    anchor: EventListRowAnchor,
    to: EventListRowKind,
) -> RightSidebarAction {
    RightSidebarAction::EventListRowTypeChanged { target, anchor, to }
}

/// 改格动作构造（同上）。
fn cell_edited(
    target: EventListRowTarget,
    field: EventListDetailField,
    value: i32,
) -> RightSidebarAction {
    RightSidebarAction::EventListDetailCellEdited {
        target,
        field,
        value,
    }
}

/// 真实音符 key 改值并钳制：999 → 127、vel -5 → 0、gate 0 → 1（end=start+1）。
/// 音符按值定位，逐格改后须以新值作下一格目标（与 UI 每帧重建模型同理）。
#[test]
fn test_note_detail_edit_clamps_and_updates() {
    let (_, _, mut note) = note_target();
    let mut root = root_with_open_menu();
    let edits = [
        (EventListDetailField::Key, 999),
        (EventListDetailField::Velocity, -5),
        (EventListDetailField::Gate, 0),
    ];
    for (field, value) in edits {
        assert!(
            root.handle_right_sidebar_action(RightSidebarAction::EventListDetailCellEdited {
                target: EventListRowTarget::Note { track: 0, note },
                field,
                value,
            })
        );
        match field {
            EventListDetailField::Key => note.key = 127,
            EventListDetailField::Velocity => note.velocity = 0,
            EventListDetailField::Gate => note.end_tick = 481,
            _ => {}
        }
    }
    let notes = root.editor.editor_state.data.track_notes(0);
    assert_eq!(notes.len(), 1, "改值不得增删音符");
    let (_, first) = notes.iter_window(0, 1).next().expect("应剩一个音符");
    assert_eq!(*first, note, "三格应钳制后逐格写回");
}

/// 真实音符改型为 CC：原音符删除，同位出现已定型 CC 空壳（文档不新增事件）。
#[test]
fn test_note_type_change_to_cc_converts_to_shell() {
    let (target, anchor, _) = note_target();
    let mut root = root_with_open_menu();
    assert!(
        root.handle_right_sidebar_action(RightSidebarAction::EventListRowTypeChanged {
            target,
            anchor,
            to: EventListRowKind::Cc,
        })
    );
    assert_eq!(
        root.editor.editor_state.data.track_notes(0).len(),
        0,
        "改型应删除原真实音符"
    );
    let model = root
        .right_sidebar
        .event_list
        .panel_model(panel_input(&root, false));
    assert_eq!(model.rows.len(), 1, "应只剩转换空壳一行");
    assert!(
        matches!(model.rows[0].row_ref, EventListRowRef::Shell(_)),
        "应为空壳行"
    );
    assert_eq!(model.rows[0].kind, "CC", "空壳应已定型为 CC");
    assert_eq!(model.rows[0].cells.len(), 2, "CC 空壳应有两格");
    assert!(
        model.rows[0].cells.iter().all(|cell| cell.text.is_empty()),
        "改型应清详情"
    );
}

/// 空壳定型 CC 并填满两格：物化为真实 CC 事件（值 300 钳为 127），壳消失。
#[test]
fn test_shell_cc_fill_materializes() {
    let (_, anchor, _) = note_target();
    let mut root = root_with_open_menu();
    send(
        &mut root,
        RightSidebarAction::EventListContextMenuInsertClicked(EventListInsertPosition::After),
    );
    let shell = EventListRowTarget::Shell(only_shell_id(&root));
    send(&mut root, type_changed(shell, anchor, EventListRowKind::Cc));
    send(
        &mut root,
        cell_edited(shell, EventListDetailField::CcNumber, 7),
    );
    send(
        &mut root,
        cell_edited(shell, EventListDetailField::CcValue, 300),
    );
    let data = &root.editor.editor_state.data;
    let lane = data
        .find_automation_lane(0, &AutomationTarget::CC { controller: 7 })
        .expect("物化应建 CC7 lane");
    let events: Vec<(u32, u16)> = data.automation_lanes[lane]
        .events
        .iter()
        .map(|e| (e.tick, e.value))
        .collect();
    assert_eq!(events, vec![(480, 127)], "应物化 CC7@480 且值钳为 127");
    let view = root
        .right_sidebar
        .event_list
        .panel_model(panel_input(&root, false));
    assert!(
        view.rows
            .iter()
            .all(|row| !matches!(row.row_ref, EventListRowRef::Shell(_))),
        "物化后空壳应消失"
    );
}

/// Bend 真实行带符号改值：输入 -8192 应落原始值 0。
#[test]
fn test_bend_signed_value_edit() {
    let mut root = create_root();
    root.set_midi_document(two_track_doc());
    root.editor
        .editor_state
        .data
        .apply_automation_edit(AutomationEdit::Add {
            track_idx: 0,
            target: AutomationTarget::PitchBend,
            channel: 0,
            tick: 480,
            value: 8292,
            shape: SegmentShape::Step,
        });
    let target = EventListRowTarget::Bend {
        track: 0,
        channel: 0,
        tick: 480,
        value: 8292,
    };
    assert!(
        root.handle_right_sidebar_action(RightSidebarAction::EventListDetailCellEdited {
            target,
            field: EventListDetailField::BendValue,
            value: -99999,
        })
    );
    let data = &root.editor.editor_state.data;
    let lane = data
        .find_automation_lane(0, &AutomationTarget::PitchBend)
        .expect("应有 Bend lane");
    assert_eq!(
        data.automation_lanes[lane].events[0].value, 0,
        "-8192 输入应钳为原始 0"
    );
}

/// 指挥轨空壳禁选 Bend（仍可定型 CC）：拦截在处理器层。
#[test]
fn test_conductor_shell_bend_rejected() {
    let mut root = root_with_open_menu();
    let conductor = root
        .sidebar
        .tracks
        .iter()
        .find(|t| t.is_conductor)
        .expect("应有指挥轨");
    let anchor = EventListRowAnchor {
        tick: 0,
        track: Some(u16::try_from(conductor.id).expect("指挥轨 id 应在 u16 内")),
        channel: 0,
        kind_rank: 4,
        secondary: 0,
        duration: 0,
    };
    let shell_id = root
        .right_sidebar
        .event_list
        .create_shell(&anchor, 0, None, 0);
    let shell = EventListRowTarget::Shell(shell_id);
    send(
        &mut root,
        type_changed(shell, anchor, EventListRowKind::Bend),
    );
    let kind_of = |root: &Root| {
        root.right_sidebar
            .event_list
            .shell_snapshot(shell_id)
            .expect("壳应仍在")
            .kind
    };
    assert_eq!(kind_of(&root), None, "指挥轨空壳不得定型 Bend");
    send(&mut root, type_changed(shell, anchor, EventListRowKind::Cc));
    assert_eq!(
        kind_of(&root),
        Some(EventListRowKind::Cc),
        "指挥轨空壳仍可定型 CC"
    );
}
