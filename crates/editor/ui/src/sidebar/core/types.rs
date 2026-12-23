//! 侧边栏核心数据类型
//!
//! 包含常量、分组系统配置（`GroupSubState` / `RouteConfig` / `ROUTES`）、
//! 音轨元数据（`Track`）与各类上下文菜单状态。

use crate::resources::icon;
use lumino_ui_core::geom::Color;
use std::collections::HashMap;

use super::{GroupId, Route};

/// 路由栏宽度（固定）
pub const ROUTE_BAR_WIDTH: f32 = 48.0;
/// 面板默认宽度
pub const DEFAULT_PANEL_WIDTH: f32 = 200.0;
/// 面板最小宽度
pub const MIN_PANEL_WIDTH: f32 = 150.0;
/// 面板最大宽度
pub const MAX_PANEL_WIDTH: f32 = 900.0;
/// 调整大小手柄宽度
pub const RESIZE_HANDLE_WIDTH: f32 = 6.0;

// ─── 分组系统 ───

/// 分组子按钮状态（切换分组时保存/恢复）
#[derive(Debug, Clone)]
pub struct GroupSubState {
    pub panel_visible: bool,
    pub panel_route: Route,
    pub automation_panel_visible: bool,
}

impl Default for GroupSubState {
    fn default() -> Self {
        Self {
            panel_visible: false,
            panel_route: Route::File,
            automation_panel_visible: false,
        }
    }
}

/// 路由配置项（路由栏中的组父按钮或路由项）
#[derive(Debug, Clone)]
pub enum RouteConfig {
    /// 组父按钮（定义分组，带颜色指示）
    GroupParent {
        /// 分组标识
        group: GroupId,
        /// 图标
        icon: icon::Icon,
    },
    /// 路由项（可关联到某个组作为子按钮）
    Item {
        /// 路由
        route: Route,
        /// 图标
        icon: icon::Icon,
        /// 所属分组（None 表示不属于任何组）
        group: Option<GroupId>,
    },
    /// 弹性间距
    Space,
}

/// 路由栏的全部路由配置（9 项）
pub const ROUTES: [RouteConfig; 9] = [
    // ── 钢琴卷帘组（红色） ──
    RouteConfig::GroupParent {
        group: GroupId::PianoRoll,
        icon: icon::Keys,
    },
    RouteConfig::Item {
        route: Route::File,
        icon: icon::FolderTree,
        group: Some(GroupId::PianoRoll),
    },
    RouteConfig::Item {
        route: Route::Automation,
        icon: icon::WaveForm,
        group: Some(GroupId::PianoRoll),
    },
    // ── 工程走带组（绿色） ──
    RouteConfig::GroupParent {
        group: GroupId::Project,
        icon: icon::Arrangement,
    },
    // ── 播放器组（黄色） ──
    RouteConfig::GroupParent {
        group: GroupId::Waterfall,
        icon: icon::PlayCircle,
    },
    // ── 渲染组（蓝色） ──
    RouteConfig::GroupParent {
        group: GroupId::Renderer,
        icon: icon::Download,
    },
    RouteConfig::Item {
        route: Route::VideoExport,
        icon: icon::VideoCamera,
        group: Some(GroupId::Renderer),
    },
    RouteConfig::Item {
        route: Route::AudioExport,
        icon: icon::MusicNote,
        group: Some(GroupId::Renderer),
    },
    // ── 弹性空间 ──
    RouteConfig::Space,
];

// ─── 音轨数据 ───

/// 左侧栏 egui 音轨模型缓存（`tracks` 修改代次 + 共享快照）。
///
/// 25k 轨的大工程下，`Sidebar::egui_model` 每帧都要产出 `SidebarModel`；
/// 若每帧重新克隆 25k 个 `SidebarTrack`（含两个 String），仅模型装配就
/// 耗时 ~2.2 ms/帧。这里按 `(tracks 修改代次, selected_track, renaming_track)`
/// 复用同一份 `Arc` 快照（P1→P4：内容指纹改为代次比较，O(1)/帧）。
/// 同时缓存静音音轨 id 列表（`muted_revision` 键），供洋葱皮 / CPU 洋葱皮
/// 每帧查询，避免重复遍历 25k 轨。
#[derive(Default)]
pub(crate) struct EguiTracksCache {
    /// 上次构建音轨模型时的 `tracks` 修改代次。
    pub(crate) tracks_revision: u64,
    /// 上次构建音轨模型时的选中轨索引。
    pub(crate) selected_track: usize,
    /// 上次构建音轨模型时的重命名态（None 时不分配，比较即内容比较）。
    pub(crate) renaming_track: Option<(usize, String)>,
    /// 共享音轨模型快照；`SidebarModel::tracks` 直接克隆该 Arc。
    pub(crate) tracks: std::sync::Arc<Vec<lumino_ui_egui::chrome::SidebarTrack>>,
    /// 缓存是否已建立（首次构建前为 false）。
    pub(crate) valid: bool,
    /// 静音轨 id 缓存对应的 `tracks` 修改代次。
    pub(crate) muted_revision: u64,
    /// 静音轨 id 缓存（升序）。
    pub(crate) muted_ids: Vec<usize>,
    /// 静音轨缓存是否已建立。
    pub(crate) muted_valid: bool,
}

