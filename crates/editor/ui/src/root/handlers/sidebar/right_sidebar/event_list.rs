//! 右侧栏事件列表面板动作处理器
//!
//! 负责面板互斥切换、作用范围/筛选/翻页状态更新，以及列表行点击后的跳转：
//! 切到目标文档音轨、按值选中目标音符、定位播放头并把目标 tick 滚动到视口中心；
//! 拖动框选行时只同步当前轨音符到卷帘选区，绝不触发切轨。

use lumino_message::{
    EventListFilterField as MessageFilterField, EventListNoteTarget, EventListScopeTarget,
};
use lumino_midi_model::NoteEvent;
use lumino_ui_core::constants::editor::zoom::{MAX_ZOOM_X, MAX_ZOOM_Y, MIN_ZOOM_X, MIN_ZOOM_Y};

use crate::right_sidebar::event_list::{EventListFilterField as StateFilterField, EventListScope};
use crate::root::Root;
use crate::state::root_state::EventListDragViewBaseline;

mod edit;
mod menu;
mod sync;

use sync::refresh_event_list_selection_baseline;

/// 右键菜单打开（实现见 [`menu`] 子模块）。
pub(super) fn on_event_list_context_menu_opened(
    root: &mut Root,
    notes: &[EventListNoteTarget],
    row: lumino_message::EventListContextMenuRow,
    x: f32,
    y: f32,
) -> bool {
    menu::on_event_list_context_menu_opened(root, notes, row, x, y)
}

/// 右键菜单关闭（实现见 [`menu`] 子模块）。
pub(super) fn on_event_list_context_menu_closed(root: &mut Root) -> bool {
    menu::on_event_list_context_menu_closed(root)
}

/// 右键菜单项点击（实现见 [`menu`] 子模块）。
pub(super) fn on_event_list_context_menu_item_clicked(
    root: &mut Root,
    item: lumino_message::PianoRollContextMenuItem,
) -> bool {
    menu::on_event_list_context_menu_item_clicked(root, item)
}

/// 右键菜单「插入」子菜单项点击（实现见 [`menu`] 子模块；在锚点建空壳）。
pub(super) fn on_event_list_context_menu_insert_clicked(
    root: &mut Root,
    position: lumino_message::EventListInsertPosition,
) -> bool {
    menu::on_event_list_context_menu_insert_clicked(root, position)
}

/// 钢琴卷帘菜单「在演奏指示线处插入 CC」（实现见 [`menu`] 子模块：
/// 当前轨建已定型 CC 空壳并转入事件列表显露，用户填满后物化）。
pub(super) fn on_piano_roll_insert_cc_at_playhead(root: &mut Root) -> bool {
    menu::insert_cc_shell_at_playhead(root)
}

/// 单击类型格改型（实现见 [`edit`] 子模块）。
pub(super) fn on_event_list_row_type_changed(
    root: &mut Root,
    target: lumino_message::EventListRowTarget,
    anchor: lumino_message::EventListRowAnchor,
    to: lumino_message::EventListRowKind,
) -> bool {
    edit::on_row_type_changed(root, target, anchor, to)
}

/// 详情格编辑提交（实现见 [`edit`] 子模块）。
pub(super) fn on_event_list_detail_cell_edited(
    root: &mut Root,
    target: lumino_message::EventListRowTarget,
    field: lumino_message::EventListDetailField,
    value: i32,
) -> bool {
    edit::on_detail_cell_edited(root, target, field, value)
}

/// 自动适配视图时内容区四周保留的最小边距（像素）。
const FIT_PADDING_PX: f32 = 16.0;
/// 判断音符是否完全在画面内时的容差（像素）。
const FIT_EPSILON: f32 = 0.5;

/// 选中音符包围盒（文档坐标，`max_tick` 为开区间 `end_tick`）。
#[derive(Debug, Clone, Copy)]
struct NoteBounds {
    min_tick: f32,
    max_tick: f32,
    max_key: u16,
    min_key: u16,
}

impl NoteBounds {
    /// 从单个音符构造包围盒。
    fn from_note(note: &NoteEvent) -> Self {
        Self {
            min_tick: note.start_tick as f32,
            max_tick: note.end_tick as f32,
            max_key: note.key as u16,
            min_key: note.key as u16,
        }
    }

