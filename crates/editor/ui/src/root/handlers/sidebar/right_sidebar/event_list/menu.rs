//! 事件列表行右键菜单处理器：打开（选区同步 + 条目快照）/ 关闭 / 项分发。
//!
//! 剪切 / 复制 / 删除 / 批量编辑与钢琴卷帘右键菜单完全同一路径（编辑器选区 +
//! 系统剪贴板，跨视图互通）；唯一列表专属行为是粘贴锚点：右键行音符结束 tick
//! （非音符行右键回退演奏指示线），其余字段逐字段保留，不新造存储。

use lumino_message::context_menu::{item_disabled_hint, item_enabled, item_label};
use lumino_message::{
    ContextMenuAvailability, ContextMenuTarget, EventListInsertPosition, EventListNoteTarget,
    EventListRowAnchor, EventListRowKind, PianoRollContextMenuItem,
};
use lumino_ui_egui::chrome::{EventListMenuItemKind, EventListMenuItemModel};

use super::sync::refresh_event_list_selection_baseline;
use crate::message::EditorAction;
use crate::right_sidebar::RightSidebarPanel;
use crate::right_sidebar::event_list::{EventListModelInput, EventListScope};
use crate::root::Root;

/// 菜单条目集（与钢琴卷帘菜单共用同一来源枚举；顺序即绘制顺序）。
const MENU_ITEMS: &[(PianoRollContextMenuItem, EventListMenuItemKind)] = &[
    (PianoRollContextMenuItem::Cut, EventListMenuItemKind::Cut),
    (PianoRollContextMenuItem::Copy, EventListMenuItemKind::Copy),
    (
        PianoRollContextMenuItem::Paste,
        EventListMenuItemKind::Paste,
    ),
    (
        PianoRollContextMenuItem::Delete,
        EventListMenuItemKind::Delete,
    ),
    (
        PianoRollContextMenuItem::BatchEdit,
        EventListMenuItemKind::BatchEdit,
    ),
];

/// 打开菜单项模型：文案与可用性按打开时刻的编辑器选区快照（与卷帘菜单同判据）。
fn menu_item(
    item: PianoRollContextMenuItem,
    kind: EventListMenuItemKind,
    availability: ContextMenuAvailability,
) -> EventListMenuItemModel {
    let enabled = item_enabled(ContextMenuTarget::Notes, item, availability);
    EventListMenuItemModel {
        kind,
        label: item_label(item).to_string(),
        enabled,
        hint: if enabled {
            String::new()
        } else {
            item_disabled_hint(ContextMenuTarget::Notes, item, availability).to_string()
        },
        submenu: Vec::new(),
    }
}

/// 「插入」父项快照（子菜单入口）：恒启用（入口阶段无判据），子项为
/// 在前方 / 在后方插入。真实插入语义定版前点击只关菜单（见下方处理器）。
fn insert_menu_item() -> EventListMenuItemModel {
    let child = |kind: EventListMenuItemKind, label: String| EventListMenuItemModel {
        kind,
        label,
        enabled: true,
        hint: String::new(),
        submenu: Vec::new(),
    };
    EventListMenuItemModel {
        kind: EventListMenuItemKind::Insert,
        label: lumino_core::tr!("插入").to_string(),
        enabled: true,
        hint: String::new(),
        submenu: vec![
            child(
                EventListMenuItemKind::InsertBefore,
                lumino_core::tr!("在前方插入").to_string(),
            ),
            child(
                EventListMenuItemKind::InsertAfter,
                lumino_core::tr!("在后方插入").to_string(),
            ),
        ],
    }
}

