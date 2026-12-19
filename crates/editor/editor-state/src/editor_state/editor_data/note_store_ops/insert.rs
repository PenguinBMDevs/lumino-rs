//! 批量插入音符（按值，去 ID）
//!
//! 去 ID 后批量插入按值完成，无需回传 ID 列表；保留 `*_with_ids` 兼容签名
//! （返回占位 0 列表），供粘贴/复制/协作落盘保持批量语义。

use super::super::EditorData;
use lumino_note_core::note::Note;

/// 插入音符集合的 tick 区间（只读，不复制音符）。
fn events_range(events: &[lumino_midi_model::NoteEvent]) -> Option<(u32, u32)> {
    let mut range: Option<(u32, u32)> = None;
    for note in events {
        let end = note.end_tick.max(note.start_tick.saturating_add(1));
        range = Some(match range {
            Some((lo, hi)) => (lo.min(note.start_tick), hi.max(end)),
            None => (note.start_tick, end),
        });
    }
    range
}

impl EditorData {
    /// 批量插入（按值），返回占位列表（兼容旧签名）。
    ///
    /// 按值批量归并 O(N+M)，无全轨重扫。仅当前轨触发主轨全量脏标记。
    pub fn batch_insert_notes_with_ids(&mut self, notes: &[Note]) -> Vec<u64> {
        crate::profiling::tracy_span!("edit.state.batch_insert_notes");
        if notes.is_empty() {
            return Vec::new();
        }
        let Some(doc) = self.document.as_mut() else {
            return Vec::new();
        };
        let events: Vec<lumino_midi_model::NoteEvent> = notes
            .iter()
            .map(|n| super::super::accessors::note_to_event(n.clone()))
            .collect();
        let n = events.len();
        let (inserted, range) = doc.batch_insert_notes_with_range(self.current_track, events);
        if inserted > 0 {
            // CPU 洋葱皮（Step 5a）：批量插入无法用原子变更表达 → 整帧兜底
            if let Some((lo, hi)) = range {
                self.record_cpu_onion_range(lo, hi);
            } else {
                self.record_cpu_onion_full();
            }
            // 结构性大插入：主轨段重建（TrackDelta），不走全量会话兜底
            self.mark_main_track_struct_changed();
            self.mark_current_track_changed();
        }
        vec![0u64; n]
    }

    /// 批量插入到指定音轨（按值），返回占位列表（兼容旧签名）。
    ///
    /// 仅当 `track_id == current_track` 时触发主轨全量脏标记（其余轨走洋葱皮增量豁免）。
    pub fn batch_insert_notes_to_track_with_ids(
        &mut self,
        track_id: usize,
        notes: &[Note],
    ) -> Vec<u64> {
        crate::profiling::tracy_span!("edit.state.batch_insert_notes_to_track");
        if notes.is_empty() {
            return Vec::new();
        }
        let Some(doc) = self.document.as_mut() else {
            return Vec::new();
        };
        let events: Vec<lumino_midi_model::NoteEvent> = notes
            .iter()
            .map(|n| super::super::accessors::note_to_event(n.clone()))
            .collect();
        let n = events.len();
        let (inserted, range) = doc.batch_insert_notes_with_range(track_id, events);
        if inserted > 0 {
            // CPU 洋葱皮（Step 5a）：批量插入 → 整帧兜底（与目标轨是否为当前轨无关）
            if let Some((lo, hi)) = range {
                self.record_cpu_onion_range(lo, hi);
            } else {
                self.record_cpu_onion_full();
            }
        }
        if inserted > 0 && track_id == self.current_track {
            self.mark_main_track_struct_changed();
            self.mark_current_track_changed();
        }
        vec![0u64; n]
    }

    /// 批量插入已排序 `NoteEvent` 分块到指定音轨（粘贴快速路径）。
    ///
    /// 分块由剪贴板解码直接产出；目标轨尾追加时零拷贝拼接分块。返回实际插入数。
    /// 传入的 `range` 为解码扫描得到的音符覆盖 tick 区间，用于 CPU 洋葱皮脏区。
    pub fn batch_insert_note_chunks_to_track(
        &mut self,
        track_id: usize,
        chunks: Vec<Vec<lumino_midi_model::NoteEvent>>,
        max_end_tick: u32,
        range: (u32, u32),
    ) -> usize {
        crate::profiling::tracy_span!("edit.state.batch_insert_note_chunks");
        if chunks.is_empty() {
            return 0;
        }
        let Some(doc) = self.document.as_mut() else {
            return 0;
        };
        let inserted = doc.batch_insert_sorted_note_chunks(track_id, chunks, max_end_tick);
        if inserted > 0 {
            self.record_cpu_onion_range(range.0, range.1);
            if track_id == self.current_track {
                self.mark_main_track_struct_changed();
                self.mark_current_track_changed();
            }
        }
        inserted
    }