    /// 合并另一个音符到包围盒。
    fn include(&mut self, note: &NoteEvent) {
        self.min_tick = self.min_tick.min(note.start_tick as f32);
        self.max_tick = self.max_tick.max(note.end_tick as f32);
        self.max_key = self.max_key.max(note.key as u16);
        self.min_key = self.min_key.min(note.key as u16);
    }
}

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
///
/// 用户手动切换即接管作用域：取消跨轨自动切换的待恢复项（auto_global 与
/// saved_scope 清零），之后选区清空不再把作用域拉回。
pub(super) fn on_event_list_scope_changed(root: &mut Root, target: EventListScopeTarget) -> bool {
    let scope = match target {
        EventListScopeTarget::Global => EventListScope::Global,
        EventListScopeTarget::Conductor => EventListScope::Conductor,
        EventListScopeTarget::Track(track_id) => EventListScope::Track(track_id as usize),
    };
    root.right_sidebar.event_list.set_scope(scope);
    let sync = &mut root.state.event_list_selection_sync;
    sync.auto_global_active = false;
    sync.saved_scope = None;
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
    // 单点跳转也改变了卷帘选区：刷新同步基线，避免检测器把它误判为外部变化
    // 而触发作用域跳转 / 代次递增（列表自身操作不推进 epoch）。
    refresh_event_list_selection_baseline(root);
    true
}

/// 事件列表行选中变化（拖动框选）：只把选中行中的**当前轨**音符同步为卷帘多选。
///
/// 除非单点行跳转，拖拽不得切换音轨；非当前轨音符与非音符行一律忽略。若选区中
/// 没有当前轨音符，保持卷帘选区不变（与单点非音符事件一致）。
///
/// 开启「批量选中自动缩放视图」且本次来自拖动框选时：
/// - 拖动开始记录当前缩放作为回缩基线；
/// - 选区扩大超出画面时按需缩小，选区缩小时回缩到基线缩放（不放大超过基线），
///   并把当前选区居中显示；单点仍走默认跳转，不触发自动适配。
pub(super) fn on_event_list_selection_changed(
    root: &mut Root,
    targets: &[EventListNoteTarget],
    from_drag: bool,
    drag_started: bool,
) -> bool {
    update_drag_view_baseline(root, from_drag, drag_started);
    let current_track = root.editor.current_track();
    let Some(current_track_u16) = u16::try_from(current_track).ok() else {
        return true;
    };
    let note_events: Vec<NoteEvent> = targets
        .iter()
        .filter(|target| target.track == Some(current_track_u16))
        .map(|target| target.note)
        .collect();
    if note_events.is_empty() {
        return true;
    }
    root.editor.selection_clear();
    let mut bounds: Option<NoteBounds> = None;
    for note_event in note_events {
        let indices = find_note_indices_by_value(root, note_event);
        if indices.is_empty() {
            continue;
        }
        let acc = bounds.get_or_insert_with(|| NoteBounds::from_note(&note_event));
        acc.include(&note_event);
        for index in indices {
            root.editor.selection_insert(index);
        }
    }
    tracing::debug!(
        "Root: 事件列表选区同步当前卷帘音轨 {current_track}，选中音符 {} 个",
        root.editor.selected_notes_count()
    );
    if from_drag
        && root.settings.editing.event_list_auto_fit_selection
        && let Some(bounds) = bounds
    {
        let baseline = match root.state.event_list_drag_view {
            Some(baseline) => baseline,
            None => capture_drag_view_baseline(root),
        };
        root.state.event_list_drag_view = Some(baseline);
        reveal_note_bounds(root, bounds, baseline);
    }
    // 列表拖拽改了卷帘选区：刷新同步基线（不触发作用域跃迁、不递增 epoch，
    // 否则拖拽中途切作用域会重置页键、打断正在进行的框选）。
    refresh_event_list_selection_baseline(root);
    true
}

/// 维护拖动框选的缩放基线：拖动开始捕获当前视口缩放，单击或关闭开关时清空。
fn update_drag_view_baseline(root: &mut Root, from_drag: bool, drag_started: bool) {
    if !root.settings.editing.event_list_auto_fit_selection {
        root.state.event_list_drag_view = None;
        return;
    }
    if drag_started {
        root.state.event_list_drag_view = Some(capture_drag_view_baseline(root));
    } else if !from_drag {
        root.state.event_list_drag_view = None;
    }
}

/// 捕获当前视口缩放作为回缩基线。
fn capture_drag_view_baseline(root: &Root) -> EventListDragViewBaseline {
    let view = &root.editor.editor_state.view;
    EventListDragViewBaseline {
        zoom_x: view.zoom_x,
        zoom_y: view.zoom_y,
    }
}

/// 按当前选区包围盒与拖拽基线缩放调整视口（扩大时缩小适配，缩小时回缩）。
///
/// 返回是否实际调整了视口。
fn reveal_note_bounds(
    root: &mut Root,
    bounds: NoteBounds,
    baseline: EventListDragViewBaseline,
) -> bool {
    if root.editor.editor_state.is_vertical_roll {
        fit_bounds_vertical(&mut root.editor, bounds, baseline)
    } else {
        fit_bounds_horizontal(&mut root.editor, bounds, baseline)
    }
}