/// 右键行打开菜单：先按右键行生效选区同步卷帘选区（复用列表选中变化路径，
/// 不跳转 / 不切轨），再快照条目集与粘贴锚点打开菜单。
pub(super) fn on_event_list_context_menu_opened(
    root: &mut Root,
    notes: &[EventListNoteTarget],
    row: lumino_message::EventListContextMenuRow,
    x: f32,
    y: f32,
) -> bool {
    let (note, anchor, shell) = (row.note, row.anchor, row.shell);
    if !notes.is_empty() {
        super::on_event_list_selection_changed(root, notes, false, false);
    }
    let availability = ContextMenuAvailability {
        has_note_selection: root.editor.has_selection(),
        has_knife_source: false,
        has_knife: false,
        // 与卷帘菜单同一判据：打开时探测一次系统剪贴板（快照随条目一起冻结）
        has_pasteable_notes: root.editor.has_pasteable_note_clipboard(),
    };
    let mut items: Vec<EventListMenuItemModel> = MENU_ITEMS
        .iter()
        .map(|&(item, kind)| menu_item(item, kind, availability))
        .collect();
    // 「插入」父项固定在删除与批量编辑之间（批量编辑仍居末，作对话框入口）。
    let batch_pos = items
        .iter()
        .position(|item| item.kind == EventListMenuItemKind::BatchEdit)
        .unwrap_or(items.len());
    items.insert(batch_pos, insert_menu_item());
    // 空壳行右键：删除项改为丢弃空壳（无选区也可点），其余项口径不变。
    if shell.is_some() {
        for item in items.iter_mut() {
            if item.kind == EventListMenuItemKind::Delete {
                item.enabled = true;
                item.hint = String::new();
            }
        }
    }
    // 粘贴锚点 = 右键行音符结束 tick（全局位置）；非音符行回退演奏指示线。
    let anchor_tick = note.map(|n| n.end_tick);
    root.right_sidebar
        .event_list
        .open_context_menu(x, y, anchor_tick, anchor, shell, items);
    true
}

/// 关闭菜单（点击空白 / Esc；项点击在分发前亦先关菜单）。
pub(super) fn on_event_list_context_menu_closed(root: &mut Root) -> bool {
    root.right_sidebar.event_list.close_context_menu();
    true
}

/// 菜单项分发：与钢琴卷帘菜单 `handle_menu_basic` 同一路径，粘贴换显式锚点。
pub(super) fn on_event_list_context_menu_item_clicked(
    root: &mut Root,
    item: PianoRollContextMenuItem,
) -> bool {
    let menu = root.right_sidebar.event_list.close_context_menu();
    // 空壳行删除 = 丢弃空壳（不触碰文档与编辑器选区）。
    if item == PianoRollContextMenuItem::Delete
        && let Some(shell_id) = menu.as_ref().and_then(|state| state.shell)
    {
        root.right_sidebar.event_list.remove_shell(shell_id);
        refresh_event_list_selection_baseline(root);
        return true;
    }
    match item {
        PianoRollContextMenuItem::Cut => {
            let _ = root.handle_editor_action(EditorAction::Cut);
            refresh_event_list_selection_baseline(root);
        }
        PianoRollContextMenuItem::Copy => {
            let _ = root.handle_editor_action(EditorAction::Copy);
        }
        PianoRollContextMenuItem::Paste => {
            let anchor = menu.and_then(|state| state.anchor_tick);
            let pasted = root
                .editor
                .paste_notes_from_clipboard_at(anchor.map(|tick| tick as f32));
            if pasted && root.editor.notes_changed() {
                root.update_playback_notes();
                root.editor.clear_notes_changed();
            }
            refresh_event_list_selection_baseline(root);
        }
        PianoRollContextMenuItem::Delete => {
            let _ = root.handle_editor_action(EditorAction::DeletePressed);
            refresh_event_list_selection_baseline(root);
        }
        PianoRollContextMenuItem::BatchEdit => {
            crate::event::emit(crate::event::Event::Window(
                crate::event::window::Event::open_batch_edit_dialog(),
            ));
        }
        _ => {}
    }
    true
}

/// 「插入」子菜单项点击：在右键行快照锚点处建未定型空壳（同 tick 同轨、
/// 前方偏置 -1 / 后方 +1）；只写会话壳表，不触碰文档与选区。用户随后单击
/// 类型格定型、双击详情格填值，填满才物化（见 edit 子模块）。
pub(super) fn on_event_list_context_menu_insert_clicked(
    root: &mut Root,
    position: EventListInsertPosition,
) -> bool {
    let menu = root.right_sidebar.event_list.close_context_menu();
    if let Some(anchor) = menu.as_ref().and_then(|state| state.anchor) {
        let bias = match position {
            EventListInsertPosition::Before => -1,
            EventListInsertPosition::After => 1,
        };
        let fallback = u16::try_from(root.editor.current_track()).unwrap_or(0);
        root.right_sidebar
            .event_list
            .create_shell(&anchor, bias, None, fallback);
    }
    true
}

