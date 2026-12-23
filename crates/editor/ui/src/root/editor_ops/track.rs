//! 编辑器操作 - 音轨管理
//!
//! 2026-08 单一权威源改造：音符数据唯一权威是 `EditorData.document`，
//! 加载/删除/恢复音轨直接整轨替换 document（`replace_track_notes`）。
//!
//! 子模块组织（保持本文件 ≤600 行）：
//! - `deletion`: 音轨删除/找回/恢复（转发 Runner、缓存写入、恢复流程）

use crate::root::Root;
use lumino_midi_loader::NoteEvent;

mod channel;
mod deletion;
mod port;
mod visibility;

impl Root {
    /// 更新音轨列表（从 MIDI 导入）
    /// track_infos: (track_index, track_name, note_count, channel, port)
    pub fn update_tracks(&mut self, track_infos: &[(usize, Option<String>, u64, u8, u8)]) {
        self.sidebar.update_tracks_from_midi(track_infos);
        // 同步视觉位置到文档音轨索引的映射
        // sidebar.tracks 的顺序就是视觉位置，每个 track.id 是文档音轨索引
        self.sync_track_visual_order();
    }

    /// 同步视觉位置 → 文档音轨索引 映射（`track_visual_order`）
    ///
    /// 侧边栏音轨顺序（视觉顺序）变化时调用：拖拽排序、新增音轨、删除音轨、
    /// 恢复音轨。映射用于走带交互层把视觉位置（行索引）转换为 document
    /// 音轨索引，保证排序后点击/框选/移动/擦除/切割落在正确的音轨上。
    ///
    /// 幂等，O(n)。仅在音轨结构变化时调用（避免每帧 6 万轨开销）。
    pub fn sync_track_visual_order(&mut self) {
        self.editor.editor_state.data.track_visual_order =
            self.sidebar.tracks.iter().map(|t| t.id).collect();
    }

    /// 设置编辑器总 ticks
    pub fn set_total_ticks(&mut self, total_ticks: f32) {
        self.editor.editor_state.set_total_ticks(total_ticks as u32);
        // 同步到走带视图（影响横向滚动最大长度）
        self.arrangement_view.viewport.total_ticks = total_ticks as u32;
    }

    /// 设置每四分音符的时钟数（PPQ）
    pub fn set_ppq(&mut self, ppq: u16) {
        self.editor.editor_state.set_ppq(ppq);
        // 同步到单一权威源 document 的 division，保证保存/导出工程时
        // 写入用户设置的 PPQ（此前只更新视图状态，工程文件永远落盘旧值 480）。
        if let Some(doc) = self.editor.editor_state.data.document.as_mut() {
            doc.division = ppq;
        }
        // 按用户当前选择的精度换算 tick，而非无条件重置为四分音符（PPQ）。
        // 旧逻辑每次都把 data 层 snap_precision 硬编码为 ppq，导致：
        //   1) 默认状态下 UI 显示"全音符"而实际吸附是四分音符；
        //   2) 用户手动切换精度后，一旦变更 PPQ，精度会被悄悄改回四分音符。
        // 自定义精度是用户明确指定的绝对 tick 值，PPQ 变更时保持不变。
        if let lumino_core::SnapSpec::Custom { ticks } = self.toolbar.snap_spec {
            // 旧 Custom 是绝对 tick：PPQ 变更时保持原值。
            self.editor.set_snap_precision(ticks as f32);
        } else {
            let spec = self.toolbar.snap_spec;
            let precision_ticks = spec.ticks(ppq) as f32;
            self.editor.set_snap_spec(spec);
            self.editor.set_default_note_length(precision_ticks);
        }
        // 同步到走带视图（影响网格线定位）
        self.arrangement_view.viewport.ppq = ppq;
        // PPQ 变更直接影响小节/拍线位置，必须立即失效网格和标尺缓存
    }

    /// 加载音符到编辑器（整轨替换 document 当前轨）
    /// notes: (tick, key, length, velocity, channel)
    pub fn load_notes(&mut self, notes: &[(f32, u8, f32, u8, u8)]) {
        let track_idx = self.editor.editor_state.data.current_track;
        let events: Vec<NoteEvent> = notes
            .iter()
            .map(|&(tick, key, length, velocity, channel)| {
                NoteEvent::new(
                    tick.max(0.0) as u32,
                    (tick + length).max(0.0) as u32,
                    key,
                    velocity,
                    channel,
                )
            })
            .collect();
        self.editor
            .editor_state
            .data
            .replace_track_notes(track_idx, events);
        // 精确记录受影响音轨（洋葱皮事件级增量）
        self.editor
            .editor_state
            .data
            .mark_track_notes_changed_for(Some(std::collections::HashSet::from([track_idx])));
        self.editor.mark_notes_changed();
    }

    /// 确保 document 包含 sidebar 中全部音轨（新建音轨后同步扩展，幂等）
    ///
    /// 2026-08 修复：`AddTrack` 等只更新 `sidebar.tracks`（UI 列表），
    /// `MidiDocument.notes` 未同步扩轨，新音轨 `insert_note` 越界静默返回
    /// false——音符被丢弃（"只能在第一个音轨放置音符"）。本方法遍历 sidebar
    /// 音轨 id 逐轨 `ensure_track`，保证 document 轨数 ≥ sidebar 最大 id。
    pub fn ensure_sidebar_tracks_in_document(&mut self) {
        let ids: Vec<usize> = self.sidebar.tracks.iter().map(|t| t.id).collect();
        let data = &mut self.editor.editor_state.data;
        for id in ids {
            data.ensure_track(id);
        }
        tracing::debug!(
            "Root: document 音轨已同步（sidebar {} 轨）",
            self.sidebar.tracks.len()
        );
    }

