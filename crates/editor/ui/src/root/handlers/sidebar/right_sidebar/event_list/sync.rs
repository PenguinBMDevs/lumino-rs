//! 卷帘选区 → 事件列表同步检测器：指纹基线、快照刷新与作用域状态机。
//!
//! 每 tick 由 `AnimationTick` 调用 `Root::sync_event_list_selection_from_editor`；
//! 指纹取卷帘位图版本号等 O(1) 量（走带侧复用命中缓存身份），变化时才全量
//! 解析统一快照。列表自身的点击/拖拽在处理末尾刷新基线，不走本检测器。

use std::collections::{HashSet, hash_map::DefaultHasher};
use std::hash::{Hash, Hasher};

use lumino_midi_model::NoteEvent;
use lumino_ui_editor::EditView;

use crate::right_sidebar::event_list::{EventListModelInput, EventListScope};
use crate::root::Root;
use crate::state::root_state::EventListSelectionGroups;

/// 卷帘选区 → 事件列表同步检测（每 tick 由 `AnimationTick` 调用）。
///
/// 卷帘侧单选 / 框选 / 全选 / 删除 / 粘贴等一切改选区操作最终都汇入统一
/// 快照（`resolve_selection`）：指纹变化时刷新快照集合并递增代次（UI 侧据此
/// 丢弃列表临时区间、改信行标记）；音轨分组跃迁时额外执行作用域状态机
/// （单轨跳该轨、跨轨切全局待恢复、清空恢复）。同分组内的内容变化不触发
/// 作用域动作，用户在选区存续期手动切的作用域得以保留。
impl Root {
    pub(crate) fn sync_event_list_selection_from_editor(&mut self) {
        let fingerprint = editor_selection_fingerprint(self);
        match self.state.event_list_selection_sync.fingerprint {
            // 首次：只建基线（含快照），不跳作用域、不递增代次
            None => {
                refresh_event_list_selection_snapshot(self, false);
            }
            Some(base) if base == fingerprint => {}
            Some(_) => {
                let prev_groups = self.state.event_list_selection_sync.groups;
                let (groups, first) = refresh_event_list_selection_snapshot(self, true);
                if prev_groups != groups {
                    apply_selection_groups_transition(self, groups, first);
                }
            }
        }
    }
}

/// 卷帘统一选区的廉价指纹（每 tick 计算）：
/// 卷帘侧取位图版本号 + 计数 + 当前轨 + 数据代次（全 O(1)）；
/// 走带侧仅在快照解析可能采用它时（走带视图、或卷帘视图且卷帘选区为空的
/// 回退情形）纳入命中扁平缓存的 `Rc` 身份（键命中时零扫描、新扫描换新分配）。
fn editor_selection_fingerprint(root: &mut Root) -> u64 {
    let view = root.edit_view();
    let current_track = root.editor.current_track();
    let (track_notes_gen, document_key, roll_revision, roll_len, roll_empty) = {
        let editor = &root.editor;
        let data = &editor.editor_state.data;
        let selected = &editor.editor_state.interaction.selected_notes;
        (
            data.track_notes_gen,
            data.document
                .as_ref()
                .map(|document| document as *const _ as usize),
            selected.revision(),
            selected.len(),
            selected.is_empty(),
        )
    };
    let mut hasher = DefaultHasher::new();
    view.hash(&mut hasher);
    current_track.hash(&mut hasher);
    track_notes_gen.hash(&mut hasher);
    document_key.hash(&mut hasher);
    roll_revision.hash(&mut hasher);
    roll_len.hash(&mut hasher);
    let need_arrange = match view {
        EditView::Arrangement => true,
        EditView::PianoRoll => roll_empty,
    };
    if need_arrange {
        let flat = root.editor.arrangement_selected_notes();
        (std::rc::Rc::as_ptr(&flat) as *const u8 as usize).hash(&mut hasher);
        flat.len().hash(&mut hasher);
        // 持有守卫保证该分配在下帧比较前不被回收复用其地址
        root.state.event_list_selection_sync.arrange_flat = Some(flat);
    }
    hasher.finish()
}

