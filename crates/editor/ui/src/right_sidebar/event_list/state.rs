//! 事件列表面板状态：作用域、过滤条件与分页 / 缓存载体。
//!
//! 缓存挂在 `EventListState` 私有字段内，禁止使用 thread-local 或全局静态缓存；
//! `EventListState` 需要 `Debug + Clone`（右侧栏整体派生），页面模型通过 `Arc` 共享。

use std::cell::{Cell, Ref, RefCell, RefMut};
use std::collections::hash_map::DefaultHasher;
use std::collections::{BTreeMap, HashMap};
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use lumino_editor_state::EditorData;
use lumino_message::EventListRowAnchor;
use lumino_ui_egui::chrome::{
    EventListContextMenuModel, EventListMenuItemModel, EventListPanelModel,
    EventListScopeChoiceModel,
};

use super::ShellRow;

/// `PackedControlEvent::kind` 中音色切换（Program Change）的编码值。
const PACKED_KIND_PROGRAM_CHANGE: u8 = 1;

/// 一条音色切换派生行（仅保留展示、排序与跳转轨道所需字段）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PcEventRow {
    pub(crate) tick: u32,
    pub(crate) channel: u8,
    pub(crate) program: u8,
    pub(crate) track: u16,
}

/// PC 派生索引缓存：按 `pc_index_gen` 失效，CC / PB 编辑不会触发重建。
#[derive(Debug, Clone, Default)]
pub(crate) struct PcIndexCache {
    generation: Option<u64>,
    document_key: Option<usize>,
    by_track: HashMap<u16, Arc<Vec<PcEventRow>>>,
    all_rows: Arc<Vec<PcEventRow>>,
}

impl PcIndexCache {
    /// 若代次或文档身份变化，则单遍扫描 `control_events` 重建按轨与全局 PC 索引。
    pub(crate) fn ensure(&mut self, data: &EditorData, document_key: Option<usize>) {
        if self.generation == Some(data.pc_index_gen) && self.document_key == document_key {
            return;
        }
        self.by_track.clear();
        self.all_rows = Arc::new(Vec::new());
        if let Some(document) = data.document.as_ref() {
            let mut raw: HashMap<u16, Vec<PcEventRow>> = HashMap::new();
            for event in &document.control_events {
                let kind = event.kind;
                if kind != PACKED_KIND_PROGRAM_CHANGE {
                    continue;
                }
                let tick = event.tick;
                let track = event.track;
                let channel = event.channel;
                let program = event.as_program_change();
                raw.entry(track).or_default().push(PcEventRow {
                    tick,
                    channel,
                    program,
                    track,
                });
            }
            let mut all_rows: Vec<PcEventRow> = raw.values().flatten().copied().collect();
            all_rows.sort_by_key(|row| (row.tick, row.track, row.channel, row.program));
            self.all_rows = Arc::new(all_rows);
            self.by_track = raw
                .into_iter()
                .map(|(track, rows)| (track, Arc::new(rows)))
                .collect();
        }
        self.generation = Some(data.pc_index_gen);
        self.document_key = document_key;
    }

    /// 按轨取 PC 行切片（共享 `Arc`，缺失表示该轨无音色切换事件）。
    pub(crate) fn rows_for_track(&self, track: u16) -> Option<Arc<Vec<PcEventRow>>> {
        self.by_track.get(&track).cloned()
    }

    /// 全轨按 tick 排序的 PC 行（「全局」作用域使用）。
    pub(crate) fn all_rows(&self) -> Arc<Vec<PcEventRow>> {
        Arc::clone(&self.all_rows)
    }
}

/// 文本事件按轨派生索引（全局作用域直接使用原 Vec，不需要本索引；
/// conductor / 单轨作用域用下标表过滤对应轨的歌词 / 文本元事件 / 标记）。
#[derive(Debug, Clone, Default)]
pub(crate) struct TextIndexCache {
    generation: Option<u64>,
    document_key: Option<usize>,
    lyrics_by_track: HashMap<u16, Arc<Vec<usize>>>,
    text_events_by_track: HashMap<u16, Arc<Vec<usize>>>,
    markers_by_track: HashMap<u16, Arc<Vec<usize>>>,
}