/// 横向卷帘：把选中音符包围盒适配进内容区。
///
/// 目标缩放 `min(拖拽基线缩放, 适配缩放)`：选区扩大时缩小适配，选区缩小时回缩到
/// 基线缩放（不会放大超过拖拽前）；目标缩放变化或包围盒不可见时居中滚动。
fn fit_bounds_horizontal(
    editor: &mut crate::editor::Editor,
    bounds: NoteBounds,
    baseline: EventListDragViewBaseline,
) -> bool {
    let canvas_w = editor.editor_state.canvas.size_x;
    let canvas_h = editor.editor_state.canvas.size_y;
    let keyboard_w = editor.editor_state.view.keyboard_width;
    let ruler_h = editor.editor_state.view.ruler_height;
    let zoom_x = editor.editor_state.view.zoom_x;
    let zoom_y = editor.editor_state.view.zoom_y;
    let scroll_x = editor.editor_state.view.scroll_x;
    let scroll_y = editor.editor_state.view.scroll_y;
    let visible_key_count = editor.editor_state.view.visible_key_count;
    let viewport_w = (canvas_w - keyboard_w).max(0.0);
    let viewport_h = (canvas_h - ruler_h).max(0.0);
    if viewport_w <= 0.0 || viewport_h <= 0.0 || zoom_x <= 0.0 || zoom_y <= 0.0 {
        return false;
    }
    let max_key_index = visible_key_count.saturating_sub(1) as f32;
    let left = bounds.min_tick * zoom_x + keyboard_w - scroll_x;
    let right = bounds.max_tick * zoom_x + keyboard_w - scroll_x;
    let top = (max_key_index - bounds.max_key as f32) * zoom_y - scroll_y + ruler_h;
    let bottom = (max_key_index - bounds.min_key as f32 + 1.0) * zoom_y - scroll_y + ruler_h;
    let visible = left >= keyboard_w - FIT_EPSILON
        && right <= canvas_w + FIT_EPSILON
        && top >= ruler_h - FIT_EPSILON
        && bottom <= canvas_h + FIT_EPSILON;
    let padding = FIT_PADDING_PX.min(viewport_w / 4.0).min(viewport_h / 4.0);
    let avail_w = (viewport_w - 2.0 * padding).max(1.0);
    let avail_h = (viewport_h - 2.0 * padding).max(1.0);
    let tick_span = (bounds.max_tick - bounds.min_tick).max(1.0);
    let key_span = (bounds.max_key as f32 - bounds.min_key as f32 + 1.0).max(1.0);
    let fit_zoom_x = (avail_w / tick_span).clamp(MIN_ZOOM_X, MAX_ZOOM_X);
    let fit_zoom_y = (avail_h / key_span).clamp(MIN_ZOOM_Y, MAX_ZOOM_Y);
    let target_zoom_x = baseline.zoom_x.min(fit_zoom_x);
    let target_zoom_y = baseline.zoom_y.min(fit_zoom_y);
    let zoom_changed = (target_zoom_x - zoom_x).abs() > f32::EPSILON
        || (target_zoom_y - zoom_y).abs() > f32::EPSILON;
    if !zoom_changed && visible {
        return false;
    }
    if (target_zoom_x - zoom_x).abs() > f32::EPSILON {
        editor.set_zoom_x(target_zoom_x, 0.5);
    }
    if (target_zoom_y - zoom_y).abs() > f32::EPSILON {
        editor.set_zoom_y(target_zoom_y, 0.5);
    }
    let zoom_x = editor.editor_state.view.zoom_x;
    let zoom_y = editor.editor_state.view.zoom_y;
    let center_tick = (bounds.min_tick + bounds.max_tick) / 2.0;
    editor.set_scroll_x(
        center_tick * zoom_x - viewport_w / 2.0,
        keyboard_w,
        canvas_w,
        zoom_x,
    );
    let height = key_span * zoom_y;
    let scroll_y = (max_key_index - bounds.max_key as f32) * zoom_y - (viewport_h - height) / 2.0;
    editor.set_scroll_y(scroll_y);
    tracing::debug!(
        "Root: 事件列表批量选区适配横向视图 tick=[{}, {}] key=[{}, {}] zoom=({:.3}, {:.3}){}",
        bounds.min_tick,
        bounds.max_tick,
        bounds.min_key,
        bounds.max_key,
        zoom_x,
        zoom_y,
        if zoom_changed && !visible {
            "（缩放+居中）"
        } else if zoom_changed {
            "（回缩）"
        } else {
            "（居中）"
        }
    );
    true
}

