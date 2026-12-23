//! 事件列表模型层：缓存键、作用域解析、分页归并编排与面板模型组装。

use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

use lumino_core::i18n::{Language, render, tr_in};
use lumino_editor_state::EditorData;
use lumino_midi_model::NoteEvent;
use lumino_ui_egui::chrome::{
    EventListFilterItemModel, EventListFilterKind, EventListNoteRef, EventListPanelModel,
    EventListRowModel, EventListScopeChoiceModel, EventListScopeModel, EventListSelectionNote,
};

use super::EVENT_PAGE_SIZE;
use super::format::{
    BarLookup, format_automation_detail, format_key_signature, format_note_detail,
    format_program_change_detail, format_tempo_detail, format_text_event_detail,
    format_time_signature_detail,
};
use super::query::{
    AuxSources, EventKind, EventPayload, MergedPage, MergedRow, QuerySpec, build_sources,
    merge_page,
};
use super::state::{
    CachedEventPage, EventListCacheKey, EventListFilter, EventListScope, EventListState,
};
use crate::sidebar::Track;

mod selection;

/// 页面展示模型缓存上限：仅保留最近访问的若干页，避免连续翻页导致内存增长；
/// 页游标条目本身保留，被淘汰的页可按游标重建。
pub(super) const MAX_CACHED_PAGE_MODELS: usize = 24;

/// 构建事件列表面板模型所需的只读输入集合。
#[derive(Debug, Clone, Copy)]
pub struct EventListModelInput<'a> {
    /// 编辑器数据（含文档、自动化 lane、各类数据代次）
    pub data: &'a EditorData,
    /// 侧边栏音轨列表（按视觉顺序排列，提供 id / 名称 / 显示标签）
    pub tracks: &'a [Track],
    /// 音轨列表修改代次（命名 / 显示标签变化会使缓存失效）
    pub tracks_revision: u64,
    /// 界面语言（逐项传给 `tr_in`，不依赖全局语言状态）
    pub language: Language,
    /// 当前工程 PPQ（决定小节长度换算）
    pub ppq: u16,
    /// 当前音轨索引（自动跟随以它为准，也是作用域失效回退目标）
    pub current_track: usize,
    /// 卷帘统一选区快照（按值集合）：非空时当前页行的 `selected` 标记以此为准。
    pub selected_notes: Option<&'a HashSet<EventListSelectionNote>>,
    /// 卷帘选区外部变化代次（透传到模型，UI 侧据此丢弃临时选中区间）。
    pub selection_epoch: u64,
    /// 待滚动显露的页内行号（选区同步定位时由状态层给出；透传到模型）。
    pub reveal_row: Option<usize>,
}

impl EventListState {
    /// 构建当前页事件列表面板模型。
    ///
    /// 每帧调用；缓存键一致且目标页已缓存时直接返回同一 `Arc`（O(1)）。
    /// 仅在缓存失效或访问新页时读取事件源窗口并做一次 k 路归并。
    pub fn panel_model(&self, input: EventListModelInput<'_>) -> Arc<EventListPanelModel> {
        crate::profiling::tracy_span!("ui.event_list.panel_model");
        let lang = input.language;
        let document_key = input
            .data
            .document
            .as_ref()
            .map(|document| document as *const _ as usize);
        let scope = self.resolve_scope(&input);
        let filter = self.filter();
        let cache_key = EventListCacheKey {
            track_notes_gen: input.data.track_notes_gen,
            event_data_gen: input.data.event_data_gen,
            pc_index_gen: input.data.pc_index_gen,
            tracks_revision: input.tracks_revision,
            ppq: input.ppq,
            language_en: matches!(lang, Language::EnUs),
            scope,
            filter_bits: filter.bits(),
            document_key,
        };

        if let Some(cached) = self.fast_cached_page(&cache_key) {
            let model = self.apply_selection_overlay(cached, &cache_key, input);
            return self.apply_context_menu(model);
        }

        crate::profiling::tracy_span!("ui.event_list.rebuild_page");
        let spec = QuerySpec {
            scope,
            filter,
            conductor_track: conductor_track_id(input.tracks),
        };
        let aux = self.prepare_aux(&input, spec, document_key);
        let document = input.data.document.as_ref();
        let sources = build_sources(input.data, document, spec, aux);
        let total_rows = sources.iter().map(|source| source.len()).sum::<usize>();
        let total_pages = total_rows.div_ceil(EVENT_PAGE_SIZE).max(1);
        let page = self.clamp_page(total_pages);
        let time_signatures = document
            .map(|document| document.time_signatures.as_slice())
            .unwrap_or(&[]);
        let bar_lookup = BarLookup::new(input.ppq, time_signatures);

        // 更新缓存键（变化则清空页面），并找到目标页之前最近的已缓存页继续推进游标。
        let predecessor =
            self.update_cache_and_find_predecessor(&cache_key, total_rows, total_pages, page);
        let (mut current_page, mut cursors) = match predecessor {
            Some((cached_page, cursors)) => (cached_page + 1, cursors),
            None => (0usize, vec![0usize; sources.len()]),
        };
        while current_page < page {
            let step = merge_page(&sources, &cursors);
            cursors = step.next_cursors;
            current_page += 1;
        }
        let MergedPage {
            rows: merged_rows,
            next_cursors,
        } = merge_page(&sources, &cursors);

        let meta = PanelModelMeta {
            scope,
            filter,
            page,
            total_pages,
            total_rows,
            view_key: cache_key.view_key(page),
            selected_notes: input.selected_notes,
            selection_epoch: input.selection_epoch,
            reveal_row: input.reveal_row,
            scope_choices: self.scope_choices(input),
        };
        let model = Arc::new(build_panel_model(&input, meta, merged_rows, &bar_lookup));
        self.store_cached_page(&cache_key, page, &model, next_cursors);
        self.apply_context_menu(model)
    }

