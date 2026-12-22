//! 编辑器数据层（结构定义 + 构造 + 测试）
//!
//! 方法实现已拆分为同级子模块：
//! - `automation`：自动化 lane 管理、编辑与导出
//! - `automation_sync`：lane → `document.control_events` 单一权威同步
//! - `cpu_onion_dirty`：CPU 洋葱皮脏区元数据（Step 5a，默认关闭）
//! - `notes`：音符 CRUD、分割、合并、选择框
//! - `history`：Undo/Redo 历史记录

use std::collections::HashSet;
use std::sync::Arc;

use cpu_onion_dirty::CpuOnionDirty;

use lumino_note_core::arrange_selection::ArrangeSelection;
use lumino_note_core::automation::AutomationLane;
use lumino_note_core::history::{History, SnapshotNoteChange};
use lumino_note_core::midi_types::TempoPoint;
use lumino_note_core::note::Note;

pub(crate) mod accessors;
pub(crate) mod async_commit;
mod automation;
mod automation_sync;
mod construct;
pub mod cpu_onion_dirty;
mod history;
mod note_store_ops;
mod notes;
mod reset;
mod tempo;

#[cfg(test)]
mod tests;

/// 协作创建同步条目：`(tick, key, length, velocity, channel, 音轨索引, is_added)`。
/// 按值引用，无全局 ID；`is_added=true` 表示重做（重新添加），`false` 表示撤销（删除）。
pub type CollabCreateSyncEntry = (f32, u16, f32, u8, u8, usize, bool);
/// 协作变换同步条目：`(is_add, tick, key, length, velocity, channel, 音轨索引)`。
pub type CollabTransformSyncEntry = (bool, f32, u16, f32, u8, u8, usize);

