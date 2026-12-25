//! 事件列表行编辑处理器：类型格改型 / 详情格改值 / 空壳物化。
//!
//! - 改型：真实行选不同类型 = 删除原真实事件（单步历史可撤销）并在同位
//!   建已定型空壳；空壳选类型只设待填种类并清已填格。选同类型无操作；
//!   指挥轨禁选 Bend（与力度面板同口径，UI 已隐藏、此处再拦截）。
//! - 改值：真实音符走就地改字段（当前轨，保 release_velocity 与索引稳定）
//!   或跨轨 update_note；真实 CC/Bend 走 AutomationEdit（自动同步唯一
//!   权威文档）；空壳只暂存格值，必填全齐才物化为真实事件并删壳。
//! - 全部写路径先 push_history，失败即 discard_last_history 不留空步；
//!   音符类变更后刷新选区同步基线（见 sync 子模块），防检测器误判外部变化。

use lumino_core::automation::cc_value_range;
use lumino_message::{
    EventListDetailField, EventListRowAnchor, EventListRowKind, EventListRowTarget,
};
use lumino_midi_model::NoteEvent;
use lumino_note_core::automation::{AutomationEdit, AutomationTarget, SegmentShape};
use lumino_note_core::note::Note;

use super::sync::refresh_event_list_selection_baseline;
use crate::right_sidebar::event_list::ShellRow;
use crate::root::Root;

/// 单击类型格改型（见模块头）。
pub(super) fn on_row_type_changed(
    root: &mut Root,
    target: EventListRowTarget,
    anchor: EventListRowAnchor,
    to: EventListRowKind,
) -> bool {
    // 选同类型无操作（不清空详情）。
    if current_kind(root, &target) == Some(to) {
        return true;
    }
    match target {
        EventListRowTarget::Shell(id) => {
            let Some(shell) = root.right_sidebar.event_list.shell_snapshot(id) else {
                return true;
            };
            if to == EventListRowKind::Bend && is_conductor_track(root, shell.track) {
                tracing::debug!("事件列表: 指挥轨忽略 Bend 改型（空壳 {id}）");
                return true;
            }
            root.right_sidebar.event_list.set_shell_kind(id, to);
        }
        EventListRowTarget::Note { track, note } => {
            if delete_note_by_value(root, track, note) {
                create_shell_at(root, &anchor, to);
            }
        }
        EventListRowTarget::Cc {
            track,
            tick,
            controller,
            ..
        } => {
            if to == EventListRowKind::Bend && is_conductor_track(root, track) {
                tracing::debug!("事件列表: 指挥轨忽略 Bend 改型");
                return true;
            }
            if delete_automation_event(root, track, AutomationTarget::CC { controller }, tick) {
                create_shell_at(root, &anchor, to);
            }
        }
        EventListRowTarget::Bend { track, tick, .. } => {
            if delete_automation_event(root, track, AutomationTarget::PitchBend, tick) {
                create_shell_at(root, &anchor, to);
            }
        }
    }
    refresh_event_list_selection_baseline(root);
    true
}

/// 双击详情格提交（见模块头）。
pub(super) fn on_detail_cell_edited(
    root: &mut Root,
    target: EventListRowTarget,
    field: EventListDetailField,
    value: i32,
) -> bool {
    match target {
        EventListRowTarget::Note { track, note } => {
            edit_note_field(root, track, note, field, value)
        }
        EventListRowTarget::Cc {
            track,
            channel,
            tick,
            controller,
            value: old_value,
        } => match field {
            EventListDetailField::CcNumber => {
                change_cc_number(root, track, channel, tick, controller, old_value, value)
            }
            EventListDetailField::CcValue => {
                let (lo, hi) = cc_value_range(controller);
                let new_value = value.clamp(i32::from(lo), i32::from(hi)) as u16;
                move_automation_value(
                    root,
                    track,
                    AutomationTarget::CC { controller },
                    tick,
                    old_value,
                    new_value,
                )
            }
            _ => true,
        },
        EventListRowTarget::Bend {
            track,
            tick,
            value: old_raw,
            ..
        } => {
            if field == EventListDetailField::BendValue {
                let signed = value.clamp(-8192, 8191);
                let new_raw = (signed + 8192) as u16;
                move_automation_value(
                    root,
                    track,
                    AutomationTarget::PitchBend,
                    tick,
                    old_raw,
                    new_raw,
                );
            }
            true
        }
        EventListRowTarget::Shell(id) => fill_shell(root, id, field, value),
    };
    true
}

