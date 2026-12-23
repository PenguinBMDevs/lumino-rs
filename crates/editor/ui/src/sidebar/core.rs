//! 侧边栏核心结构 — `Sidebar` 主结构、构造与音轨管理方法
//!
//! 子模块组织（保持本文件 ≤600 行）：
//! - `types`: 核心数据类型（常量、分组配置、音轨元数据、菜单状态）

use std::collections::HashSet;

use super::track_reorder::TrackReorderState;
pub use lumino_ui_core::sidebar_event::{GroupId, RollBarButton, Route};

mod types;
pub use types::{
    DEFAULT_PANEL_WIDTH, GroupSubState, MAX_PANEL_WIDTH, MIN_PANEL_WIDTH, MIXER_DEFAULT_VOLUME,
    MIXER_MAX_VOLUME, MixerState, PanelContextMenuState, PendingTrackDeletionMeta,
    RESIZE_HANDLE_WIDTH, ROUTE_BAR_WIDTH, ROUTES, RouteConfig, StripParams, Track,
    TrackContextMenuState, TrackList, gain_to_volume, volume_to_gain,
};

// ─── Sidebar 主结构 ───

/// 侧边栏主结构
pub struct Sidebar {
    /// 当前路由
    pub route: Route,
    pub(crate) panel_visible: bool,
    pub(crate) panel_route: Route,
    /// 音轨列表（带修改代次：任何可变借用自动递增，模型/静音缓存据此失效）
    pub tracks: TrackList,
    /// 当前选中的音轨索引
    pub selected_track: usize,
    /// 面板宽度（默认 200）
    pub panel_width: f32,
    /// 是否正在拖拽调整宽度
    pub(crate) is_resizing: bool,
    /// 拖拽开始时的鼠标 X 坐标
    pub(crate) resize_start_x: f32,
    /// 拖拽开始时的面板宽度
    pub(crate) resize_start_width: f32,
    /// 自动化面板是否可见（独立于路由面板）
    pub automation_panel_visible: bool,
    /// 钢琴卷帘编辑器是否可见（默认打开）
    pub piano_roll_visible: bool,
    // ── 分组状态 ──
    /// 当前激活的分组（None = 无分组激活）
    pub active_group: Option<GroupId>,
    /// 钢琴卷帘组的子按钮保存状态
    pub piano_roll_sub_state: GroupSubState,
    /// 工程走带组的子按钮保存状态
    pub project_sub_state: GroupSubState,
    /// 渲染组的子按钮保存状态
    pub renderer_sub_state: GroupSubState,
    /// 音频渲染面板是否可见（在主界面钢琴卷帘区域显示）
    pub audio_export_visible: bool,
    /// 视频渲染面板是否可见（在主界面钢琴卷帘区域显示）
    pub video_export_visible: bool,
    /// 音轨选项卡右键菜单状态
    pub track_context_menu: TrackContextMenuState,
    /// 音轨列表面板空白区域右键菜单状态
    pub panel_context_menu: PanelContextMenuState,
    /// 正在重命名的音轨（音轨 ID，当前输入值）
    pub renaming_track: Option<(usize, String)>,
    /// 正在选择颜色的音轨 ID
    pub color_picking_track: Option<usize>,
    /// 正在选择端口的音轨 ID
    pub port_picking_track: Option<usize>,
    /// 正在选择通道的音轨 ID
    pub channel_picking_track: Option<usize>,
    /// 单调递增的音轨 ID 计数器（删除后复用 ID 会导致选中冲突）
    pub(crate) next_track_id: usize,
    /// 已删除音轨的 ID 占用集合（新建音轨时跳过这些 ID）
    ///
    /// 用户需求：删除音轨后保留轨道编号为占用状态，新建音轨不能复用被删除音轨的编号。
    /// 永久销毁 `.lmdeltrack` 文件时从此集合移除对应 ID，随后才允许复用。
    pub(crate) reserved_track_ids: HashSet<usize>,
    /// 待 Root 消费的音轨删除请求（携带音轨 ID）
    ///
    /// Root 取出后转发给 Runner，由 Runner 将音轨数据写入 `.lmdeltrack` 缓存文件。
    /// 仅设置 ID——具体的音轨元数据（名称、port、channel、音符等）由 Root 从
    /// `editor_state.data` 中按 ID 查询得到。
    pub pending_track_deletion: Option<usize>,
    /// 待 Root 消费的音轨删除元数据缓存（与 pending_track_deletion 配对）
    ///
    /// 由于 `handle_track_context_menu_item_clicked` 在设置 pending_track_deletion
    /// 之前已从 `tracks` 中移除音轨入口，元数据无法事后查询。这里在移除前缓存一份，
    /// 供 Root 构造 `TrackDeletionPayload` 时使用。
    pub(crate) pending_track_deletion_meta: Option<PendingTrackDeletionMeta>,
    /// 待 Root 消费的"找回删除音轨"对话框打开请求
    ///
    /// Root 取出后转发给 Runner，由 Runner 调用 `DialogManager::open_recover_track`。
    pub pending_recover_track_dialog: bool,
    /// 待 Root 消费的音轨端口编辑 `(音轨 ID, 旧端口, 新端口)`（内部值 0..=15）
    ///
    /// sidebar 负责 UI 侧即时更新（标签/重排）；Root 取出后写回
    /// `document.track_ports` 并置工程脏，保证导出/播放语义与显示一致。
    /// 携带旧端口用于写入失败时回滚 sidebar，避免 UI 与文档静默分叉。
    pub pending_track_port_change: Option<(usize, u8, u8)>,
    /// 待 Root 消费的音轨通道编辑 `(音轨 ID, 旧通道, 新通道)`（内部值 0..=15）
    ///
    /// 通道编辑会批量改写该轨音符/控制事件（真实发声与持久化语义），
    /// Root 消费后置脏并刷新播放映射；携带旧通道用于失败回滚。
    pub pending_track_channel_change: Option<(usize, u8, u8)>,
    /// 音轨拖拽排序状态（None = 无拖拽进行中）
    pub track_reorder: Option<TrackReorderState>,
    /// 卷帘面板底部按钮当前激活项（`None` = 两个按钮均未点亮）
    ///
    /// 用单值 `Option` 而非两个 bool：横向/纵向三条杠的打开状态互斥，
    /// 互斥性由类型保证，无需运行时同步两个字段。
    ///
    /// 语义即「卷帘方向」：默认 `Some(Horizontal)` = 横向卷帘；
    /// `Some(Vertical)` = 纵向卷帘；`None` = 两个按钮均熄灭（理论不出现）。
    pub roll_bar_active: Option<RollBarButton>,
    /// 混音台状态（每条音轨的增益/声像，键为音轨 ID）
    pub mixer: MixerState,
    /// 左侧栏 egui 音轨模型缓存（P1：按内容指纹复用 Arc 快照，避免每帧克隆 25k 行）
    pub(crate) egui_tracks_cache: std::cell::RefCell<types::EguiTracksCache>,
}

