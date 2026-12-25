//! 事件列表选区相关逻辑：行选中标记 overlay、右键菜单 overlay、按归并总序
//! 定位行秩与作用域选项缓存。
//!
//! overlay 只在行标记 / 代次 / 显露行变化时克隆缓存页模型并回写缓存，
//! 标记不变时零成本返回同一 `Arc`（卷帘框选拖拽逐帧调用的热路径）；
//! 行秩定位按总序逐源 O(log n) 计数、与目标位置无关，超大工程下禁止
//! 「逐页归并数行」的线性扫描。

use std::collections::HashSet;
use std::sync::Arc;

use lumino_core::i18n::Language;
use lumino_midi_model::NoteEvent;
use lumino_ui_egui::chrome::{
    EventListPanelModel, EventListRowModel, EventListScopeChoiceModel, EventListSelectionNote,
};

use super::super::query::{QuerySpec, SourceRef, build_sources};
use super::super::state::{EventListCacheKey, EventListState, ScopeChoicesKey};
use super::super::{EVENT_PAGE_SIZE, ShellRow};
use super::{build_scope_choices, conductor_track_id};
use crate::right_sidebar::event_list::EventListModelInput;

/// 选区标记 overlay：缓存页按页内容键命中，但行 `selected` 标记、代次与
/// 显露行随卷帘选区变化（不进缓存键，避免框选拖拽每帧重建归并页）。
/// 标记已一致时 O(页行数) 校验后原样返回 Arc；不一致才克隆模型、
/// 重算标记并回写缓存（`scope_choices` 为 `Arc`，克隆只付行克隆成本）。
pub(super) fn apply_selection_overlay(
    state: &EventListState,
    cached: Arc<EventListPanelModel>,
    cache_key: &EventListCacheKey,
    input: EventListModelInput<'_>,
) -> Arc<EventListPanelModel> {
    let want: Vec<bool> = cached
        .rows
        .iter()
        .map(|row| row_is_selected(row, input.selected_notes))
        .collect();
    let rows_match = cached
        .rows
        .iter()
        .zip(&want)
        .all(|(row, &flag)| row.selected == flag);
    if rows_match
        && cached.selection_epoch == input.selection_epoch
        && cached.reveal_row == input.reveal_row
    {
        return cached;
    }
    let mut model = (*cached).clone();
    for (row, &flag) in model.rows.iter_mut().zip(&want) {
        row.selected = flag;
    }
    model.selection_epoch = input.selection_epoch;
    model.reveal_row = input.reveal_row;
    let model = Arc::new(model);
    let page = state.page();
    let cursors = state
        .cache_borrow()
        .pages
        .get(&page)
        .map(|entry| entry.next_cursors.clone());
    if let Some(cursors) = cursors {
        state.store_cached_page(cache_key, page, &model, cursors);
    }
    model
}

/// 右键菜单 overlay：菜单开闭不进页缓存键（避免开菜单使整页缓存失效），
/// 模型装配后按需叠加；状态一致时原样返回同一 `Arc`（菜单关闭的常态零成本），
/// 不一致才克隆一次。
pub(super) fn apply_context_menu(
    state: &EventListState,
    model: Arc<EventListPanelModel>,
) -> Arc<EventListPanelModel> {
    let menu = state.context_menu_model();
    if model.context_menu == menu {
        return model;
    }
    let mut model = (*model).clone();
    model.context_menu = menu;
    Arc::new(model)
}

/// 定位指定音符在当前（解析后）作用域 + 过滤下的行位置：返回 `(页号, 页内行号)`。
///
/// 卷帘选区同步跳转用：避免「从第一页逐页归并数过去」在超大工程下全量扫描。
/// 音符类未勾选或音符不在当前作用域内（过滤 / 跨轨）时返回 `None`。
pub(super) fn page_and_row_of_note(
    state: &EventListState,
    input: EventListModelInput<'_>,
    track: u16,
    target: NoteEvent,
) -> Option<(usize, usize)> {
    let filter = state.filter();
    if !filter.notes {
        return None;
    }
    let document_key = input
        .data
        .document
        .as_ref()
        .map(|document| document as *const _ as usize);
    let scope = state.resolve_scope(&input);
    let spec = QuerySpec {
        scope,
        filter,
        conductor_track: conductor_track_id(input.tracks),
    };
    let aux = state.prepare_aux(&input, spec, document_key);
    let document = input.data.document.as_ref()?;
    let sources = build_sources(input.data, Some(document), spec, aux);
    let rank = note_rank(&sources, track, target)?;
    Some((rank / EVENT_PAGE_SIZE, rank % EVENT_PAGE_SIZE))
}