/// 目标行当前类型（同类无操作判定用）。
fn current_kind(root: &Root, target: &EventListRowTarget) -> Option<EventListRowKind> {
    match target {
        EventListRowTarget::Note { .. } => Some(EventListRowKind::Note),
        EventListRowTarget::Cc { .. } => Some(EventListRowKind::Cc),
        EventListRowTarget::Bend { .. } => Some(EventListRowKind::Bend),
        EventListRowTarget::Shell(id) => root
            .right_sidebar
            .event_list
            .shell_snapshot(*id)
            .and_then(|shell| shell.kind),
    }
}

/// 在锚点建已定型空壳（偏置 0 = 同位；通道/轨由锚继承，轨缺失回退当前轨）。
fn create_shell_at(root: &mut Root, anchor: &EventListRowAnchor, kind: EventListRowKind) {
    let fallback = u16::try_from(root.editor.current_track()).unwrap_or(0);
    root.right_sidebar
        .event_list
        .create_shell(anchor, 0, Some(kind), fallback);
}

/// 音轨是否指挥轨（按侧栏 id 查表，与力度面板同一判据）。
fn is_conductor_track(root: &Root, track: u16) -> bool {
    root.sidebar
        .tracks
        .iter()
        .any(|track_info| track_info.is_conductor && track_info.id == usize::from(track))
}

/// 当前最大可编辑 key（visible_key_count - 1，与批量编辑同口径）。
fn max_key(root: &Root) -> i32 {
    i32::from(
        root.editor
            .editor_state
            .view
            .visible_key_count
            .saturating_sub(1),
    )
}

/// 按轨 + 音符值定位首个匹配下标（同 tick 窗口扫描）。
fn find_note_index(root: &Root, track: u16, note: &NoteEvent) -> Option<usize> {
    let notes = root
        .editor
        .editor_state
        .data
        .track_notes(usize::from(track));
    let (lo, hi) = notes.window_range(note.start_tick, note.start_tick.saturating_add(1), 0);
    notes
        .iter_window(lo, hi)
        .find_map(|(index, event)| (*event == *note).then_some(index))
}

/// 删除真实音符（改型转换用）：单步历史；被删音符若在当前选区内则清选区
/// （删除后索引前移，悬空索引会误指下一音符）。
fn delete_note_by_value(root: &mut Root, track: u16, note: NoteEvent) -> bool {
    let Some(index) = find_note_index(root, track, &note) else {
        return false;
    };
    let on_current = usize::from(track) == root.editor.current_track();
    let was_selected = on_current
        && root
            .editor
            .editor_state
            .interaction
            .selected_notes
            .contains(&index);
    root.editor.push_history();
    if root
        .editor
        .editor_state
        .data
        .remove_note(usize::from(track), index)
        .is_none()
    {
        root.editor.editor_state.data.discard_last_history();
        return false;
    }
    if was_selected {
        root.editor.selection_clear();
    }
    root.update_playback_notes();
    true
}

/// 删除真实自动化事件（改型转换用）：按 tick 删除该 lane 事件（CC 同 tick
/// 唯一；Bend 跳变对同 tick 两条一并删，见自动化删语义）。
fn delete_automation_event(
    root: &mut Root,
    track: u16,
    target: AutomationTarget,
    tick: u32,
) -> bool {
    let data = &root.editor.editor_state.data;
    let Some(lane_idx) = data.find_automation_lane(track, &target) else {
        return false;
    };
    root.editor.push_history();
    let changed = root
        .editor
        .editor_state
        .data
        .apply_automation_edit(AutomationEdit::Delete {
            track_idx: track,
            lane_idx,
            tick,
        });
    if !changed {
        root.editor.editor_state.data.discard_last_history();
        return false;
    }
    root.update_playback_notes();
    true
}