impl TextIndexCache {
    /// 按 `event_data_gen` 与文档身份维护按轨下标表。
    pub(crate) fn ensure(&mut self, data: &EditorData, document_key: Option<usize>) {
        if self.generation == Some(data.event_data_gen) && self.document_key == document_key {
            return;
        }
        self.lyrics_by_track.clear();
        self.text_events_by_track.clear();
        self.markers_by_track.clear();
        if let Some(document) = data.document.as_ref() {
            let mut lyrics_raw: HashMap<u16, Vec<usize>> = HashMap::new();
            for (index, entry) in document.lyrics.iter().enumerate() {
                lyrics_raw.entry(entry.1).or_default().push(index);
            }
            self.lyrics_by_track = raw_indices_to_arc(lyrics_raw);
            let mut text_raw: HashMap<u16, Vec<usize>> = HashMap::new();
            for (index, entry) in document.text_events.iter().enumerate() {
                text_raw.entry(entry.1).or_default().push(index);
            }
            self.text_events_by_track = raw_indices_to_arc(text_raw);
            let mut markers_raw: HashMap<u16, Vec<usize>> = HashMap::new();
            for (index, entry) in document.markers.iter().enumerate() {
                markers_raw.entry(entry.1).or_default().push(index);
            }
            self.markers_by_track = raw_indices_to_arc(markers_raw);
        }
        self.generation = Some(data.event_data_gen);
        self.document_key = document_key;
    }

    /// 该轨歌词在 `document.lyrics` 中的有序下标表。
    pub(crate) fn lyrics_indices(&self, track: u16) -> Option<Arc<Vec<usize>>> {
        self.lyrics_by_track.get(&track).cloned()
    }

    /// 该轨文本元事件在 `document.text_events` 中的有序下标表。
    pub(crate) fn text_event_indices(&self, track: u16) -> Option<Arc<Vec<usize>>> {
        self.text_events_by_track.get(&track).cloned()
    }

    /// 该轨标记在 `document.markers` 中的有序下标表。
    pub(crate) fn markers_indices(&self, track: u16) -> Option<Arc<Vec<usize>>> {
        self.markers_by_track.get(&track).cloned()
    }
}

fn raw_indices_to_arc(raw: HashMap<u16, Vec<usize>>) -> HashMap<u16, Arc<Vec<usize>>> {
    raw.into_iter()
        .map(|(track, indices)| (track, Arc::new(indices)))
        .collect()
}

/// 事件列表作用域。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EventListScope {
    /// 全局：所有音轨 + Conductor 的全部事件混合视图。
    Global,
    /// Conductor 轨道：速度 / 拍号 / 调号 / 标记 / 歌词 / 文本及 conductor 轨自身事件。
    Conductor,
    /// 指定普通文档音轨索引（`usize`，对应 `MidiDocument::notes` 的下标）。
    Track(usize),
}

/// 事件列表过滤字段标识。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventListFilterField {
    /// 音符
    Notes,
    /// 自动化
    Automation,
    /// 音色切换（Program Change）
    ProgramChange,
    /// 文本（歌词 / 文本元事件）
    Text,
    /// 速度
    Tempo,
    /// 拍号
    TimeSignature,
    /// 调号
    KeySignature,
    /// 标记
    Markers,
}

/// 事件列表过滤开关集合。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EventListFilter {
    /// 是否显示音符
    pub notes: bool,
    /// 是否显示自动化事件
    pub automation: bool,
    /// 是否显示音色切换事件
    pub program_change: bool,
    /// 是否显示文本事件
    pub text: bool,
    /// 是否显示速度事件
    pub tempo: bool,
    /// 是否显示拍号事件
    pub time_signature: bool,
    /// 是否显示调号事件
    pub key_signature: bool,
    /// 是否显示标记事件
    pub markers: bool,
}

impl Default for EventListFilter {
    /// 默认仅勾选音符：勾选哪个类别就只显示哪个类别。
    fn default() -> Self {
        Self {
            notes: true,
            automation: false,
            program_change: false,
            text: false,
            tempo: false,
            time_signature: false,
            key_signature: false,
            markers: false,
        }
    }
}

impl EventListFilter {
    /// 是否所有过滤开关均为开启状态。
    pub fn is_all(&self) -> bool {
        self.bits() == 0xFF
    }

    /// 是否至少勾选了一个类别（筛选按钮高亮与默认空态判定用）。
    pub fn any_enabled(&self) -> bool {
        self.bits() != 0
    }