    /// 作用域选项取值（EVENTLIST-P1，实现见 [`selection`]）：命中单槽缓存
    /// 零构建复用，未命中才对全部音轨构建一次并存槽。
    fn scope_choices(&self, input: EventListModelInput<'_>) -> Arc<Vec<EventListScopeChoiceModel>> {
        selection::scope_choices(self, input)
    }

    /// 快速路径：缓存键一致且目标页已缓存时直接返回同一 `Arc`。
    fn fast_cached_page(&self, cache_key: &EventListCacheKey) -> Option<Arc<EventListPanelModel>> {
        let cache = self.cache_borrow();
        if cache.key.as_ref() != Some(cache_key) {
            return None;
        }
        let page = self.clamp_page(cache.total_pages.max(1));
        cache
            .pages
            .get(&page)
            .and_then(|cached| cached.model.as_ref().map(Arc::clone))
    }

    /// 选区标记 overlay（实现见 [`selection`] 子模块）。
    fn apply_selection_overlay(
        &self,
        cached: Arc<EventListPanelModel>,
        cache_key: &EventListCacheKey,
        input: EventListModelInput<'_>,
    ) -> Arc<EventListPanelModel> {
        selection::apply_selection_overlay(self, cached, cache_key, input)
    }

    /// 右键菜单 overlay（实现见 [`selection`] 子模块）。
    fn apply_context_menu(&self, model: Arc<EventListPanelModel>) -> Arc<EventListPanelModel> {
        selection::apply_context_menu(self, model)
    }

    /// 更新缓存键 / 统计，并返回目标页之前最近的已缓存页及其下一页游标。
    fn update_cache_and_find_predecessor(
        &self,
        cache_key: &EventListCacheKey,
        total_rows: usize,
        total_pages: usize,
        page: usize,
    ) -> Option<(usize, Vec<usize>)> {
        let mut cache = self.cache_borrow_mut();
        if cache.key.as_ref() != Some(cache_key) {
            cache.key = Some(cache_key.clone());
            cache.pages.clear();
        }
        cache.total_rows = total_rows;
        cache.total_pages = total_pages;
        cache
            .pages
            .range(..page)
            .next_back()
            .map(|(&cached_page, entry)| (cached_page, entry.next_cursors.clone()))
    }

    /// 回填已构建的目标页模型与下一页游标。
    fn store_cached_page(
        &self,
        cache_key: &EventListCacheKey,
        page: usize,
        model: &Arc<EventListPanelModel>,
        next_cursors: Vec<usize>,
    ) {
        let mut cache = self.cache_borrow_mut();
        if cache.key.as_ref() == Some(cache_key) {
            cache.pages.insert(
                page,
                CachedEventPage {
                    model: Some(Arc::clone(model)),
                    next_cursors,
                },
            );
            evict_far_page_models(&mut cache.pages, page);
        }
    }