/// 定位指定空壳在当前作用域 + 过滤下的行位置：返回 `(页号, 页内行号)`。
///
/// 钢琴卷帘「在演奏指示线处插入 CC」建壳后跳页显露用（插入点 tick 可能
/// 在当前页之外）。空壳不受筛选类别影响、只看作用域（见 `shell` 模块），
/// 故这里不查 `filter.notes` 之类的类别开关；全部筛选关闭时派生源不含
/// 空壳、返回 `None`（与面板实际显示一致，调用方不跳页）。
/// 仅支持自动化 rank(1) 空壳（本调用方恒然），其余 rank 返回 `None`。
pub(super) fn page_and_row_of_shell(
    state: &EventListState,
    input: EventListModelInput<'_>,
    shell: &ShellRow,
) -> Option<(usize, usize)> {
    if shell.kind_rank != 1 {
        return None;
    }
    let document_key = input
        .data
        .document
        .as_ref()
        .map(|document| document as *const _ as usize);
    let scope = state.resolve_scope(&input);
    let spec = QuerySpec {
        scope,
        filter: state.filter(),
        conductor_track: conductor_track_id(input.tracks),
    };
    let aux = state.prepare_aux(&input, spec, document_key);
    let document = input.data.document.as_ref()?;
    let sources = build_sources(input.data, Some(document), spec, aux);
    let rank = shell_rank(&sources, shell)?;
    Some((rank / EVENT_PAGE_SIZE, rank % EVENT_PAGE_SIZE))
}