/// 编辑器数据
#[derive(Debug)]
pub struct EditorData {
    /// 当前音轨索引
    pub current_track: usize,
    /// 递增版本号，音符数据每次变化时 bump。
    /// 用于 NoteWorker 快照的 Arc 缓存失效检测，避免每帧全量克隆 HashMap。
    pub track_notes_gen: u64,
    /// 非音符事件数据修订号（事件列表等只读派生缓存失效用）。
    ///
    /// 文档装载、自动化/速度/拍号/控制事件写入及 undo/redo 恢复时递增；
    /// 音符编辑由 [`Self::track_notes_gen`] 覆盖，不走本字段。
    pub event_data_gen: u64,
    /// Program Change / 控制事件结构修订号。
    ///
    /// 文档装载、通道改写等会改变 PC 集合/通道的路径递增；
    /// CC/PB 内容编辑不改变该结构，不递增。
    pub pc_index_gen: u64,
    /// 被编辑过的音轨集合（用于协作同步，记录需要广播变更的所有音轨）
    pub edited_tracks: HashSet<usize>,
    /// 最近一次 `track_notes_gen` 变化明确影响的音轨集合（洋葱皮增量判断用）
    ///
    /// - `Some(set)`：本次变化明确只影响这些音轨（如 `mark_current_track_changed`）
    /// - `None`：变化来源未知或影响全部音轨（保守，触发洋葱皮全量重建）
    ///
    /// 洋葱皮只显示「非当前音轨 + 非静音音轨」：当 `Some(set)` 且集合全部落在
    /// 洋葱皮跳过范围内时，`stream_onion_skin_instances` 可豁免全量重建上传，
    /// 避免编辑主音轨（最常见热路径，拖动音符每帧触发）导致其他音轨全量重传。
    pub onion_dirty_tracks: Option<HashSet<usize>>,
    /// CPU 洋葱皮脏区记录开关（默认 `false`）。
    ///
    /// 默认后端是 GPU：无条件记录会让 GPU 用户的拖动/批量编辑白付 `Vec` 分配与
    /// `NoteEvent` 拷贝。由 Host 在切到 CPU 后端时开启、切回 GPU 时关闭并清空
    /// （见 [`Self::set_cpu_onion_dirty_enabled`]）。
    pub cpu_onion_dirty_enabled: bool,
    /// 自上次 CPU 洋葱皮渲染层消费以来的脏区（`None` = 无变化）。
    ///
    /// 与 [`Self::note_delta_events`] 互补：后者只覆盖**当前轨**的 GPU 段内增量，
    /// 本字段覆盖**任意轨**的按值原子变更（含非当前轨，即 CPU 洋葱皮要画的那部分）。
    /// 记录点见 `editor_data/cpu_onion_dirty.rs` 模块头；批量/整轨替换/区间删除
    /// 一律记 [`CpuOnionDirty::full`]。
    pub cpu_onion_dirty: Option<CpuOnionDirty>,
    /// 自上一笔历史入栈以来的按值变更（undo/redo 时挂到快照上）。
    ///
    /// 由 [`Self::record_cpu_onion_change`] 同步积累，与渲染层消费的
    /// [`Self::cpu_onion_dirty`] 分离——后者每帧被 take，历史回放需要保留到
    /// 用户撤销那一刻。超过 [`MAX_CPU_ONION_CHANGES`] 时升级为 full。
    pub(crate) history_pending_changes: Vec<SnapshotNoteChange>,
    /// 待挂历史的脏 tick 区间（单笔变更数超限时仍有局部范围）。
    pub(crate) history_pending_ranges: Vec<(u32, u32)>,
    /// 待挂历史的直接编辑索引区间 `(track, lo, hi)`（闭区间）。
    pub(crate) history_pending_direct: Vec<(usize, usize, usize)>,
    /// 待挂历史的变更是否已无法用逐音符/区间表达。
    pub(crate) history_pending_full: bool,
    /// undo/redo 回放期间置位：内部写路径不得再污染历史待挂变更。
    pub(crate) history_replay: bool,
    /// 直接 `track_notes_mut` 等长编辑的索引提示（当前轨，按记录顺序）。
    ///
    /// 这类写路径没有按值 old/new，但索引稳定；CPU 洋葱皮用上一帧文档快照
    /// 与当前文档按索引差分，避免整份密度金字塔重建。
    pub(crate) cpu_onion_direct_edits: Vec<(usize, usize)>,
    /// 索引提示超过上限时改用索引包围盒 `(track, lo, hi)`，仍不整建。
    pub(crate) cpu_onion_direct_bbox: Option<(usize, usize, usize)>,
    /// 索引提示超过单点上限，已折叠为包围盒。
    pub(crate) cpu_onion_direct_overflow: bool,
    /// 音符唯一权威源（独占所有权，2026-08 单一权威源改造）
    ///
    /// 原 `notes` / `track_notes` 冗余层已删除，音符数据只存在于 `document`。
    /// - 读取：`current_track_notes()` / `track_notes(track_id)`（见 accessors.rs）
    /// - 写入：`insert_note` / `remove_note` / `update_note` / `replace_track_notes`
    /// - tick 精度：UI 编辑用 f32，写回时无损转换（fract==0 → as u32）
    pub document: Option<lumino_midi_model::MidiDocument>,
    /// 撤销/重做历史
    pub history: History,
    /// 异步提交的待完成状态（MoveOp 后台应用）
    pub(crate) pending_commit: Option<async_commit::PendingCommit>,
    /// 撤销/重做（MoveOp）后待广播给协作对端的音符移动。
    ///
    /// `apply_history_entry` 在应用 OperationEntry（音符移动）时填充，
    /// 由 ui-editor 层的 `editor_impl::history` 在 `undo/redo` 成功后 drain 并
    /// 发射 `LocalNoteMoved` 同步事件。这样撤销/重做也能让远端（B 客户端）保持一致，
    /// 否则 B 端在撤销后本地坐标与 A 端失同步，下一次操作在 B 端 0/N 失配。
    /// 元组：(参照 tick, 参照 key, tick 偏移, key 偏移, 音轨索引)——按值引用，
    /// 操作者标识由信封 `user_id + timestamp` 承载。
    pub(crate) pending_collab_move_sync: Vec<(f32, u16, f32, i16, usize)>,
    /// 撤销/重做（CreateOp）后待广播给协作对端的音符创建/删除。
    ///
    /// `apply_history_entry` 在应用 CreateEntry（音符创建日志）时填充：
    /// - undo（inverse=true）：本地按值删除被创建音符，此处记录为「待删除」，
    ///   由 ui-editor 层发射 `LocalNoteDeleted`，否则 B 端会残留该音符。
    /// - redo（inverse=false）：本地重新插入，此处记录为「待添加」，
    ///   由 ui-editor 层发射 `LocalNoteAdded`。
    ///
    /// 元组：(音符全局唯一 ID, tick, key, length, velocity, channel, 音轨索引, is_added)
    /// `is_added=true` 表示重做（重新添加），`false` 表示撤销（删除）。
    pub(crate) pending_collab_create_sync: Vec<CollabCreateSyncEntry>,
    /// 变换类操作（移调 / 翻转 / 变速 / 批量编辑含力度）后待广播给协作对端的音符增删。
    ///
    /// 这些操作直接改 document 当前轨并推**整轨快照**历史（`HistoryEntry::Snapshot`），
    /// 既不在前向应用发射同步事件，也不在 undo/redo 回放时广播——导致 B 端永久失同步
    /// （用户报告：「A 用变速工具后 B 端音符状态不同步」）。本队列以「删除旧 + 添加新」
    /// 的语义复用已修复的 `LocalNoteDeleted`/`LocalNoteAdded` 通道（最稳、覆盖全部字段）：
    /// - 前向：变换函数内逐音符捕获旧/新状态，push `(Delete 旧, Add 新)`；
    /// - undo/redo：`apply_history_entry` 的 Snapshot 分支对整轨做「全删旧 + 全加新」对账。
    ///
    /// 元组：`(is_add, 音符全局唯一 ID, tick, key, length, velocity, channel, 音轨索引)`
    /// `is_add=true` 表示 `LocalNoteAdded`，`false` 表示 `LocalNoteDeleted`。
    pub(crate) pending_collab_transform_sync: Vec<CollabTransformSyncEntry>,
    /// 协作同步开关（默认关闭）。
    ///
    /// `true` 时 undo/redo 与变换类操作会构建 `pending_collab_*` 广播数据
    /// （快照分支含整轨 O(N) id 对账），供连接中的协作会话消费；
    /// `false` 时跳过全部广播数据构建——未连接协作时这些数据被消费端
    /// （Runner `is_connected` 短路）立即丢弃，纯属浪费。
    ///
    /// 由上层在协作房间创建/加入时开启、断开/失败时关闭（见 Runner 协作事件处理）。
    collab_sync_enabled: bool,
    /// 自动化 lane 列表。`Arc` 使撤销快照可 O(1) 共享未修改的 lane；
    /// 修改 lane 前必须经 `Arc::make_mut`（见 editor_data/automation.rs）。
    /// lane 数量通常 ≤50，`Vec` 索引写 O(1)。
    ///
    /// CC/PB 的**唯一权威**是 `document.control_events`；lane 是编辑态
    /// （形状/贝塞尔柄/RPN 目标 + UI 与实时播放采样），任何改写都必须经
    /// [`Self::sync_automation_to_document`] 写回权威（契约见 `automation_sync.rs`）。
    pub automation_lanes: Vec<Arc<AutomationLane>>,
    /// 速度变化点列表
    pub tempo_points: Vec<TempoPoint>,
    /// 拍号变化列表（tick, 分子, 分母）。分母为人类可读值，如 4、8。
    pub time_signatures: Vec<(u32, u8, u8)>,
    /// 工程走带视图的选择范围
    pub arrange_selection: ArrangeSelection,
    /// 主音轨 GPU 增量事件队列（自上次 UI 消费以来的编辑操作）
    ///
    /// 卷帘编辑增量（2026-08-05）：等长修改操作（拖动/变速/翻转/批量编辑）在
    /// 数据层 API 内记录索引级增量事件，UI 层每帧消费并转 `NoteEvent` 增量发送，
    /// 避免每帧全量重建上传可见音符。
    ///
    /// 索引语义：`start_index` 基于「前序事件已应用后的 notes 状态」，
    /// 事件按记录顺序应用，GPU buffer 顺序与 notes 顺序一致。
    pub note_delta_events: Vec<NoteDeltaEvent>,
    /// 是否有「未记录事件」的当前音轨变化（散改/undo/加载/切轨）
    ///
    /// `true` = 渲染层必须全量兜底重建（事件队列不可信）。由 `mark_*` 默认置位，
    /// 事件记录 API 在记录完成后显式清除（见 `record_update_ranges`）。
    pub note_delta_dirty: bool,
    /// 当前轨**结构性**变化且无段内增量事件（批量插入/删除、undo 整轨替换）。
    ///
    /// 与 [`Self::note_delta_dirty`] 的区别：后者重建**所有**音轨的全量会话
    /// （19.2M 轨粘贴实测 ~1s：CPU 构建 5200W 实例 + ~900MB GPU 上传）；
    /// 本标记只让渲染层以单轨 `TrackDelta` 重建**当前轨段**
    /// （同场景 ~200ms：构建 2000W 实例 + ~400MB 上传）。
    /// 渲染层消费后清零；主轨段内事件增量（`note_delta_events`）优先，二者互斥。
    pub main_track_struct_dirty: bool,
    /// 非当前轨的待同步区间删除（批量删除增量路径，UI 层每帧消费）。
    ///
    /// 每项 `(track_id, ranges)`：`ranges` 为段内 `(index, count)` 降序列表
    /// （语义同 [`NoteDeltaEvent::RemoveAt`]），渲染侧据此做区间级删除
    /// （`TrackRemoveRanges`），**替代整轨 `TrackDelta` 重建**——
    /// 多轨批量删除不再逐轨全量构建实例（大工程下等于全工程重建）。
    ///
    /// 当前轨的区间删除走 `note_delta_events`（主轨段内事件通道），不入此队列。
    pub pending_track_remove_ranges: Vec<(usize, Vec<(usize, usize)>)>,
    /// 视觉位置 → 文档音轨索引 映射
    ///
    /// `track_visual_order[i]` 返回视觉位置 i 对应的文档音轨索引；
    /// 侧边栏拖动排序后由 `Root::sync_track_visual_order` 同步更新，
    /// 映射缺失时消费方回退恒等映射（`document_track_at` 兜底），
    /// 保证未初始化/部分同步状态下不会越界。
    pub track_visual_order: Vec<usize>,
    /// 工程是否相对「上次保存/加载」发生了未保存的更改。
    ///
    /// 用于关闭工程 / 打开另一个工程 / 退出软件前弹出「是否保留未保存的更改」
    /// 确认对话框。所有修改音符数据的入口（见 `mark_modified` 与各 `mark_*`/
    /// `insert_*`/`remove_*`/`replace_*`/`undo`/`redo`/`set_tempo_points`/
    /// `set_time_signatures`）都会置位；保存完成 / 加载新文件 / 新建 / 关闭工程
    /// 时由 Host 调用 `mark_project_clean` 复位。
    pub modified: bool,
}