    /// 把 8 个过滤开关编码为位图，用作面板缓存键。
    pub fn bits(&self) -> u8 {
        let mut bits = 0u8;
        if self.notes {
            bits |= 1 << 0;
        }
        if self.automation {
            bits |= 1 << 1;
        }
        if self.program_change {
            bits |= 1 << 2;
        }
        if self.text {
            bits |= 1 << 3;
        }
        if self.tempo {
            bits |= 1 << 4;
        }
        if self.time_signature {
            bits |= 1 << 5;
        }
        if self.key_signature {
            bits |= 1 << 6;
        }
        if self.markers {
            bits |= 1 << 7;
        }
        bits
    }
}

/// 面板模型缓存键：任一项变化都会使已缓存页与游标失效。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct EventListCacheKey {
    pub(crate) track_notes_gen: u64,
    pub(crate) event_data_gen: u64,
    pub(crate) pc_index_gen: u64,
    pub(crate) tracks_revision: u64,
    pub(crate) ppq: u16,
    pub(crate) language_en: bool,
    pub(crate) scope: EventListScope,
    pub(crate) filter_bits: u8,
    pub(crate) document_key: Option<usize>,
    /// 空壳表修订代次：建壳/改型/填格/物化/丢弃都递增，使页缓存随壳变化重建
    /// （壳不进文档、不 bump 文档三代次，故须独立入键）。
    pub(crate) shell_gen: u64,
}

impl EventListCacheKey {
    /// 当前页内容版本号：供 UI 侧在内容或页号变化时清空行选中状态。
    pub(crate) fn view_key(&self, page: usize) -> u64 {
        let mut hasher = DefaultHasher::new();
        self.hash(&mut hasher);
        page.hash(&mut hasher);
        hasher.finish()
    }
}

/// 已访问页的缓存条目：页面模型与「下一页各源起始游标」。
///
/// 记录下一页游标后，向后翻页无需重扫当前页；`model` 仅保留近期页面的展示模型
/// （见 `MAX_CACHED_PAGE_MODELS`），被淘汰后仍保留游标以便按需重建该页，
/// 避免长时间连续翻页时页面模型无限堆积。
#[derive(Debug, Clone)]
pub(crate) struct CachedEventPage {
    pub(crate) model: Option<Arc<EventListPanelModel>>,
    pub(crate) next_cursors: Vec<usize>,
}

/// 事件列表面板缓存。
#[derive(Debug, Clone, Default)]
pub(crate) struct EventListCache {
    pub(crate) key: Option<EventListCacheKey>,
    pub(crate) total_rows: usize,
    pub(crate) total_pages: usize,
    pub(crate) pages: BTreeMap<usize, CachedEventPage>,
    pub(crate) text_index: TextIndexCache,
}

/// 作用域选项缓存键：只依赖音轨修订代次与语言（与页缓存同源失效信号）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ScopeChoicesKey {
    pub(crate) tracks_revision: u64,
    pub(crate) language_en: bool,
}

/// 行右键菜单生产侧状态（打开时快照；条目文案 / 可用性与锚点在打开时冻结）。
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct EventListContextMenuState {
    /// 面板局部坐标快照 x。
    pub(crate) x: f32,
    /// 面板局部坐标快照 y。
    pub(crate) y: f32,
    /// 粘贴锚点：右键行音符结束 tick；非音符行右键为 `None`（回退演奏指示线）。
    pub(crate) anchor_tick: Option<u32>,
    /// 右键行排序锚快照（「插入」建壳落点/通道继承用）。
    pub(crate) anchor: Option<EventListRowAnchor>,
    /// 右键行为空壳时的会话 id（删除项据此丢弃空壳；真实行为 `None`）。
    pub(crate) shell: Option<u64>,
    /// 菜单条目（顺序即绘制顺序）。
    pub(crate) items: Vec<EventListMenuItemModel>,
}

/// 事件列表面板状态。
#[derive(Debug, Clone)]
pub struct EventListState {
    scope: EventListScope,
    auto_follow_current_track: bool,
    filter: EventListFilter,
    page: Cell<usize>,
    last_total_pages: Cell<usize>,
    /// 待滚动显露的当前页内行号（卷帘选区同步跳转时由生产侧写入，
    /// 作用域 / 筛选 / 翻页的手动变更会清空，避免手动操作被旧显露请求劫持）。
    reveal_row: Cell<Option<usize>>,
    cache: RefCell<EventListCache>,
    pc_cache: RefCell<PcIndexCache>,
    /// 作用域选项单槽缓存（EVENTLIST-P1）：流式编辑逐帧 bump 代次时页重建
    /// 不再对全部音轨重建标签；单条目、与页模型共享同一 `Arc`，不新增常驻副本。
    scope_choices_cache: RefCell<Option<(ScopeChoicesKey, Arc<Vec<EventListScopeChoiceModel>>)>>,
    /// 行右键菜单状态（`None` = 关闭；不进页缓存键，模型构建后 overlay 叠加）。
    context_menu: RefCell<Option<EventListContextMenuState>>,
    /// 会话空壳表（不进文档/不落盘；实现见 `shell` 子模块）。
    shells: RefCell<Vec<ShellRow>>,
    /// 空壳表修订代次（进页缓存键；任一壳变更递增）。
    shell_gen: Cell<u64>,
    /// 下一个空壳 id（会话内单调，首个为 1）。
    next_shell_id: Cell<u64>,
    /// 下一个空壳创建序号（同锚排序次序）。
    next_shell_seq: Cell<u64>,
}