/// 全量刷新同步状态：解析统一快照、重建命中集合、更新分组与指纹基线。
/// 返回 `(分组, 首选行候选音符)`，候选为总序最小的命中音符（显露定位用）。
fn refresh_event_list_selection_snapshot(
    root: &mut Root,
    external: bool,
) -> (EventListSelectionGroups, Option<(usize, NoteEvent)>) {
    let fingerprint = editor_selection_fingerprint(root);
    let snapshot = root.active_selection();
    let mut groups = EventListSelectionGroups::Empty;
    let mut notes: HashSet<lumino_ui_egui::chrome::EventListSelectionNote> = HashSet::new();
    let mut first: Option<(usize, NoteEvent)> = None;
    for (track, track_notes) in snapshot.tracks() {
        if track_notes.is_empty() {
            continue;
        }
        groups = match groups {
            EventListSelectionGroups::Empty => EventListSelectionGroups::Single(*track),
            _ => EventListSelectionGroups::Multi,
        };
        for note in track_notes {
            if let Ok(track_u16) = u16::try_from(*track) {
                notes.insert(lumino_ui_egui::chrome::EventListSelectionNote {
                    track: Some(track_u16),
                    note: lumino_ui_egui::chrome::EventListNoteRef {
                        start_tick: note.start_tick,
                        end_tick: note.end_tick,
                        key: note.key,
                        velocity: note.velocity,
                        release_velocity: note.release_velocity,
                        channel: note.channel,
                    },
                });
            }
            let is_better = match &first {
                None => true,
                Some((first_track, first_note)) => {
                    (
                        note.start_tick,
                        note.key,
                        note.end_tick.saturating_sub(note.start_tick),
                        *track,
                    ) < (
                        first_note.start_tick,
                        first_note.key,
                        first_note.end_tick.saturating_sub(first_note.start_tick),
                        *first_track,
                    )
                }
            };
            if is_better {
                first = Some((*track, *note));
            }
        }
    }
    let sync = &mut root.state.event_list_selection_sync;
    sync.fingerprint = Some(fingerprint);
    sync.snapshot = notes;
    sync.groups = groups;
    if external {
        sync.epoch = sync.epoch.wrapping_add(1);
    }
    (groups, first)
}

/// 列表自身操作（点击跳转 / 拖动框选）改选区之后的基线刷新：
/// 指纹无变化则跳过（零解析）；有变化只刷新快照不递增代次、不跳作用域。
pub(super) fn refresh_event_list_selection_baseline(root: &mut Root) {
    let fingerprint = editor_selection_fingerprint(root);
    if root.state.event_list_selection_sync.fingerprint != Some(fingerprint) {
        refresh_event_list_selection_snapshot(root, false);
    }
}

/// 选区音轨分组跃迁时的作用域状态机：
/// - `→ Single(t)`：事件列表不在该轨（卷帘下即当前轨）时切过去（已在跟随/该轨则不动，
///   只在随后定位页码），清掉跨轨待恢复；
/// - `→ Multi`：保存当前作用域并切全局（本就在显式全局则只记 episode 不保存）；
/// - `→ Empty`：取消选区后恢复保存的作用域（无保存则维持用户当前作用域）。
fn apply_selection_groups_transition(
    root: &mut Root,
    groups: EventListSelectionGroups,
    first: Option<(usize, NoteEvent)>,
) {
    match groups {
        EventListSelectionGroups::Empty => {
            let saved = {
                let sync = &mut root.state.event_list_selection_sync;
                if sync.auto_global_active {
                    sync.auto_global_active = false;
                    sync.saved_scope.take()
                } else {
                    None
                }
            };
            if let Some((scope, follow)) = saved {
                root.right_sidebar
                    .event_list
                    .set_scope_with_follow(scope, follow);
                tracing::debug!("Root: 卷帘选区清空，事件列表恢复到先前作用域 {scope:?}");
            }
        }
        EventListSelectionGroups::Single(track) => {
            {
                let sync = &mut root.state.event_list_selection_sync;
                sync.auto_global_active = false;
                sync.saved_scope = None;
            }
            jump_event_list_to_track(root, track);
            reveal_first_selected_note(root, first);
        }
        EventListSelectionGroups::Multi => {
            let event_list = &root.right_sidebar.event_list;
            let already_explicit_global = event_list.scope() == EventListScope::Global
                && !event_list.auto_follow_current_track();
            let need_switch = !already_explicit_global;
            {
                let sync = &mut root.state.event_list_selection_sync;
                if !sync.auto_global_active {
                    sync.auto_global_active = true;
                    sync.saved_scope = if already_explicit_global {
                        None
                    } else {
                        Some((event_list.scope(), event_list.auto_follow_current_track()))
                    };
                }
            }
            if need_switch {
                root.right_sidebar
                    .event_list
                    .set_scope_with_follow(EventListScope::Global, false);
            }
            tracing::debug!("Root: 卷帘跨轨选区，事件列表切换到全局作用域");
            reveal_first_selected_note(root, first);
        }
    }
}

/// 事件列表不在目标轨时切到该轨作用域（自动跟随当前轨且目标即当前轨、
/// 或已显式停在该轨时不打扰：不重置页号、不破坏用户的跟随开关）。
fn jump_event_list_to_track(root: &mut Root, track: usize) {
    let event_list = &root.right_sidebar.event_list;
    let already = if event_list.auto_follow_current_track() {
        root.editor.current_track() == track
    } else {
        event_list.scope() == EventListScope::Track(track)
    };
    if !already {
        root.right_sidebar
            .event_list
            .set_scope_with_follow(EventListScope::Track(track), false);
        tracing::debug!("Root: 卷帘选区同步，事件列表跳转到音轨 {track} 的列表");
    }
}

/// 把事件列表定位到首个选中音符所在页并请求滚动显露该行。
fn reveal_first_selected_note(root: &mut Root, first: Option<(usize, NoteEvent)>) {
    let Some((track, note)) = first else {
        return;
    };
    let Ok(track_u16) = u16::try_from(track) else {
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
        .page_and_row_of_note(input, track_u16, note)
    {
        root.right_sidebar.event_list.set_page(page);
        root.right_sidebar.event_list.set_reveal_row(Some(row));
    }
}
