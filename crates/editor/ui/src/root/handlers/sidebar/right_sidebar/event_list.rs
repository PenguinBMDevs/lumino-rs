//! 右侧栏事件列表面板动作处理器
//!
//! 负责面板互斥切换、作用范围/筛选/翻页状态更新，以及列表行点击后的跳转：
//! 切到目标文档音轨、按值选中目标音符、定位播放头并把目标 tick 滚动到视口中心。

use lumino_message::{EventListFilterField as MessageFilterField, EventListScopeTarget};
use lumino_midi_model::NoteEvent;

use crate::right_sidebar::event_list::{EventListFilterField as StateFilterField, EventListScope};
use crate::root::Root;

/// 事件列表按钮：互斥切换右侧栏面板（已在事件列表 → 收起；否则切到事件列表）。
pub(super) fn on_event_list_clicked(root: &mut Root) -> bool {
    use crate::right_sidebar::RightSidebarPanel;
    if root
        .right_sidebar
        .is_panel_active(RightSidebarPanel::EventList)
    {
        root.right_sidebar.panel_visible = false;
    } else {
        root.cancel_i2m_conversion();
        root.right_sidebar
            .switch_panel(RightSidebarPanel::EventList);
    }
    tracing::info!(
        "右侧栏事件列表按钮被点击，面板{}",
        if root.right_sidebar.panel_visible {
            "展开"
        } else {
            "收起"
        }
    );
    true
}

/// 切换事件列表作用范围：全局 / Conductor / 文档音轨索引。
pub(super) fn on_event_list_scope_changed(root: &mut Root, target: EventListScopeTarget) -> bool {
    let scope = match target {
        EventListScopeTarget::Global => EventListScope::Global,
        EventListScopeTarget::Conductor => EventListScope::Conductor,
        EventListScopeTarget::Track(track_id) => EventListScope::Track(track_id as usize),
    };
    root.right_sidebar.event_list.set_scope(scope);
    true
}

/// 切换事件列表筛选项。
pub(super) fn on_event_list_filter_changed(
    root: &mut Root,
    field: MessageFilterField,
    enabled: bool,
) -> bool {
    root.right_sidebar
        .event_list
        .set_filter_field(state_filter_field(field), enabled);
    true
}

/// 消息层筛选项 → 面板状态层筛选项。
fn state_filter_field(field: MessageFilterField) -> StateFilterField {
    match field {
        MessageFilterField::Notes => StateFilterField::Notes,
        MessageFilterField::Automation => StateFilterField::Automation,
        MessageFilterField::ProgramChange => StateFilterField::ProgramChange,
        MessageFilterField::Text => StateFilterField::Text,
        MessageFilterField::Tempo => StateFilterField::Tempo,
        MessageFilterField::TimeSignature => StateFilterField::TimeSignature,
        MessageFilterField::KeySignature => StateFilterField::KeySignature,
        MessageFilterField::Markers => StateFilterField::Markers,
    }
}

/// 事件列表翻页（增量页数，由状态层负责边界钳制）。
pub(super) fn on_event_list_page_moved(root: &mut Root, delta: i32) -> bool {
    root.right_sidebar.event_list.move_page(delta);
    true
}

/// 点击事件列表行：切轨、按值选中音符、定位播放头并居中滚动视口。
pub(super) fn on_event_list_jump(
    root: &mut Root,
    tick: u32,
    track: Option<u16>,
    note: Option<NoteEvent>,
) -> bool {
    if let Some(track_id) = track {
        let target_track = track_id as usize;
        if root.editor.current_track() != target_track {
            root.set_current_track(target_track, false);
        }
    }

    // 只有确实落在目标轨上才按值选中音符（切轨可能因异步提交被拒）。
    let on_target_track = match track {
        Some(track_id) => root.editor.current_track() == track_id as usize,
        None => true,
    };
    if on_target_track && let Some(note_event) = note {
        select_note_by_value(root, note_event);
    }

    crate::root::handlers::toolbar::ToolbarHandler::do_seek(root, tick as f32);
    center_tick_in_viewport(root, tick);
    tracing::debug!("Root: 事件列表跳转到 tick {tick}");
    true
}

/// 按值定位当前轨音符并替换选中集合（同 tick 窗口内按值匹配，避免全量扫描）。
fn select_note_by_value(root: &mut Root, note_event: NoteEvent) {
    let found = {
        let notes = root.editor.editor_state.data.current_track_notes();
        let (lo, hi) = notes.window_range(
            note_event.start_tick,
            note_event.start_tick.saturating_add(1),
            0,
        );
        let mut found = None;
        for (index, event) in notes.iter_window(lo, hi) {
            if *event == note_event {
                found = Some(index);
                break;
            }
        }
        found
    };
    root.editor.selection_clear();
    if let Some(index) = found {
        root.editor.selection_insert(index);
    }
}

/// 把目标 tick 滚动到视口中心（纵向卷帘按转置后的时间轴处理）。
fn center_tick_in_viewport(root: &mut Root, tick: u32) {
    let zoom_x = root.editor.editor_state.view.zoom_x;
    let keyboard_width = root.editor.editor_state.view.keyboard_width;
    if root.editor.editor_state.is_vertical_roll {
        let canvas_height = root.editor.editor_state.canvas.size_y;
        let grid_height = (canvas_height - keyboard_width).max(0.0);
        let target = tick as f32 * zoom_x - grid_height + canvas_height * 0.5;
        let max_scroll =
            (root.editor.editor_state.view.total_ticks as f32 * zoom_x - grid_height).max(0.0);
        root.editor
            .set_vertical_time_scroll(target.clamp(0.0, max_scroll));
    } else {
        let canvas_width = root.editor.editor_state.canvas.size_x;
        let target = tick as f32 * zoom_x + keyboard_width - canvas_width * 0.5;
        root.editor
            .set_scroll_x(target, keyboard_width, canvas_width, zoom_x);
    }
}

#[cfg(test)]
mod tests;