    /// 把 document 中超出 sidebar 的音轨同步追加进 sidebar（幂等，只向后追加）
    ///
    /// `ensure_sidebar_tracks_in_document` 的反向：画刷 √ 时默认层超轨会
    /// 在 document 尾部自动建轨（见 ui-editor `write_brush_pending_notes`），
    /// 本方法把这些新轨按 id 升序补进 sidebar 尾部并同步视觉映射，
    /// 否则新轨音符落在侧栏看不见的轨上。只从现有最大 id 之后追加，
    /// 不填中间空缺：中间缺失的 id 是已删音轨的留位（`reserved_track_ids`），
    /// 复活到尾部会与删除/恢复语义打架。
    ///
    /// `next_track_id` 同步抬高，避免下一次手动加轨复用刚建好的 id 撞号。
    pub(crate) fn sync_sidebar_tracks_from_document(&mut self) {
        let doc_count = self
            .editor
            .editor_state
            .data
            .document
            .as_ref()
            .map(|d| d.track_count())
            .unwrap_or(0);
        let Some(max_id) = self.sidebar.tracks.iter().map(|t| t.id).max() else {
            return;
        };
        let start = max_id + 1;
        if start >= doc_count {
            return;
        }
        for id in start..doc_count {
            // 新轨字段口径与 `ensure_collab_track` 的 document 驱动追加一致
            self.sidebar.tracks.push(crate::sidebar::Track {
                id,
                name: format!("Track {}", id),
                port: 0,
                channel: 0,
                display_label: format!("A{:02}", (id + 1).min(16)),
                is_conductor: false,
                can_delete: true,
                is_muted: false,
                is_soloed: false,
                color: None,
            });
            self.sidebar.next_track_id = self.sidebar.next_track_id.max(id + 1);
        }
        self.sync_track_visual_order();
        tracing::debug!(
            "Root: sidebar 已同步 document 新音轨（{} → {} 轨）",
            start,
            self.sidebar.tracks.len()
        );
    }

    /// 设置当前音轨
    ///
    /// `open_panel` 控制是否在非 Arrangement 模式下强制打开侧边栏面板：
    /// - `true`：用户手动选轨时，确保面板打开以显示选中音轨
    /// - `false`：MIDI 加载等程序化操作，只刷新数据不强制弹出 UI
    pub fn set_current_track(&mut self, track_idx: usize, open_panel: bool) {
        self.sidebar
            .set_selected_track_with_panel(track_idx, open_panel);
        self.editor.switch_to_track(track_idx);
        self.update_playback_notes();

        // Conductor 轨道自动进入 Tempo 模式，普通轨道切回 Velocity。
        // 按 id 查找（拖动排序后 conductor 可能不在首位）
        let is_conductor = self
            .sidebar
            .tracks
            .iter()
            .find(|t| t.id == track_idx)
            .is_some_and(|t| t.is_conductor);
        let panel = &mut self.editor.velocity_panel;
        if is_conductor {
            if !matches!(panel.edit_mode, crate::editor::velocity::EditMode::Tempo) {
                panel.edit_mode = crate::editor::velocity::EditMode::Tempo;
                tracing::debug!("Root: Conductor 轨道 → Tempo 编辑模式");
            }
        } else if matches!(panel.edit_mode, crate::editor::velocity::EditMode::Tempo) {
            panel.edit_mode = crate::editor::velocity::EditMode::Velocity;
            tracing::debug!("Root: 普通轨道 → Velocity 编辑模式");
        }
    }

    /// 加载指定音轨的音符到编辑器（用于 MIDI 文件，整轨替换 document）
    pub fn load_track_notes(
        &mut self,
        track_idx: usize,
        notes: &[lumino_midi_loader::TrackNoteView],
    ) {
        let events: Vec<NoteEvent> = notes
            .iter()
            .map(|n| {
                NoteEvent::new(
                    n.start_tick.max(0.0) as u32,
                    (n.start_tick + n.length).max(0.0) as u32,
                    n.key,
                    n.velocity,
                    n.channel,
                )
            })
            .collect();
        self.editor
            .editor_state
            .data
            .replace_track_notes(track_idx, events);
        // 精确记录受影响音轨（洋葱皮事件级增量）
        self.editor
            .editor_state
            .data
            .mark_track_notes_changed_for(Some(std::collections::HashSet::from([track_idx])));

        self.editor.editor_state.data.current_track = track_idx;
        self.editor.mark_notes_changed();
        self.update_playback_notes();
    }

    /// 添加远程音轨（来自协作同步）
    pub fn add_remote_track(&mut self, track_idx: usize) {
        // 2026-08 修复：按对端索引补齐本地 document 与侧边栏（含中间缺失索引），
        // 使两方音轨数量不一致时也能正确对齐——否则后续音符操作会落到错误/缺失
        // 音轨（音轨错位），或在 insert_note 越界时静默丢弃（与 AddTrack 同类问题）。
        self.ensure_collab_track(track_idx);
        tracing::info!("协作: 已按对端索引补齐音轨 - track_index={}", track_idx);
    }
}