/// 钢琴卷帘菜单「在演奏指示线处插入 CC 事件」：在当前轨、演奏指示线吸附位
/// 建已定型 CC 空壳（同「插入」语义：只写会话壳表，填满 CC 号+值才物化），
/// 并切换到事件列表面板、保证壳在作用域内可见、跳页显露该行由用户填写。
/// 通道取 0 与力度面板新建 CC 点同一口径（lane 通道在建 lane 时定型）。
pub(super) fn insert_cc_shell_at_playhead(root: &mut Root) -> bool {
    let track = root.editor.current_track();
    let Some(track_u16) = u16::try_from(track).ok() else {
        return true;
    };
    let tick = root
        .editor
        .editor_state
        .view
        .snap_tick(root.editor.playback_position.max(0.0))
        .max(0.0) as u32;
    let anchor = EventListRowAnchor {
        tick,
        track: Some(track_u16),
        channel: 0,
        // 自动化 rank，与查询层 type_rank 同口径（空壳同 tick 排序位置）。
        kind_rank: 1,
        secondary: 0,
        duration: 0,
    };
    let shell_id = root.right_sidebar.event_list.create_shell(
        &anchor,
        0,
        Some(EventListRowKind::Cc),
        track_u16,
    );
    ensure_event_list_shows_track(root, track);
    root.cancel_i2m_conversion();
    root.right_sidebar
        .switch_panel(RightSidebarPanel::EventList);
    reveal_shell(root, shell_id);
    tracing::debug!("Root: 卷帘在演奏指示线 {tick} 插入 CC 空壳 {shell_id} 并转入事件列表");
    true
}

/// 保证新壳轨在事件列表当前作用域内可见：全局 / 自动跟随当前轨 / 已停在
/// 本轨 / 指挥轨作用域且本轨即指挥轨时不打扰；其余（指挥轨作用域看普通轨、
/// 单轨停在别轨）按手动接管口径切到本轨并清跨轨待恢复项。
fn ensure_event_list_shows_track(root: &mut Root, track: usize) {
    let event_list = &root.right_sidebar.event_list;
    let shows = if event_list.auto_follow_current_track() {
        root.editor.current_track() == track
    } else {
        match event_list.scope() {
            EventListScope::Global => true,
            EventListScope::Conductor => root
                .sidebar
                .tracks
                .iter()
                .find(|info| info.is_conductor)
                .is_some_and(|info| info.id == track),
            EventListScope::Track(other) => other == track,
        }
    };
    if !shows {
        root.right_sidebar
            .event_list
            .set_scope(EventListScope::Track(track));
        let sync = &mut root.state.event_list_selection_sync;
        sync.auto_global_active = false;
        sync.saved_scope = None;
    }
}

/// 把事件列表定位到新空壳所在页并请求滚动显露该行（总序行秩定位，
/// 不逐页归并；见模型层 `page_and_row_of_shell`）。
fn reveal_shell(root: &mut Root, shell_id: u64) {
    let Some(shell) = root.right_sidebar.event_list.shell_snapshot(shell_id) else {
        return;
    };
    let input = EventListModelInput {
        data: &root.editor.editor_state.data,
        tracks: root.sidebar.tracks.as_slice(),
        tracks_revision: root.sidebar.tracks.revision(),
        language: root.settings.display.language,
        ppq: root.editor.editor_state.view.ppq,
        max_key: root
            .editor
            .editor_state
            .view
            .visible_key_count
            .saturating_sub(1),
        current_track: root.editor.current_track(),
        selected_notes: None,
        selection_epoch: 0,
        reveal_row: None,
    };
    if let Some((page, row)) = root
        .right_sidebar
        .event_list
        .page_and_row_of_shell(input, &shell)
    {
        root.right_sidebar.event_list.set_page(page);
        root.right_sidebar.event_list.set_reveal_row(Some(row));
    }
}