/// 同 tick 改值（CC 值 / Bend 值）：Move 以旧值消歧（Bend 跳变对）。
fn move_automation_value(
    root: &mut Root,
    track: u16,
    target: AutomationTarget,
    tick: u32,
    old_value: u16,
    new_value: u16,
) -> bool {
    if old_value == new_value {
        return true;
    }
    let Some(lane_idx) = root
        .editor
        .editor_state
        .data
        .find_automation_lane(track, &target)
    else {
        return false;
    };
    root.editor.push_history();
    let changed = root
        .editor
        .editor_state
        .data
        .apply_automation_edit(AutomationEdit::Move {
            track_idx: track,
            lane_idx,
            old_tick: tick,
            old_value: Some(old_value),
            new_tick: tick,
            new_value,
        });
    if !changed {
        root.editor.editor_state.data.discard_last_history();
        return false;
    }
    root.update_playback_notes();
    true
}

/// CC 改号：单步历史内删旧号事件 + 在新号 lane 同 tick/值新建。
fn change_cc_number(
    root: &mut Root,
    track: u16,
    channel: u8,
    tick: u32,
    old_controller: u8,
    value: u16,
    new_value: i32,
) -> bool {
    let new_controller = new_value.clamp(0, 127) as u8;
    if new_controller == old_controller {
        return true;
    }
    let old_target = AutomationTarget::CC {
        controller: old_controller,
    };
    let Some(lane_idx) = root
        .editor
        .editor_state
        .data
        .find_automation_lane(track, &old_target)
    else {
        return false;
    };
    root.editor.push_history();
    let data = &mut root.editor.editor_state.data;
    let deleted = data.apply_automation_edit(AutomationEdit::Delete {
        track_idx: track,
        lane_idx,
        tick,
    });
    let added = deleted
        && data.apply_automation_edit(AutomationEdit::Add {
            track_idx: track,
            target: AutomationTarget::CC {
                controller: new_controller,
            },
            channel,
            tick,
            value,
            shape: SegmentShape::Step,
        });
    if !deleted || !added {
        data.discard_last_history();
        return false;
    }
    root.update_playback_notes();
    true
}

/// 真实音符字段改值。
fn edit_note_field(
    root: &mut Root,
    track: u16,
    note: NoteEvent,
    field: EventListDetailField,
    value: i32,
) -> bool {
    let clamped = match field {
        EventListDetailField::Key => value.clamp(0, max_key(root)),
        EventListDetailField::Velocity => value.clamp(0, 127),
        EventListDetailField::Gate => value.clamp(1, i32::MAX),
        _ => return true,
    };
    let Some(index) = find_note_index(root, track, &note) else {
        return false;
    };
    root.editor.push_history();
    let on_current = usize::from(track) == root.editor.current_track();
    let changed = if on_current {
        edit_note_in_place(root, index, field, clamped)
    } else {
        edit_note_cross_track(root, track, index, &note, field, clamped)
    };
    if !changed {
        root.editor.editor_state.data.discard_last_history();
        return false;
    }
    root.update_playback_notes();
    refresh_event_list_selection_baseline(root);
    true
}

/// 当前轨就地改字段（保 release_velocity 与全部索引稳定）。
fn edit_note_in_place(
    root: &mut Root,
    index: usize,
    field: EventListDetailField,
    value: i32,
) -> bool {
    let data = &mut root.editor.editor_state.data;
    {
        let Some(list) = data
            .document
            .as_mut()
            .and_then(|doc| doc.track_notes_mut(data.current_track))
        else {
            return false;
        };
        let Some(event) = list.get_mut(index) else {
            return false;
        };
        match field {
            EventListDetailField::Key => event.key = value as u8,
            EventListDetailField::Velocity => event.velocity = value as u8,
            EventListDetailField::Gate => {
                event.end_tick = event.start_tick.saturating_add(value as u32);
            }
            _ => return false,
        }
    }
    data.record_update_ranges(&[index]);
    true
}