/// 音轨元数据
#[derive(Debug, Clone)]
pub struct Track {
    /// 音轨 ID
    pub id: usize,
    /// 音轨名称
    pub name: String,
    /// MIDI 端口（产品上限 `PORT_CHOICES = 16`，0-15 → A-P，越界钳制；
    /// 字母映射函数兼容到 Z，与 yinhe 一致）
    pub port: u8,
    /// MIDI 通道（0-15）
    pub channel: u8,
    /// 显示标签：`{端口字母}{通道号+1:02}`，如 A01（port=0, ch=0）
    pub display_label: String,
    /// 是否为指挥轨
    pub is_conductor: bool,
    /// 是否允许删除
    pub can_delete: bool,
    /// 是否静音
    pub is_muted: bool,
    /// 是否 Solo
    pub is_soloed: bool,
    /// 选项卡颜色（None 表示使用默认颜色）
    pub color: Option<Color>,
}

/// 音轨列表（带修改代次 `revision`）。
///
/// 侧栏模型缓存 / 静音集合缓存以 `revision` 判定失效，**不再每帧哈希 25k 轨**：
/// - 任何 `DerefMut` / `IndexMut` / `iter_mut` / `for t in &mut tracks` 都自增
///   `revision`——字段赋值（`tracks[i].name = ...`）、`push` / `insert` / `pop` /
///   `sort*` / `clear` / `retain` 等原地修改全部覆盖，无需逐点埋点；
/// - 只读访问走 `Deref`（`len` / `iter` / 索引读 / `for t in &tracks`），零开销。
///
/// 代次只增不减（`u64` 回绕在工程生命周期内不可达；缓存比较 `==`）。
#[derive(Debug, Clone, Default)]
pub struct TrackList {
    items: Vec<Track>,
    revision: u64,
}

impl TrackList {
    /// 修改代次（缓存失效键）；只读访问不会改变它。
    #[inline]
    pub(crate) fn revision(&self) -> u64 {
        self.revision
    }

    #[inline]
    fn bump(&mut self) {
        self.revision = self.revision.wrapping_add(1);
    }
}

impl From<Vec<Track>> for TrackList {
    fn from(items: Vec<Track>) -> Self {
        Self { items, revision: 0 }
    }
}

impl std::ops::Deref for TrackList {
    type Target = Vec<Track>;

    #[inline]
    fn deref(&self) -> &Self::Target {
        &self.items
    }
}

impl std::ops::DerefMut for TrackList {
    #[inline]
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.bump();
        &mut self.items
    }
}

impl<'a> IntoIterator for &'a TrackList {
    type Item = &'a Track;
    type IntoIter = std::slice::Iter<'a, Track>;

    #[inline]
    fn into_iter(self) -> Self::IntoIter {
        self.items.iter()
    }
}

impl<'a> IntoIterator for &'a mut TrackList {
    type Item = &'a mut Track;
    type IntoIter = std::slice::IterMut<'a, Track>;

    #[inline]
    fn into_iter(self) -> Self::IntoIter {
        self.bump();
        self.items.iter_mut()
    }
}

/// 混音台单条音轨的音频域参数。
///
/// - `gain`：线性增益（1.0 = 0 dB），负数按 0 处理。
/// - `pan`：声像，∈ [-1, 1]，0 = 居中（-1 = 全左，1 = 全右）。
///
/// 注意：静音/独奏仍由 `Track.is_muted / is_soloed` 作为单一来源，
/// 此处仅承载增益与声像这两项混音台专有参数，避免污染文档音轨元数据。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StripParams {
    pub gain: f32,
    pub pan: f32,
}