impl Sidebar {
    /// 创建一个默认的侧边栏
    pub fn new() -> Self {
        Self {
            route: Route::File,
            panel_visible: true,
            panel_route: Route::File,
            tracks: TrackList::from(vec![
                Track {
                    id: 0,
                    name: "Conductor".to_string(),
                    port: 0,
                    channel: 0,
                    // 指挥轨无 MIDI 端口/通道，不发音符，不能用音符轨的 "A01" 标签。
                    display_label: "Conductor".to_string(),
                    is_conductor: true,
                    can_delete: false,
                    is_muted: false,
                    is_soloed: false,
                    color: None,
                },
                Track {
                    id: 1,
                    name: "Setup".to_string(),
                    port: 0,
                    channel: 0,
                    display_label: "A01".to_string(),
                    is_conductor: false,
                    can_delete: true,
                    is_muted: false,
                    is_soloed: false,
                    color: None,
                },
            ]),
            selected_track: 0,
            panel_width: DEFAULT_PANEL_WIDTH,
            is_resizing: false,
            resize_start_x: 0.0,
            resize_start_width: DEFAULT_PANEL_WIDTH,
            automation_panel_visible: false,
            piano_roll_visible: true,
            active_group: Some(GroupId::PianoRoll),
            piano_roll_sub_state: GroupSubState::default(),
            project_sub_state: GroupSubState::default(),
            renderer_sub_state: GroupSubState::default(),
            audio_export_visible: false,
            video_export_visible: false,
            track_context_menu: TrackContextMenuState::default(),
            panel_context_menu: PanelContextMenuState::default(),
            renaming_track: None,
            color_picking_track: None,
            port_picking_track: None,
            channel_picking_track: None,
            next_track_id: 2,
            reserved_track_ids: HashSet::new(),
            pending_track_deletion: None,
            pending_track_deletion_meta: None,
            pending_recover_track_dialog: false,
            pending_track_port_change: None,
            pending_track_channel_change: None,
            track_reorder: None,
            // 默认进入横向卷帘（与用户「默认横向三条杠按钮」要求一致）
            roll_bar_active: Some(RollBarButton::Horizontal),
            mixer: MixerState::default(),
            egui_tracks_cache: std::cell::RefCell::new(types::EguiTracksCache::default()),
        }
    }

