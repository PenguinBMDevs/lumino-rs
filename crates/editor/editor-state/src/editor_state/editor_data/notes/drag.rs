//! 音符拖动流式应用与绘制完成（自 `notes.rs` 拆分，保持各文件 ≤600 行）

use super::super::cpu_onion_dirty::MAX_CPU_ONION_CHANGES;
use super::DragState;
use super::EditorData;
use super::Note;
use lumino_midi_model::NoteEvent;
use lumino_note_core::history::CreateOp;

impl EditorData {
    /// 流式应用拖动状态到当前音轨。
    ///
    /// 只修改 `drag_state` 选中的音符（直接改 document 当前轨）。
    /// 返回实际被修改的音符数。
    ///
    /// CPU 洋葱皮（开启时）：记录**有界**的 old/new 原子变更（≤
    /// [`MAX_CPU_ONION_CHANGES`] 条），让总览密度走增量而不是整建；超过上限
    /// 直接记整帧兜底。只为密度服务，不改动拖动/重排/内存处理本身。
    pub fn apply_drag_state_streaming(&mut self, drag_state: &DragState, max_key: u16) -> usize {
        if drag_state.is_delta_zero() {
            return 0;
        }

        let track_id = self.current_track;
        // GPU 后端 / 已有 full 时完全不收集，保持原零开销路径。
        let collect_changes = self.cpu_onion_dirty_enabled()
            && !self
                .cpu_onion_dirty
                .as_ref()
                .is_some_and(|dirty| dirty.full);
        let mut onion_changes: Vec<(NoteEvent, NoteEvent)> = Vec::new();
        let mut onion_range: Option<(u32, u32)> = None;
        let mut onion_truncated = false;

        let mut modified = 0usize;
        // 记录实际被修改的索引（主音轨增量事件：等价 UpdateRange）
        let mut modified_indices: Vec<usize> = Vec::new();
        let mut reorder_ranges = None;

        if let Some(track) = self
            .document
            .as_mut()
            .and_then(|doc| doc.track_notes_mut(track_id))
        {
            for (note_idx, selected) in drag_state.selected.iter().enumerate() {
                if !selected || note_idx >= track.len() {
                    continue;
                }
                if let Some(note) = track.get_mut(note_idx) {
                    let old_event = *note;
                    let mut note_f = super::accessors::event_to_note(note);
                    if drag_state.apply_to_note(&mut note_f, max_key) {
                        note.start_tick = super::accessors::f32_to_tick(note_f.tick);
                        // 移动不改变长度：end_tick 跟随 start_tick 平移。
                        // 旧实现 end_tick 仅取 max(start+1)，右移时长度被压缩。
                        let new_end = (note.end_tick as i64 + drag_state.delta_tick)
                            .max(note.start_tick as i64 + 1)
                            as u32;
                        note.end_tick = new_end;
                        note.key = note_f.key as u8;
                        modified += 1;
                        modified_indices.push(note_idx);
                        if collect_changes {
                            let end = note
                                .end_tick
                                .max(note.start_tick.saturating_add(1))
                                .max(old_event.end_tick);
                            onion_range = Some(match onion_range {
                                Some((lo, hi)) => (lo.min(old_event.start_tick), hi.max(end)),
                                None => (old_event.start_tick, end),
                            });
                            if onion_changes.len() < MAX_CPU_ONION_CHANGES {
                                onion_changes.push((old_event, *note));
                            } else {
                                onion_truncated = true;
                            }
                        }
                    }
                }
            }
            // 就地改 tick 破坏「按 start_tick 升序」不变式（window_range/
            // position_of 窗口二分依赖，破坏后渲染/命中会漏检音符）→ 立即恢复，
            // 并取回受影响闭区间（区间外内容不变 → 增量更新，无全量重建）。
            reorder_ranges = track.restore_sorted_ranges(&modified_indices);
        }

        if modified > 0 {
            if let Some(ranges) = reorder_ranges {
                // 顺序已变：旧索引区间事件失效 → 按受影响闭区间增量更新
                self.push_reorder_ranges_events(&ranges);
            } else {
                // 增量对账：记录事件（内部 mark 置 dirty 后清除）
                self.record_update_ranges_streamed(&modified_indices);
            }
        }

        if collect_changes {
            for (old, new) in onion_changes {
                self.record_cpu_onion_change(track_id, Some(old), Some(new));
            }
            if onion_truncated && let Some((lo, hi)) = onion_range {
                self.record_cpu_onion_range(lo, hi);
            }
        }

        modified
    }

    /// 完成绘制新音符（纯业务逻辑），返回创建的 Note
    pub fn finish_drawing(
        &mut self,
        start_tick: f32,
        key: u16,
        current_tick: f32,
        snap_precision: f32,
        default_note_length: f32,
    ) -> Option<Note> {
        crate::profiling::tracy_span!("edit.state.finish_drawing");
        if self.current_track == 0 {
            tracing::debug!("编辑器: Conductor 轨道禁止放置音符");
            return None;
        }
        let (tick, length) = if current_tick > start_tick {
            (start_tick, current_tick - start_tick)
        } else if current_tick < start_tick {
            (current_tick, start_tick - current_tick)
        } else {
            (start_tick, default_note_length)
        };
        let length = length.max(snap_precision);
        let note = Note::new(tick, key, length);
        let inserted = self.insert_note_with_id(self.current_track, note.clone());
        if inserted.is_some() {
            // 增量、极简操作日志：每 op 记录单个音符值替代整轨快照克隆。
            // 合并窗口语义不变（300ms 内连续放置合并为一条 CreateEntry），
            // 但 undo/redo 恢复是 O(op 数) 按值精确操作，与音符总量解耦——
            // 1600W 音符工程铅笔绘制不再触发整轨快照（原 `push_history_mergeable` 路径
            // 每条都 `..top.clone()` 复制整个 EditorSnapshot）。
            // 关键：CreateOp 按值记录，redo 按值重插（删加语义）。
            let op = CreateOp {
                track_id: self.current_track as u32,
                note: super::accessors::note_to_event(note.clone()),
            };
            let merged = self.push_note_create(vec![op]);
            if merged {
                tracing::debug!("编辑器: 音符放置已合并到当前 NoteCreate 日志");
            }
        }
        self.mark_current_track_changed();
        tracing::debug!("编辑器: 已保存 1 个音符到音轨 {}", self.current_track);
        Some(note)
    }
}