impl Default for StripParams {
    fn default() -> Self {
        Self {
            gain: volume_to_gain(MIXER_DEFAULT_VOLUME),
            pan: 0.0,
        }
    }
}

/// 混音台音量采用 MIDI 风格 0..=127 整数刻度：127 对应 0 dB（引擎增益 1.0），
/// 100 为出厂默认，0 为静音。UI 推子与标尺均以此刻度为基准。
pub const MIXER_MAX_VOLUME: u8 = 127;
/// 混音台音量出厂默认（= 约 0.787 引擎增益）
pub const MIXER_DEFAULT_VOLUME: u8 = 100;

/// 音量(0..=127) → 引擎增益(0.0..=1.0，127 对应 0 dB)
pub fn volume_to_gain(volume: u8) -> f32 {
    volume as f32 / MIXER_MAX_VOLUME as f32
}

/// 引擎增益 → 音量(0..=127)，超出范围夹紧
pub fn gain_to_volume(gain: f32) -> u8 {
    (gain * MIXER_MAX_VOLUME as f32)
        .round()
        .clamp(0.0, MIXER_MAX_VOLUME as f32) as u8
}

/// 混音台状态：以音轨 ID 为键的增益/声像表。
///
/// 与 `Sidebar.tracks` 一一对应（按音轨 ID 索引）。某音轨缺失条目时
/// 视为默认值（`StripParams::default()`）。
#[derive(Debug, Clone, Default)]
pub struct MixerState {
    pub strips: HashMap<usize, StripParams>,
}

impl MixerState {
    /// 读取某音轨的混音参数（缺失则返回默认）。
    pub fn get(&self, id: usize) -> StripParams {
        self.strips.get(&id).copied().unwrap_or_default()
    }

    /// 设置某音轨增益（保留声像），负数按 0 处理。
    pub fn set_gain(&mut self, id: usize, gain: f32) {
        let mut params = self.get(id);
        params.gain = gain.max(0.0);
        self.strips.insert(id, params);
    }

    /// 设置某音轨声像（保留增益），超出 [-1,1] 自动夹紧。
    pub fn set_pan(&mut self, id: usize, pan: f32) {
        let mut params = self.get(id);
        params.pan = pan.clamp(-1.0, 1.0);
        self.strips.insert(id, params);
    }

    /// 移除某音轨的混音参数（音轨删除时调用，避免孤儿条目）。
    pub fn remove(&mut self, id: usize) {
        self.strips.remove(&id);
    }
}

/// 待删除音轨的元数据缓存
///
/// 用户在音轨选项卡右键菜单点击"删除"时，sidebar 立即从 `tracks` 中
/// 移除入口并设置 `pending_track_deletion = Some(id)`。由于移除后无法再
/// 从 `tracks` 中查询音轨元数据（名称/port/channel/原位置索引），
/// 这里在移除前缓存一份，供 Root 构造 `TrackDeletionPayload` 时使用。
#[derive(Debug, Clone)]
pub struct PendingTrackDeletionMeta {
    pub track_name: String,
    pub port: u8,
    pub channel: u8,
    /// 在 sidebar.tracks 中的原始位置索引（移除前的位置）
    pub original_index: usize,
}

/// 音轨选项卡右键菜单状态
#[derive(Debug, Clone, Default)]
pub struct TrackContextMenuState {
    /// 当前菜单关联的音轨 ID（None 表示菜单未打开）
    pub target_track_id: Option<usize>,
    /// 菜单打开时的鼠标位置（窗口逻辑坐标，Host 在打开前捕获；
    /// 菜单落点 = 该位置东南 16px，与钢琴卷帘右键菜单一致）
    pub mouse_pos: Option<(f32, f32)>,
}

/// 音轨列表面板空白区域右键菜单状态
#[derive(Debug, Clone, Default)]
pub struct PanelContextMenuState {
    /// 当前菜单是否打开
    pub is_open: bool,
    /// 菜单打开时的鼠标位置（窗口逻辑坐标，用于定位菜单）
    pub mouse_pos: Option<(f32, f32)>,
}