    /// 主窗口启动默认态：不激活任何分组，主区域留给「无面板」第一屏。
    ///
    /// 仅在 `Host::new` 创建主窗口时调用；单元测试 / 对话框仍用 [`Self::new`]
    /// 的钢琴卷帘默认态，避免既有用例全部要手动开一次面板。
    ///
    /// 钢琴卷帘组的子状态预置为「音轨列表打开」：用户第一次点开卷帘组时，
    /// 左栏直接带回音轨列表，而不是只显示一条空面板。
    pub(crate) fn enter_first_screen(&mut self) {
        self.active_group = None;
        self.piano_roll_visible = false;
        self.panel_visible = false;
        self.automation_panel_visible = false;
        self.audio_export_visible = false;
        self.video_export_visible = false;
        self.panel_route = Route::File;
        self.route = Route::File;
        // 关闭工程 / 启动时不能残留浮动菜单、重命名、取色/端口/通道选择器或拖拽态，
        // 否则第一屏会带着上一工程的 UI 残影。
        self.track_context_menu = TrackContextMenuState::default();
        self.panel_context_menu = PanelContextMenuState::default();
        self.renaming_track = None;
        self.color_picking_track = None;
        self.port_picking_track = None;
        self.channel_picking_track = None;
        self.track_reorder = None;
        self.is_resizing = false;
        self.piano_roll_sub_state = GroupSubState {
            panel_visible: true,
            panel_route: Route::File,
            automation_panel_visible: false,
        };
    }

    /// 读取某音轨的混音台参数（增益/声像），缺失时返回默认。
    pub fn mixer_strip(&self, id: usize) -> StripParams {
        self.mixer.get(id)
    }

    /// 缓存的静音音轨 id 列表（升序）；键为 `tracks` 修改代次。
    ///
    /// 静音轨通常 0~数条，返回克隆几乎零开销；无静音时为空 `Vec`（不分配）。
    /// `Sidebar.tracks` 任意可变借用都会 bump 代次，缓存自动失效。
    pub(crate) fn muted_track_ids_cached(&self) -> Vec<usize> {
        let revision = self.tracks.revision();
        {
            let cache = self.egui_tracks_cache.borrow();
            if cache.muted_valid && cache.muted_revision == revision {
                return cache.muted_ids.clone();
            }
        }
        let mut ids: Vec<usize> = self
            .tracks
            .iter()
            .filter(|track| track.is_muted)
            .map(|track| track.id)
            .collect();
        ids.sort_unstable();
        let mut cache = self.egui_tracks_cache.borrow_mut();
        cache.muted_revision = revision;
        cache.muted_ids = ids.clone();
        cache.muted_valid = true;
        ids
    }

    /// 检查当前是否为音轨总览路由
    pub fn is_arrangement_route(&self) -> bool {
        self.route == Route::Arrangement
    }