/// 跨轨改字段（update_note 路径；release_velocity 归零与拖动路径同一既有限制）。
fn edit_note_cross_track(
    root: &mut Root,
    track: u16,
    index: usize,
    old: &NoteEvent,
    field: EventListDetailField,
    value: i32,
) -> bool {
    let mut key = u16::from(old.key);
    let mut velocity = old.velocity;
    let mut gate = (old.end_tick - old.start_tick) as f32;
    match field {
        EventListDetailField::Key => key = value as u16,
        EventListDetailField::Velocity => velocity = value as u8,
        EventListDetailField::Gate => gate = value as f32,
        _ => return false,
    }
    let note = Note::from_raw(old.start_tick as f32, key, gate, velocity, old.channel);
    root.editor
        .editor_state
        .data
        .update_note(usize::from(track), index, note)
}

/// 空壳填格：钳制后暂存；必填全齐则物化。
fn fill_shell(root: &mut Root, id: u64, field: EventListDetailField, value: i32) -> bool {
    let Some(shell) = root.right_sidebar.event_list.shell_snapshot(id) else {
        return false;
    };
    let clamped = match field {
        EventListDetailField::Key => value.clamp(0, max_key(root)),
        EventListDetailField::Velocity => value.clamp(0, 127),
        EventListDetailField::Gate => value.clamp(1, i32::MAX),
        EventListDetailField::CcNumber => value.clamp(0, 127),
        EventListDetailField::CcValue => {
            let controller = shell.cc_number.unwrap_or(0).clamp(0, 127) as u8;
            let (lo, hi) = cc_value_range(controller);
            value.clamp(i32::from(lo), i32::from(hi))
        }
        EventListDetailField::BendValue => value.clamp(-8192, 8191),
    };
    if !root
        .right_sidebar
        .event_list
        .fill_shell_cell(id, field, clamped)
    {
        return false;
    }
    if let Some(fresh) = root.right_sidebar.event_list.shell_snapshot(id)
        && fresh.is_complete()
    {
        materialize_shell(root, &fresh);
    }
    true
}

/// 空壳物化：单步历史新建真实事件，成功才删壳（失败保留壳可继续改）。
fn materialize_shell(root: &mut Root, shell: &ShellRow) -> bool {
    let Some(kind) = shell.kind else {
        return false;
    };
    root.editor.push_history();
    let data = &mut root.editor.editor_state.data;
    let ok = match kind {
        EventListRowKind::Note => match (shell.key, shell.velocity, shell.gate) {
            (Some(key), Some(velocity), Some(gate)) => {
                let note = Note::from_raw(
                    shell.tick as f32,
                    key as u16,
                    gate as f32,
                    velocity as u8,
                    shell.channel,
                );
                data.insert_note(usize::from(shell.track), note)
            }
            _ => false,
        },
        EventListRowKind::Cc => match (shell.cc_number, shell.cc_value) {
            (Some(number), Some(value)) => data.apply_automation_edit(AutomationEdit::Add {
                track_idx: shell.track,
                target: AutomationTarget::CC {
                    controller: number.clamp(0, 127) as u8,
                },
                channel: shell.channel,
                tick: shell.tick,
                value: value as u16,
                shape: SegmentShape::Step,
            }),
            _ => false,
        },
        EventListRowKind::Bend => match shell.bend_value {
            Some(bend) => {
                let raw = (bend.clamp(-8192, 8191) + 8192) as u16;
                data.apply_automation_edit(AutomationEdit::Add {
                    track_idx: shell.track,
                    target: AutomationTarget::PitchBend,
                    channel: shell.channel,
                    tick: shell.tick,
                    value: raw,
                    shape: SegmentShape::Step,
                })
            }
            None => false,
        },
    };
    if !ok {
        data.discard_last_history();
        return false;
    }
    root.right_sidebar.event_list.remove_shell(shell.id);
    root.update_playback_notes();
    true
}