impl PanelContextMenuState {
    /// 清除菜单状态
    pub fn reset(&mut self) {
        self.is_open = false;
        self.mouse_pos = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_strip_params_default() {
        let s = StripParams::default();
        // 默认音量为 100/127（MIDI 风格，默认 100），对应引擎增益 ≈ 0.7874。
        assert!((s.gain - 100.0 / 127.0).abs() < 1e-6);
        assert_eq!(s.pan, 0.0);
    }

    #[test]
    fn test_volume_gain_roundtrip() {
        assert_eq!(gain_to_volume(volume_to_gain(127)), 127);
        assert_eq!(gain_to_volume(volume_to_gain(100)), 100);
        assert_eq!(gain_to_volume(volume_to_gain(0)), 0);
        // 超出范围夹紧
        assert_eq!(gain_to_volume(2.0), 127);
        assert_eq!(gain_to_volume(-1.0), 0);
    }

    #[test]
    fn test_mixer_get_default_when_absent() {
        let mixer = MixerState::default();
        assert_eq!(mixer.get(42), StripParams::default());
    }

    #[test]
    fn test_mixer_set_gain_clamps_negative() {
        let mut mixer = MixerState::default();
        mixer.set_gain(1, -0.5);
        assert_eq!(mixer.get(1).gain, 0.0);
        mixer.set_gain(1, 2.0);
        assert_eq!(mixer.get(1).gain, 2.0);
    }

    #[test]
    fn test_mixer_set_pan_clamps_range() {
        let mut mixer = MixerState::default();
        mixer.set_pan(2, 5.0);
        assert_eq!(mixer.get(2).pan, 1.0);
        mixer.set_pan(2, -9.0);
        assert_eq!(mixer.get(2).pan, -1.0);
        mixer.set_pan(2, 0.3);
        assert_eq!(mixer.get(2).pan, 0.3);
    }

    #[test]
    fn test_mixer_set_gain_keeps_pan() {
        let mut mixer = MixerState::default();
        mixer.set_pan(3, -0.7);
        mixer.set_gain(3, 0.5);
        let strip = mixer.get(3);
        assert_eq!(strip.gain, 0.5);
        assert_eq!(strip.pan, -0.7);
    }

    #[test]
    fn test_mixer_remove() {
        let mut mixer = MixerState::default();
        mixer.set_gain(7, 0.25);
        assert_eq!(mixer.get(7).gain, 0.25);
        mixer.remove(7);
        assert_eq!(mixer.get(7), StripParams::default());
    }

    fn track_for_list(id: usize) -> Track {
        Track {
            id,
            name: format!("Track{id}"),
            port: 0,
            channel: 0,
            display_label: format!("A{id:02}"),
            is_conductor: false,
            can_delete: true,
            is_muted: false,
            is_soloed: false,
            color: None,
        }
    }

    /// `TrackList` 的任何可变借用都递增代次；只读访问不变（缓存失效键的唯一依据）。
    #[test]
    fn track_list_revision_tracks_every_mutation_path() {
        let mut list = TrackList::from(vec![track_for_list(1), track_for_list(2)]);
        assert_eq!(list.revision(), 0);
        // 只读访问：不 bump
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].id, 1);
        assert_eq!(list.iter().count(), 2);
        let read_only = (&list).into_iter().count();
        assert_eq!(read_only, 2);
        assert_eq!(list.revision(), 0, "只读访问不得使缓存失效");

        // 索引可变写（`tracks[i].field = ...` 的常见路径）
        list[0].name = "Renamed".to_owned();
        let after_index = list.revision();
        assert_eq!(after_index, 1, "索引可变赋值必须递增代次");

        // push / iter_mut / for &mut / sort / retain 逐条覆盖
        list.push(track_for_list(3));
        assert_eq!(list.revision(), after_index + 1, "push 必须递增代次");
        let after_push = list.revision();
        for track in list.iter_mut() {
            track.is_soloed = true;
        }
        assert_eq!(list.revision(), after_push + 1, "iter_mut 必须递增代次");
        let after_iter_mut = list.revision();
        for track in &mut list {
            track.is_muted = false;
        }
        assert_eq!(list.revision(), after_iter_mut + 1, "for &mut 必须递增代次");
        let after_for_mut = list.revision();
        list.sort_by_key(|track| std::cmp::Reverse(track.id));
        assert_eq!(list.revision(), after_for_mut + 1, "sort 必须递增代次");
        let after_sort = list.revision();
        list.retain(|track| track.id != 2);
        assert_eq!(list.revision(), after_sort + 1, "retain 必须递增代次");
        assert_eq!(list.len(), 2);
    }
}