    /// 解析有效作用域：自动跟随当前轨（当前轨为 conductor 时解析为 `Conductor`）；
    /// 显式 `Track(conductor)` 归一为 `Conductor`；无效目标按契约回退。
    fn resolve_scope(&self, input: &EventListModelInput<'_>) -> EventListScope {
        let conductor_id = conductor_track_id(input.tracks);
        let requested = if self.auto_follow_current_track() {
            if Some(input.current_track) == conductor_id {
                EventListScope::Conductor
            } else {
                EventListScope::Track(input.current_track)
            }
        } else {
            self.scope()
        };
        match requested {
            EventListScope::Global => EventListScope::Global,
            EventListScope::Conductor if conductor_id.is_some() => EventListScope::Conductor,
            EventListScope::Track(track_id) if Some(track_id) == conductor_id => {
                EventListScope::Conductor
            }
            EventListScope::Track(track_id) if track_exists(input.tracks, track_id) => {
                EventListScope::Track(track_id)
            }
            EventListScope::Conductor | EventListScope::Track(_) => {
                if Some(input.current_track) == conductor_id {
                    EventListScope::Conductor
                } else if track_exists(input.tracks, input.current_track) {
                    EventListScope::Track(input.current_track)
                } else {
                    EventListScope::Global
                }
            }
        }
    }

    /// 定位指定音符在当前作用域 + 过滤下的行位置（实现见 [`selection`]）。
    pub fn page_and_row_of_note(
        &self,
        input: EventListModelInput<'_>,
        track: u16,
        target: NoteEvent,
    ) -> Option<(usize, usize)> {
        selection::page_and_row_of_note(self, input, track, target)
    }

    /// 按需准备并取出当前作用域的 PC / 文本 / 标记派生源。
    fn prepare_aux(
        &self,
        input: &EventListModelInput<'_>,
        spec: QuerySpec,
        document_key: Option<usize>,
    ) -> AuxSources {
        let mut aux = AuxSources::default();
        if input.data.document.is_none() || !spec.filter.any_enabled() {
            return aux;
        }
        if matches!(spec.scope, EventListScope::Global) {
            if spec.filter.program_change {
                let mut pc_cache = self.pc_cache_borrow_mut();
                pc_cache.ensure(input.data, document_key);
                aux.pc_rows = Some(pc_cache.all_rows());
            }
            return aux;
        }
        let (track_id, is_conductor) = match spec.scope {
            EventListScope::Conductor => match spec.conductor_track {
                Some(track_id) => (track_id, true),
                None => return aux,
            },
            EventListScope::Track(track_id) => (track_id, false),
            EventListScope::Global => return aux,
        };
        let Ok(track_u16) = u16::try_from(track_id) else {
            return aux;
        };
        if spec.filter.program_change {
            let mut pc_cache = self.pc_cache_borrow_mut();
            pc_cache.ensure(input.data, document_key);
            aux.pc_rows = pc_cache.rows_for_track(track_u16);
        }
        if spec.filter.text || (is_conductor && spec.filter.markers) {
            let mut cache = self.cache_borrow_mut();
            cache.text_index.ensure(input.data, document_key);
            if spec.filter.text {
                aux.lyrics_indices = cache.text_index.lyrics_indices(track_u16);
                aux.text_event_indices = cache.text_index.text_event_indices(track_u16);
            }
            if is_conductor && spec.filter.markers {
                aux.markers_indices = cache.text_index.markers_indices(track_u16);
            }
        }
        aux
    }
}

fn track_exists(tracks: &[Track], track_id: usize) -> bool {
    tracks.iter().any(|track| track.id == track_id)
}

/// 取 conductor 轨的文档音轨索引（侧栏中以 `is_conductor` 标记）。
fn conductor_track_id(tracks: &[Track]) -> Option<usize> {
    tracks
        .iter()
        .find(|track| track.is_conductor)
        .map(|track| track.id)
}

/// 页面展示模型超过上限时，淘汰离当前页最远的模型（保留该页游标条目）。
fn evict_far_page_models(pages: &mut BTreeMap<usize, CachedEventPage>, current_page: usize) {
    loop {
        let cached_models: Vec<usize> = pages
            .iter()
            .filter(|(_, entry)| entry.model.is_some())
            .map(|(&page, _)| page)
            .collect();
        if cached_models.len() <= MAX_CACHED_PAGE_MODELS {
            break;
        }
        let Some(farthest) = cached_models
            .into_iter()
            .filter(|&page| page != current_page)
            .max_by_key(|&page| page.abs_diff(current_page))
        else {
            break;
        };
        if let Some(entry) = pages.get_mut(&farthest) {
            entry.model = None;
        }
    }
}