/// 自动化 rank(1) 空壳在归并总序中的行秩（其前面的行数），逐源 O(log n) 计数。
///
/// 总序键为 `(tick, type_rank, secondary, duration, track, bias, source_index, cursor)`，
/// 空壳合成源恒置末位（源序号最大）。按源计数口径：
/// - 音符源 rank 0 < 1：同 tick 全部在壳前，只数 `tick <= 壳.tick`；
/// - 自动化 lane：`tick` 更小的全数；同 tick 按 `(值, 轨)` 与壳 `(0, 壳轨)` 比，
///   值 0 且轨不大于壳轨者排在壳前（同键时自动化源序号小于空壳源）；
/// - PC / 文本 / 速度 / 拍号 / 调号 / 标记 rank 均 > 1：只数 `tick` 更小的；
/// - 空壳源：与壳全键（含偏置与创建序 `seq`）比较。
fn shell_rank(sources: &[SourceRef<'_>], shell: &ShellRow) -> Option<usize> {
    let tick = shell.tick;
    let mut rank = 0usize;
    let mut found = false;
    for source in sources {
        match source {
            SourceRef::Notes { list, .. } => {
                // window_range 返回 (首个 >=start 的下标, 首个 >=end 的下标)，
                // 「tick <= 壳.tick 的音符数」是后者（.0 恒为 partition(0)=0）。
                rank += list.window_range(0, tick.saturating_add(1), 0).1;
            }
            SourceRef::Automation { lane } => {
                rank += lane.events.partition_point(|event| event.tick < tick);
                if lane.track <= shell.track {
                    rank += lane
                        .events
                        .iter()
                        .filter(|event| event.tick == tick && event.value == 0)
                        .count();
                }
            }
            SourceRef::ProgramChange { rows } => {
                rank += rows.partition_point(|row| row.tick < tick);
            }
            SourceRef::LyricsAll { items } | SourceRef::Markers { items } => {
                rank += items.partition_point(|item| item.0 < tick);
            }
            SourceRef::LyricsTrack { items, indices }
            | SourceRef::MarkersTrack { items, indices } => {
                rank += indices.partition_point(|&index| items[index].0 < tick);
            }
            SourceRef::TextEventsAll { items } => {
                rank += items.partition_point(|item| item.0 < tick);
            }
            SourceRef::TextEventsTrack { items, indices } => {
                rank += indices.partition_point(|&index| items[index].0 < tick);
            }
            SourceRef::Tempo { items, .. } => {
                rank += items.partition_point(|item| item.0 < tick);
            }
            SourceRef::TimeSignature { items, .. } => {
                rank += items.partition_point(|item| item.0 < tick);
            }
            SourceRef::KeySignature { items, .. } => {
                rank += items.partition_point(|item| item.0 < tick);
            }
            SourceRef::Shells { rows } => {
                let key = (
                    tick,
                    shell.kind_rank,
                    shell.secondary,
                    shell.duration,
                    shell.track,
                    shell.bias,
                    shell.seq,
                );
                rank += rows.partition_point(|row| {
                    (
                        row.tick,
                        row.kind_rank,
                        row.secondary,
                        row.duration,
                        row.track,
                        row.bias,
                        row.seq,
                    ) < key
                });
                if rows.iter().any(|row| row.id == shell.id) {
                    found = true;
                }
            }
        }
    }
    found.then_some(rank)
}

/// 目标音符在归并总序中的行秩（其前面的行数）。
///
/// 总序键为 `(tick, type_rank, secondary, duration, track, bias, source_index, cursor)`，
/// 且每个源内部已按该键排序（归并前提），故逐源独立计数可求和：
/// - 目标轨自己的音符源：列表内同 tick 窗口中首个全等音符的绝对下标（游标序即键序）；
/// - 其他轨音符源：更小 tick 全部 + 同 tick 中 `(key, duration, track)` 更小的；
/// - 其余类型源 `type_rank` 均大于音符的 0，同 tick 之行全在其后，只数 tick 更小的。
///
/// 每源计数走 `partition_point` / `window_range` 的 O(log n) 路径，总成本
/// O(源数 · log n)，与目标行位置无关（超大工程下禁止逐页归并数行）。
pub(super) fn note_rank(sources: &[SourceRef<'_>], track: u16, target: NoteEvent) -> Option<usize> {
    let tick = target.start_tick;
    let mut rank = 0usize;
    let mut found = false;
    for source in sources {
        match source {
            SourceRef::Notes {
                list,
                track: src_track,
            } => {
                let same_tick = list.window_range(tick, tick.saturating_add(1), 0);
                if *src_track == Some(track) {
                    let mut hit = None;
                    for (index, event) in list.iter_window(same_tick.0, same_tick.1) {
                        if *event == target {
                            hit = Some(index);
                            break;
                        }
                    }
                    rank += hit?;
                    found = true;
                } else {
                    // 更小 tick 的全部音符数 = 首个 >=tick 的下标（.1）；
                    // 此前误取 .0（恒为 partition(0)=0），全局作用域下跨轨
                    // 行秩少算别轨在先音符，跳页定位偏前。
                    rank += list.window_range(0, tick, 0).1;
                    let target_key = (
                        target.key,
                        target.end_tick.saturating_sub(target.start_tick),
                        Some(track),
                    );
                    for (_, event) in list.iter_window(same_tick.0, same_tick.1) {
                        let key = (
                            event.key,
                            event.end_tick.saturating_sub(event.start_tick),
                            *src_track,
                        );
                        if key < target_key {
                            rank += 1;
                        }
                    }
                }
            }
            SourceRef::Automation { lane } => {
                rank += lane.events.partition_point(|event| event.tick < tick);
            }
            SourceRef::ProgramChange { rows } => {
                rank += rows.partition_point(|row| row.tick < tick);
            }
            SourceRef::LyricsAll { items } | SourceRef::Markers { items } => {
                rank += items.partition_point(|item| item.0 < tick);
            }
            SourceRef::LyricsTrack { items, indices }
            | SourceRef::MarkersTrack { items, indices } => {
                rank += indices.partition_point(|&item_index| items[item_index].0 < tick);
            }
            SourceRef::TextEventsAll { items } => {
                rank += items.partition_point(|item| item.0 < tick);
            }
            SourceRef::TextEventsTrack { items, indices } => {
                rank += indices.partition_point(|&item_index| items[item_index].0 < tick);
            }
            SourceRef::Tempo { items, .. } => {
                rank += items.partition_point(|item| item.0 < tick);
            }
            SourceRef::TimeSignature { items, .. } => {
                rank += items.partition_point(|item| item.0 < tick);
            }
            SourceRef::KeySignature { items, .. } => {
                rank += items.partition_point(|item| item.0 < tick);
            }
            SourceRef::Shells { rows } => {
                // 空壳与目标行同键比较：壳排序键为锚行键 + 前后偏置（seq 不入键，
                // 同键多壳按创建序在源内保序，计数仍正确）。
                let gate = target.end_tick.saturating_sub(target.start_tick);
                let target_key = (tick, 0u8, u32::from(target.key), gate, Some(track), 0i8);
                rank += rows.partition_point(|shell| {
                    (
                        shell.tick,
                        shell.kind_rank,
                        shell.secondary,
                        shell.duration,
                        Some(shell.track),
                        shell.bias,
                    ) < target_key
                });
            }
        }
    }
    found.then_some(rank)
}

/// 行是否被卷帘选区选中（快照集合按值匹配；非音符行恒 false）。
pub(super) fn row_is_selected(
    row: &EventListRowModel,
    selected_notes: Option<&HashSet<EventListSelectionNote>>,
) -> bool {
    let Some(set) = selected_notes else {
        return false;
    };
    let Some(note) = row.note else {
        return false;
    };
    set.contains(&EventListSelectionNote {
        track: row.track,
        note,
    })
}

/// 作用域选项取值（EVENTLIST-P1）：按 `(tracks_revision, language)` 命中
/// 单槽缓存时零构建复用同一 `Arc`；未命中才对全部音轨构建一次并存槽替换。
/// 页重建不再逐帧重算标签，流式编辑下的重建只付归并+当前页格式化成本。
pub(super) fn scope_choices(
    state: &EventListState,
    input: EventListModelInput<'_>,
) -> Arc<Vec<EventListScopeChoiceModel>> {
    let key = ScopeChoicesKey {
        tracks_revision: input.tracks_revision,
        language_en: matches!(input.language, Language::EnUs),
    };
    {
        let cache = state.scope_choices_cache_borrow();
        if let Some((cached_key, choices)) = cache.as_ref()
            && *cached_key == key
        {
            return Arc::clone(choices);
        }
    }
    let choices = Arc::new(build_scope_choices(input.tracks, input.language));
    *state.scope_choices_cache_borrow_mut() = Some((key, Arc::clone(&choices)));
    choices
}