    /// 当前是否处于钢琴卷帘面板（决定卷帘底部两个按钮是否显示）
    ///
    /// 与 `Root::right_sidebar_visible` 同源语义：卷帘 UI 可见，且主区域未被
    /// 工程走带 / 音频导出 / 视频导出面板替代。瀑布流模式下 `piano_roll_visible`
    /// 已被 `activate_group` 置为 false，因此本判定不涉及 AppMode。
    pub fn is_piano_roll_panel(&self) -> bool {
        self.piano_roll_visible
            && !self.is_arrangement_route()
            && !self.audio_export_visible
            && !self.video_export_visible
    }

    /// 当前是否处于纵向卷帘模式（卷帘内容沿时间轴竖直展开）
    ///
    /// 由底部「卷帘方向」按钮的激活项推导：仅 `Some(Vertical)` 为纵向。
    pub fn is_vertical_roll(&self) -> bool {
        self.roll_bar_active == Some(RollBarButton::Vertical)
    }

    /// yinhe 风格端口字母：port 0→'A', 1→'B', ..., 25→'Z'，超限为 '?'
    fn port_letter(port: u8) -> char {
        if port < 26 {
            (b'A' + port) as char
        } else {
            '?'
        }
    }

    /// yinhe 风格音轨标签：`{端口字母}{通道号+1:02}`
    /// 标签是纯通道指示器，同一端口/通道的多个音轨共享相同标签。
    pub fn track_label(port: u8, channel: u8) -> String {
        format!("{}{:02}", Self::port_letter(port), channel + 1)
    }

    /// 可选端口数（内部 0..=15，UI 显示 1..=16；对齐 Domino/DAW 惯例）。
    ///
    /// 与合成层产品上限同源（`multi_port::MAX_PORTS`），避免 UI 与引擎分叉。
    pub const PORT_CHOICES: u8 = lumino_midi_model::multi_port::MAX_PORTS;

    /// MIDI 通道数（内部 0..=15，UI 显示 1..=16；与 midi-io 同源）。
    pub const CHANNEL_CHOICES: u8 = lumino_midi_io::MIDI_CHANNEL_COUNT;

    /// 内部 0 基值 → 显示号（端口/通道共用：0→1 … 15→16）。
    pub const fn display_number(value: u8) -> u8 {
        value + 1
    }

    /// 从 MIDI 数据更新音轨列表（按 port→channel→id 排序，同端口按通道号排列）
    /// 排序键：port（端口字母 A→Z），channel（通道号 01→16），id（稳定排序保序）
    /// track_infos: (track_index, track_name, note_count, channel, port)
    pub fn update_tracks_from_midi(
        &mut self,
        track_infos: &[(usize, Option<String>, u64, u8, u8)],
    ) {
        tracing::info!("update_tracks_from_midi: {} tracks", track_infos.len());
        self.tracks.clear();
        // 加载新工程时清空当前 session 的已删除音轨 ID 占用集合，
        // 避免旧 session 的 reserved ID 影响新工程的音轨 ID 分配。
        self.reserved_track_ids.clear();
        self.pending_track_deletion = None;
        self.pending_track_deletion_meta = None;
        self.pending_recover_track_dialog = false;
        self.port_picking_track = None;
        self.channel_picking_track = None;
        self.pending_track_port_change = None;
        self.pending_track_channel_change = None;

        for (idx, (track_idx, name, _note_count, ch, port)) in track_infos.iter().enumerate() {
            let track_name = name.as_deref().unwrap_or("Unknown");
            let label = Self::track_label(*port, *ch);
            tracing::debug!(
                "  track {}: id={}, name={}, port={}, channel={}, label={}",
                idx,
                track_idx,
                track_name,
                port,
                ch,
                label
            );
            self.tracks.push(Track {
                id: *track_idx,
                name: track_name.to_string(),
                port: *port,
                channel: *ch,
                display_label: label,
                is_conductor: *track_idx == 0,
                can_delete: *track_idx != 0,
                is_muted: false,
                is_soloed: false,
                color: None,
            });
        }

        // 按 port→channel→id 排序：同一端口的音轨按通道号排列
        // 端口 A→Z，通道 01→16，id 保序
        self.tracks.sort_by_key(|t| (t.port, t.channel, t.id));

        // 如果有音轨，默认选择第一个
        if !self.tracks.is_empty() {
            self.selected_track = self.tracks[0].id;
            tracing::info!("default selected_track = {}", self.selected_track);
        }

        // 同步 next_track_id
        let max_id = self.tracks.iter().map(|track| track.id).max().unwrap_or(0);
        self.next_track_id = self.next_track_id.max(max_id + 1);
    }