fn track_id_to_u16(track_id: usize) -> u16 {
    track_id.min(usize::from(u16::MAX)) as u16
}

/// 单次面板组装的元信息（作用域、过滤与分页统计）。
struct PanelModelMeta<'a> {
    scope: EventListScope,
    filter: EventListFilter,
    page: usize,
    total_pages: usize,
    total_rows: usize,
    view_key: u64,
    selected_notes: Option<&'a HashSet<EventListSelectionNote>>,
    selection_epoch: u64,
    reveal_row: Option<usize>,
    scope_choices: Arc<Vec<EventListScopeChoiceModel>>,
}

fn build_panel_model(
    input: &EventListModelInput<'_>,
    meta: PanelModelMeta,
    rows: Vec<MergedRow>,
    bar_lookup: &BarLookup,
) -> EventListPanelModel {
    let PanelModelMeta {
        scope,
        filter,
        page,
        total_pages,
        total_rows,
        view_key,
        selected_notes,
        selection_epoch,
        reveal_row,
        scope_choices,
    } = meta;
    let lang = input.language;
    let model_scope = match scope {
        EventListScope::Global => EventListScopeModel::Global,
        EventListScope::Conductor => EventListScopeModel::Conductor,
        EventListScope::Track(track_id) => EventListScopeModel::Track(track_id_to_u16(track_id)),
    };
    let row_models = rows
        .into_iter()
        .map(|row| row_from_merged(row, bar_lookup, lang, selected_notes))
        .collect::<Vec<EventListRowModel>>();
    let empty_hint = if input.data.document.is_none() {
        Some(tr_in("请先打开工程", lang).to_string())
    } else if total_rows == 0 {
        let key = if filter.any_enabled() {
            "暂无事件"
        } else {
            "请勾选筛选类别"
        };
        Some(tr_in(key, lang).to_string())
    } else {
        None
    };
    let page_label = render(
        tr_in("第 {page}/{pages} 页", lang),
        &[
            ("page", (page + 1).to_string()),
            ("pages", total_pages.to_string()),
        ],
    );
    let count_label = render(tr_in("共 {n} 条", lang), &[("n", total_rows.to_string())]);

    EventListPanelModel {
        scope: model_scope,
        scope_choices,
        filter_items: build_filter_items(filter, lang),
        filter_active: filter.any_enabled(),
        filter_title: tr_in("筛选", lang).to_string(),
        column_position: tr_in("位置", lang).to_string(),
        column_kind: tr_in("类型", lang).to_string(),
        column_detail: tr_in("详情", lang).to_string(),
        rows: row_models,
        empty_hint,
        page,
        total_pages,
        total_rows,
        page_label,
        count_label,
        prev_label: tr_in("上一页", lang).to_string(),
        next_label: tr_in("下一页", lang).to_string(),
        has_prev: page > 0,
        has_next: page + 1 < total_pages,
        view_key,
        selection_epoch,
        reveal_row,
        // 菜单状态不进页模型构建；由 panel_model 尾部的 overlay 叠加。
        context_menu: None,
    }
}

fn row_from_merged(
    row: MergedRow,
    bar_lookup: &BarLookup,
    lang: Language,
    selected_notes: Option<&HashSet<EventListSelectionNote>>,
) -> EventListRowModel {
    let MergedRow {
        tick,
        kind,
        track,
        payload,
    } = row;
    let position = bar_lookup.format(tick);
    let mut note_ref = None;
    let detail = match payload {
        EventPayload::Note(note) => {
            note_ref = Some(EventListNoteRef {
                start_tick: note.start_tick,
                end_tick: note.end_tick,
                key: note.key,
                velocity: note.velocity,
                release_velocity: note.release_velocity,
                channel: note.channel,
            });
            format_note_detail(
                note.key,
                note.velocity,
                note.end_tick.saturating_sub(note.start_tick),
            )
        }
        EventPayload::Automation { target, value } => format_automation_detail(&target, value),
        EventPayload::ProgramChange { program, channel } => {
            format_program_change_detail(program, channel)
        }
        EventPayload::TextEvent { meta_type, decoded } => {
            format_text_event_detail(meta_type, &decoded)
        }
        EventPayload::Lyric { decoded } | EventPayload::Marker { decoded } => decoded,
        EventPayload::Tempo { bpm } => format_tempo_detail(bpm),
        EventPayload::TimeSignature {
            numerator,
            denominator,
        } => format_time_signature_detail(numerator, denominator),
        EventPayload::KeySignature { sharps, is_minor } => format_key_signature(sharps, is_minor),
    };
    let selected = match (selected_notes, note_ref) {
        (Some(set), Some(note)) => set.contains(&EventListSelectionNote { track, note }),
        _ => false,
    };
    EventListRowModel {
        position,
        kind: kind_label(kind, lang).to_string(),
        detail,
        tick,
        track,
        note: note_ref,
        selected,
    }
}