impl EventListState {
    /// 创建默认状态：自动跟随当前音轨（当前轨为 conductor 时解析为 `Conductor`）、
    /// 默认仅勾选音符、从第 0 页开始。
    pub fn new() -> Self {
        Self {
            scope: EventListScope::Global,
            auto_follow_current_track: true,
            filter: EventListFilter::default(),
            page: Cell::new(0),
            last_total_pages: Cell::new(1),
            reveal_row: Cell::new(None),
            cache: RefCell::new(EventListCache::default()),
            pc_cache: RefCell::new(PcIndexCache::default()),
            scope_choices_cache: RefCell::new(None),
            context_menu: RefCell::new(None),
            shells: RefCell::new(Vec::new()),
            shell_gen: Cell::new(0),
            next_shell_id: Cell::new(1),
            next_shell_seq: Cell::new(0),
        }
    }

    /// 当前显式设置的作用域（自动跟随当前轨时仍保留此字段）。
    pub fn scope(&self) -> EventListScope {
        self.scope
    }

    /// 当前过滤开关集合。
    pub fn filter(&self) -> EventListFilter {
        self.filter
    }

    /// 当前页号（0 起）。
    pub fn page(&self) -> usize {
        self.page.get()
    }

    /// 设置为显式作用域：关闭自动跟随，重置页号并重置上一轮总页数。
    pub fn set_scope(&mut self, scope: EventListScope) {
        self.set_scope_with_follow(scope, false);
    }

    /// 设置作用域并指定自动跟随标记（重置页号、总页数与显露请求）。
    /// 供卷帘选区同步的作用域切换与跨轨恢复使用，须与手动切换区分。
    pub fn set_scope_with_follow(&mut self, scope: EventListScope, auto_follow: bool) {
        self.scope = scope;
        self.auto_follow_current_track = auto_follow;
        self.page.set(0);
        self.last_total_pages.set(1);
        self.reveal_row.set(None);
    }

    /// 直接跳转到指定页号（选区同步定位目标行时使用；最终由模型构建钳制）。
    pub fn set_page(&mut self, page: usize) {
        self.page.set(page);
    }

    /// 当前待显露行号（页内下标，`None` = 不显露）。
    pub fn reveal_row(&self) -> Option<usize> {
        self.reveal_row.get()
    }

    /// 设置待显露行号（`None` 清空）。
    pub fn set_reveal_row(&self, row: Option<usize>) {
        self.reveal_row.set(row);
    }

    /// 修改某个过滤字段并重置页号与上一轮总页数。
    pub fn set_filter_field(&mut self, field: EventListFilterField, enabled: bool) {
        match field {
            EventListFilterField::Notes => self.filter.notes = enabled,
            EventListFilterField::Automation => self.filter.automation = enabled,
            EventListFilterField::ProgramChange => self.filter.program_change = enabled,
            EventListFilterField::Text => self.filter.text = enabled,
            EventListFilterField::Tempo => self.filter.tempo = enabled,
            EventListFilterField::TimeSignature => self.filter.time_signature = enabled,
            EventListFilterField::KeySignature => self.filter.key_signature = enabled,
            EventListFilterField::Markers => self.filter.markers = enabled,
        }
        self.page.set(0);
        self.last_total_pages.set(1);
        self.reveal_row.set(None);
    }

    /// 按最后一次面板构建的总页数钳制翻页（0 起页号，饱和处理 `i32` 边界）。
    pub fn move_page(&mut self, delta: i32) {
        let total_pages = self.last_total_pages.get().max(1);
        let max_page = total_pages - 1;
        let current = self.page.get().min(max_page);
        let next = if delta >= 0 {
            current.saturating_add(delta as usize).min(max_page)
        } else {
            current.saturating_sub(delta.unsigned_abs() as usize)
        };
        self.page.set(next);
        self.reveal_row.set(None);
    }