    /// 设置当前选中的音轨（默认强制打开面板，供测试使用）
    #[cfg(test)]
    pub fn set_selected_track(&mut self, track_idx: usize) {
        self.set_selected_track_with_panel(track_idx, true);
    }

    /// 设置当前选中的音轨（可控制是否强制打开面板）
    ///
    /// `open_panel` 为 `true` 时，在非 Arrangement 模式下强制打开面板（用户手动选轨）；
    /// 为 `false` 时只刷新数据，不改变面板可见性（MIDI 加载等程序化操作）。
    pub fn set_selected_track_with_panel(&mut self, track_idx: usize, open_panel: bool) {
        self.selected_track = track_idx;
        if open_panel && self.route != Route::Arrangement {
            self.panel_visible = true;
        }
    }
    /// 取出并清空待 Root 消费的音轨删除请求
    pub fn take_pending_track_deletion(&mut self) -> Option<usize> {
        self.pending_track_deletion.take()
    }

    /// 取出并清空待 Root 消费的音轨删除元数据缓存
    pub fn take_pending_track_deletion_meta(&mut self) -> Option<PendingTrackDeletionMeta> {
        self.pending_track_deletion_meta.take()
    }

    /// 取出并清空"找回删除音轨"对话框打开请求
    pub fn take_pending_recover_track_dialog(&mut self) -> bool {
        let was_pending = self.pending_recover_track_dialog;
        self.pending_recover_track_dialog = false;
        was_pending
    }

    /// 取出并清空待 Root 消费的音轨端口编辑
    pub fn take_pending_track_port_change(&mut self) -> Option<(usize, u8, u8)> {
        self.pending_track_port_change.take()
    }

    /// 取出并清空待 Root 消费的音轨通道编辑
    pub fn take_pending_track_channel_change(&mut self) -> Option<(usize, u8, u8)> {
        self.pending_track_channel_change.take()
    }

    /// 设置面板右键菜单位置（由 Host 在 process_message 中捕获鼠标位置后调用）
    pub fn set_panel_context_menu_pos(&mut self, x: f32, y: f32) {
        self.panel_context_menu.mouse_pos = Some((x, y));
    }

    /// 设置音轨右键菜单位置（由 Host 在 process_message 中捕获鼠标位置后调用；
    /// 必须先于打开事件：打开处理器只写目标、保留本位置，重复右键即刷新）
    pub fn set_track_context_menu_pos(&mut self, x: f32, y: f32) {
        self.track_context_menu.mouse_pos = Some((x, y));
    }

    /// 分配新的音轨 ID，跳过 `reserved_track_ids` 中已占用的 ID
    ///
    /// 用户需求：删除音轨后保留轨道编号为占用状态，新建音轨不能复用被删除音轨的编号。
    /// 永久销毁 `.lmdeltrack` 文件时通过 `release_reserved_track_id` 释放对应 ID。
    pub(crate) fn allocate_track_id(&mut self) -> usize {
        while self.reserved_track_ids.contains(&self.next_track_id) {
            self.next_track_id += 1;
        }
        let new_id = self.next_track_id;
        self.next_track_id += 1;
        new_id
    }

    /// 永久释放已删除音轨的 ID 占用（销毁 `.lmdeltrack` 后调用）
    ///
    /// 释放后，该 ID 可被新建音轨复用。本方法用于"永久删除"路径；
    /// "恢复"路径不释放 ID（因为音轨重新出现在 sidebar.tracks 中）。
    pub fn release_reserved_track_id(&mut self, id: usize) {
        self.reserved_track_ids.remove(&id);
    }

    /// 标记指定音轨 ID 为已删除占用状态
    pub(crate) fn mark_track_id_reserved(&mut self, id: usize) {
        self.reserved_track_ids.insert(id);
    }
}

impl Default for Sidebar {
    fn default() -> Self {
        Self::new()
    }
}