/// 纵向卷帘：时间轴在 Y、音高轴在 X，按转置后的内容区适配并居中。
///
/// 与横向一致：目标缩放取 `min(拖拽基线缩放, 适配缩放)`，选区缩小时回缩。
fn fit_bounds_vertical(
    editor: &mut crate::editor::Editor,
    bounds: NoteBounds,
    baseline: EventListDragViewBaseline,
) -> bool {
    let canvas_w = editor.editor_state.canvas.size_x;
    let canvas_h = editor.editor_state.canvas.size_y;
    let keyboard_h = editor.editor_state.view.keyboard_width;
    let zoom_x = editor.editor_state.view.zoom_x;
    let zoom_y = editor.editor_state.view.zoom_y;
    let scroll_x = editor.editor_state.view.scroll_x;
    let scroll_y = editor.editor_state.view.scroll_y;
    let grid_bottom = (canvas_h - keyboard_h).max(0.0);
    let viewport_w = canvas_w.max(0.0);
    let viewport_h = grid_bottom;
    if viewport_w <= 0.0 || viewport_h <= 0.0 || zoom_x <= 0.0 || zoom_y <= 0.0 {
        return false;
    }
    let y_top = grid_bottom - bounds.max_tick * zoom_x + scroll_x;
    let y_bottom = grid_bottom - bounds.min_tick * zoom_x + scroll_x;
    let x_left = bounds.min_key as f32 * zoom_y - scroll_y;
    let x_right = (bounds.max_key as f32 + 1.0) * zoom_y - scroll_y;
    let visible = x_left >= -FIT_EPSILON
        && x_right <= viewport_w + FIT_EPSILON
        && y_top >= -FIT_EPSILON
        && y_bottom <= viewport_h + FIT_EPSILON;
    let padding = FIT_PADDING_PX.min(viewport_w / 4.0).min(viewport_h / 4.0);
    let avail_w = (viewport_w - 2.0 * padding).max(1.0);
    let avail_h = (viewport_h - 2.0 * padding).max(1.0);
    let tick_span = (bounds.max_tick - bounds.min_tick).max(1.0);
    let key_span = (bounds.max_key as f32 - bounds.min_key as f32 + 1.0).max(1.0);
    let fit_zoom_x = (avail_h / tick_span).clamp(MIN_ZOOM_X, MAX_ZOOM_X);
    let fit_zoom_y = (avail_w / key_span).clamp(MIN_ZOOM_Y, MAX_ZOOM_Y);
    let target_zoom_x = baseline.zoom_x.min(fit_zoom_x);
    let target_zoom_y = baseline.zoom_y.min(fit_zoom_y);
    let zoom_changed = (target_zoom_x - zoom_x).abs() > f32::EPSILON
        || (target_zoom_y - zoom_y).abs() > f32::EPSILON;
    if !zoom_changed && visible {
        return false;
    }
    if (target_zoom_x - zoom_x).abs() > f32::EPSILON {
        editor.set_vertical_time_zoom(target_zoom_x, 0.5);
    }
    if (target_zoom_y - zoom_y).abs() > f32::EPSILON {
        editor.set_vertical_keyboard_zoom(target_zoom_y, 0.5);
    }
    let zoom_x = editor.editor_state.view.zoom_x;
    let zoom_y = editor.editor_state.view.zoom_y;
    let center_tick = (bounds.min_tick + bounds.max_tick) / 2.0;
    editor.set_vertical_time_scroll(center_tick * zoom_x - grid_bottom / 2.0);
    let center_key = (bounds.min_key as f32 + bounds.max_key as f32 + 1.0) / 2.0;
    editor.set_vertical_keyboard_scroll(center_key * zoom_y - viewport_w / 2.0);
    tracing::debug!(
        "Root: 事件列表批量选区适配纵向视图 tick=[{}, {}] key=[{}, {}] zoom=({:.3}, {:.3}){}",
        bounds.min_tick,
        bounds.max_tick,
        bounds.min_key,
        bounds.max_key,
        zoom_x,
        zoom_y,
        if zoom_changed && !visible {
            "（缩放+居中）"
        } else if zoom_changed {
            "（回缩）"
        } else {
            "（居中）"
        }
    );
    true
}

/// 按值定位当前轨音符并替换选中集合（取首个匹配，保持单行点击语义）。
fn select_note_by_value(root: &mut Root, note_event: NoteEvent) {
    let found = find_note_indices_by_value(root, note_event)
        .into_iter()
        .next();
    root.editor.selection_clear();
    if let Some(index) = found {
        root.editor.selection_insert(index);
    }
}

/// 在当前轨同 tick 窗口内按值查找全部匹配下标（避免全量扫描）。
fn find_note_indices_by_value(root: &Root, note_event: NoteEvent) -> Vec<usize> {
    let notes = root.editor.editor_state.data.current_track_notes();
    let (lo, hi) = notes.window_range(
        note_event.start_tick,
        note_event.start_tick.saturating_add(1),
        0,
    );
    notes
        .iter_window(lo, hi)
        .filter_map(|(index, event)| (*event == note_event).then_some(index))
        .collect()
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