    /// 多轨批量插入乱序 `NoteEvent`（一次并行排序/分块；每轨等价
    /// [`Self::batch_insert_events_to_track`]）。
    ///
    /// 返回与输入同序的 `(track_id, 实际插入数, 覆盖 tick 区间)`。
    pub fn batch_insert_events_to_tracks(
        &mut self,
        batches: Vec<(usize, Vec<lumino_midi_model::NoteEvent>)>,
    ) -> Vec<lumino_midi_model::TrackInsertResult> {
        crate::profiling::tracy_span!("edit.state.batch_insert_events_to_tracks");
        if batches.is_empty() {
            return Vec::new();
        }
        let Some(doc) = self.document.as_mut() else {
            return batches
                .into_iter()
                .map(|(track_id, _)| (track_id, 0, None))
                .collect();
        };
        let results = doc.batch_insert_event_tracks(batches);
        for &(track_id, inserted, range) in &results {
            if inserted == 0 {
                continue;
            }
            if let Some((lo, hi)) = range {
                self.record_cpu_onion_range(lo, hi);
            } else {
                self.record_cpu_onion_full();
            }
            if track_id == self.current_track {
                self.mark_main_track_struct_changed();
                self.mark_current_track_changed();
            }
        }
        results
    }

    /// 批量插入 **NoteEvent**（须按 `start_tick` 升序）到指定音轨（按值，兼容签名）。
    ///
    /// 粘贴热路径专用：解码端直接产出升序 `NoteEvent`（免 `Note` 中间层与二次转换），
    /// 走免排序单次归并插入（O(N+M)）。
    /// **调用方须保证 `events` 已按 `start_tick` 升序**（剪贴板解码天然满足）。
    /// 仅当 `track_id == current_track` 时触发主轨全量脏标记。
    pub fn batch_insert_events_to_track_with_ids(
        &mut self,
        track_id: usize,
        events: Vec<lumino_midi_model::NoteEvent>,
    ) -> Vec<u64> {
        crate::profiling::tracy_span!("edit.state.batch_insert_events_to_track");
        if events.is_empty() {
            return Vec::new();
        }
        let Some(doc) = self.document.as_mut() else {
            return Vec::new();
        };
        let n = events.len();
        let range = events_range(&events);
        let inserted = doc.batch_insert_notes_sorted(track_id, events);
        if inserted > 0 {
            // CPU 洋葱皮（Step 5a）：批量粘贴 → 整帧兜底
            if let Some((lo, hi)) = range {
                self.record_cpu_onion_range(lo, hi);
            } else {
                self.record_cpu_onion_full();
            }
        }
        if inserted > 0 && track_id == self.current_track {
            self.mark_main_track_struct_changed();
            self.mark_current_track_changed();
        }
        vec![0u64; n]
    }

    /// 批量插入 **NoteEvent**（无需预排序，内部稳定排序）到指定音轨（按值）。
    ///
    /// 未连接协作时的批量插入路径。仅当 `track_id == current_track` 时触发主轨全量脏标记。
    pub fn batch_insert_events_to_track(
        &mut self,
        track_id: usize,
        events: Vec<lumino_midi_model::NoteEvent>,
    ) {
        crate::profiling::tracy_span!("edit.state.batch_insert_events_to_track_no_ids");
        if events.is_empty() {
            return;
        }
        let Some(doc) = self.document.as_mut() else {
            return;
        };
        let (inserted, range) = doc.batch_insert_notes_with_range(track_id, events);
        if inserted > 0 {
            // CPU 洋葱皮（Step 5a）：批量粘贴 → 整帧兜底
            if let Some((lo, hi)) = range {
                self.record_cpu_onion_range(lo, hi);
            } else {
                self.record_cpu_onion_full();
            }
        }
        if inserted > 0 && track_id == self.current_track {
            self.mark_main_track_struct_changed();
            self.mark_current_track_changed();
        }
    }
}