    /// 是否自动跟随当前音轨（供模型层解析有效作用域）。
    pub(crate) fn auto_follow_current_track(&self) -> bool {
        self.auto_follow_current_track
    }

    /// 以总页数钳制当前页，并同步 `last_total_pages` 供 `move_page` 使用。
    pub(crate) fn clamp_page(&self, total_pages: usize) -> usize {
        let total_pages = total_pages.max(1);
        let page = self.page.get().min(total_pages - 1);
        self.page.set(page);
        self.last_total_pages.set(total_pages);
        page
    }

    /// 只读借用作用域选项缓存槽。
    pub(crate) fn scope_choices_cache_borrow(
        &self,
    ) -> Ref<'_, Option<(ScopeChoicesKey, Arc<Vec<EventListScopeChoiceModel>>)>> {
        self.scope_choices_cache.borrow()
    }

    /// 可变借用作用域选项缓存槽。
    pub(crate) fn scope_choices_cache_borrow_mut(
        &self,
    ) -> RefMut<'_, Option<(ScopeChoicesKey, Arc<Vec<EventListScopeChoiceModel>>)>> {
        self.scope_choices_cache.borrow_mut()
    }

    /// 只读借用页面缓存。
    pub(crate) fn cache_borrow(&self) -> Ref<'_, EventListCache> {
        self.cache.borrow()
    }

    /// 可变借用页面缓存。
    pub(crate) fn cache_borrow_mut(&self) -> RefMut<'_, EventListCache> {
        self.cache.borrow_mut()
    }

    /// 可变借用 PC 派生索引缓存。
    pub(crate) fn pc_cache_borrow_mut(&self) -> RefMut<'_, PcIndexCache> {
        self.pc_cache.borrow_mut()
    }

    /// 打开右键菜单（覆盖既有打开态；条目与锚点由调用方在打开时快照）。
    pub(crate) fn open_context_menu(
        &self,
        x: f32,
        y: f32,
        anchor_tick: Option<u32>,
        anchor: Option<EventListRowAnchor>,
        shell: Option<u64>,
        items: Vec<EventListMenuItemModel>,
    ) {
        *self.context_menu.borrow_mut() = Some(EventListContextMenuState {
            x,
            y,
            anchor_tick,
            anchor,
            shell,
            items,
        });
    }

    /// 关闭右键菜单并返回先前状态（项点击需要先取锚点再关菜单）。
    pub(crate) fn close_context_menu(&self) -> Option<EventListContextMenuState> {
        self.context_menu.borrow_mut().take()
    }

    /// 只读借用空壳表。
    pub(crate) fn shells_borrow(&self) -> Ref<'_, Vec<ShellRow>> {
        self.shells.borrow()
    }

    /// 可变借用空壳表。
    pub(crate) fn shells_borrow_mut(&self) -> RefMut<'_, Vec<ShellRow>> {
        self.shells.borrow_mut()
    }

    /// 空壳表修订代次（页缓存键分量）。
    pub(crate) fn shell_gen(&self) -> u64 {
        self.shell_gen.get()
    }

    /// 递增空壳表修订代次（任一壳变更后调用，实现见 `shell` 子模块）。
    pub(crate) fn bump_shell_gen(&self) {
        self.shell_gen.set(self.shell_gen.get().saturating_add(1));
    }

    /// 分配下一个空壳 id（单调递增，首个为 1）。
    pub(crate) fn next_shell_id(&self) -> u64 {
        let id = self.next_shell_id.get().max(1);
        self.next_shell_id.set(id.saturating_add(1));
        id
    }

    /// 分配下一个空壳创建序号。
    pub(crate) fn next_shell_seq(&self) -> u64 {
        let seq = self.next_shell_seq.get();
        self.next_shell_seq.set(seq.saturating_add(1));
        seq
    }

    /// 当前菜单的 UI 模型（无菜单时 `None`）：坐标与条目下发，锚点不下发。
    pub(crate) fn context_menu_model(&self) -> Option<EventListContextMenuModel> {
        self.context_menu
            .borrow()
            .as_ref()
            .map(|menu| EventListContextMenuModel {
                x: menu.x,
                y: menu.y,
                items: menu.items.clone(),
            })
    }
}

impl Default for EventListState {
    /// 等价于 [`EventListState::new`]。
    fn default() -> Self {
        Self::new()
    }
}