fn kind_label(kind: EventKind, lang: Language) -> &'static str {
    match kind {
        EventKind::Notes => tr_in("音符", lang),
        EventKind::Automation => tr_in("自动化", lang),
        EventKind::ProgramChange => tr_in("音色切换", lang),
        EventKind::Text => tr_in("文本", lang),
        EventKind::Tempo => tr_in("速度", lang),
        EventKind::TimeSignature => tr_in("拍号", lang),
        EventKind::KeySignature => tr_in("调号", lang),
        EventKind::Markers => tr_in("标记", lang),
    }
}

fn filter_kind_label(kind: EventListFilterKind, lang: Language) -> &'static str {
    match kind {
        EventListFilterKind::Notes => tr_in("音符", lang),
        EventListFilterKind::Automation => tr_in("自动化", lang),
        EventListFilterKind::ProgramChange => tr_in("音色切换", lang),
        EventListFilterKind::Text => tr_in("文本", lang),
        EventListFilterKind::Tempo => tr_in("速度", lang),
        EventListFilterKind::TimeSignature => tr_in("拍号", lang),
        EventListFilterKind::KeySignature => tr_in("调号", lang),
        EventListFilterKind::Markers => tr_in("标记", lang),
    }
}

fn build_scope_choices(tracks: &[Track], lang: Language) -> Vec<EventListScopeChoiceModel> {
    let mut choices = Vec::with_capacity(tracks.len() + 1);
    choices.push(EventListScopeChoiceModel {
        scope: EventListScopeModel::Global,
        label: tr_in("全局", lang).to_string(),
    });
    if let Some(conductor) = tracks.iter().find(|track| track.is_conductor) {
        choices.push(EventListScopeChoiceModel {
            scope: EventListScopeModel::Conductor,
            label: track_choice_label(conductor),
        });
    }
    for track in tracks.iter().filter(|track| !track.is_conductor) {
        choices.push(EventListScopeChoiceModel {
            scope: EventListScopeModel::Track(track_id_to_u16(track.id)),
            label: track_choice_label(track),
        });
    }
    choices
}

/// 作用范围下拉中音轨项的显示标签：标签与名称相同时只显示一份
/// （conductor 轨常见 `display_label == name == "Conductor"`）。
fn track_choice_label(track: &Track) -> String {
    if track.name.is_empty() {
        track.display_label.clone()
    } else if track.display_label.is_empty() || track.display_label == track.name {
        track.name.clone()
    } else {
        format!("{} {}", track.display_label, track.name)
    }
}

fn build_filter_items(filter: EventListFilter, lang: Language) -> Vec<EventListFilterItemModel> {
    let entries: [(EventListFilterKind, bool, bool); 8] = [
        (EventListFilterKind::Notes, filter.notes, false),
        (EventListFilterKind::Automation, filter.automation, false),
        (
            EventListFilterKind::ProgramChange,
            filter.program_change,
            false,
        ),
        (EventListFilterKind::Text, filter.text, false),
        (EventListFilterKind::Tempo, filter.tempo, true),
        (
            EventListFilterKind::TimeSignature,
            filter.time_signature,
            false,
        ),
        (
            EventListFilterKind::KeySignature,
            filter.key_signature,
            false,
        ),
        (EventListFilterKind::Markers, filter.markers, false),
    ];
    entries
        .into_iter()
        .map(
            |(kind, checked, separator_before)| EventListFilterItemModel {
                kind,
                label: filter_kind_label(kind, lang).to_string(),
                checked,
                separator_before,
            },
        )
        .collect()
}