/// 重排受影响区间转发为增量事件时的分块上限（音符数）。
///
/// 1M 音符 × 16B（`NoteInstance`）= 16MB/块，与渲染侧设备内搬移块
/// （`GpuNoteBuffer::move_range` 的 `MOVE_BLOCK`）一致；同时约束
/// 生产者侧单条 `UpdateRange` 的瞬时内存与消费者侧单条消息大小。
pub(crate) const REORDER_SPAN_CHUNK: usize = 1 << 20;

/// 主音轨 GPU 增量事件（数据层 → UI 渲染层）
///
/// 仅支持**等长**修改（不增删音符）：拖动/变速/翻转/批量编辑。
/// 增删音符、undo/redo、切轨、未知变化走 `note_delta_dirty` 全量兜底——
/// 等长修改是卷帘高频热路径（拖动每帧），增量收益最大。
#[derive(Debug, Clone)]
pub enum NoteDeltaEvent {
    /// 等长区间更新：从 `start_index` 起逐个替换为 `notes` 中的音符
    ///
    /// `notes` 顺序 = notes 索引顺序（连续区间）。合并连续索引后生成。
    UpdateRange {
        /// 替换起始索引
        start_index: usize,
        /// 用于替换的音符序列
        notes: Vec<Note>,
    },
    /// 在指定索引处插入单个音符（保持 notes 升序索引语义）
    InsertAt {
        /// 插入位置索引
        index: usize,
        /// 待插入的音符
        note: Note,
    },
    /// 从指定索引起删除连续 `count` 个音符（保持 notes 升序索引语义）
    RemoveAt {
        /// 删除起始索引
        index: usize,
        /// 删除的音符数量
        count: usize,
    },
}

// `impl Default` / `impl EditorData` 分散在子模块中：
// - `construct` — new() + Default
// - `reset` — reset()
// - `accessors` — mark_track_notes_changed, visual_position_of, current_track_notes
// - `automation` — automation lane 操作
// - `notes` — 音符 CRUD
// - `history` — Undo/Redo
// - `note_store_ops` — NoteStore 集成操作
