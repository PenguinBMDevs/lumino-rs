//! MidiDocument 音符编辑（从 `document.rs` 拆分）
//!
//! 音符插入/删除/替换/清空，以及 max_end_tick 缓存置脏维护。

use crate::note_event::NoteEvent;

use super::MidiDocument;

impl MidiDocument {
    /// 追加一条空音轨（图片转 MIDI 自动建轨用），返回新音轨 id
    ///
    /// 同步维护全部音轨相关字段：notes / track_names / track_ports /
    /// track_max_end_ticks / tracks / track_count。
    pub fn add_empty_track(&mut self) -> u16 {
        let new_id = self.track_count;
        self.notes.push(crate::chunked_list::ChunkedList::new());
        self.track_names.push(None);
        self.track_ports.push(0);
        self.track_max_end_ticks
            .push(std::sync::Arc::new(std::sync::Mutex::new(None)));
        self.tracks.push(crate::track::TrackView::new());
        self.track_count = self.track_count.saturating_add(1);
        new_id
    }

    /// 在指定音轨按 start_tick 升序插入一个音符。
    ///
    /// 若 track_id 越界（音轨不存在）返回 `None`；成功返回 `Some(())`。
    /// 同 start_tick 的音符插到已存在同 tick 音符之后（稳定插入）。
    /// 音符身份即其音乐内容（按值引用，无全局 ID）。
    pub fn insert_note_with_id(&mut self, track_id: usize, note: NoteEvent) -> Option<u64> {
        crate::profiling::tracy_span!("midi.doc.insert_note");
        let end_tick = note.end_tick;
        let track_notes = self.notes.get_mut(track_id)?;
        // 分块插入：只移动目标块内元素（O(块内)），满块自动分裂
        track_notes.insert(note);
        // 增量更新 max 缓存（空轨首插也写入，避免后续查询全轨扫描）
        self.update_track_max_end_cache(track_id, end_tick);
        Some(0)
    }

    /// 在指定音轨按 start_tick 升序插入一个音符（保持每轨有序不变式）。
    /// 若 track_id 越界（音轨不存在）返回 false；成功返回 true。
    /// 同 start_tick 的音符插到已存在同 tick 音符之后（稳定插入）。
    pub fn insert_note(&mut self, track_id: usize, note: NoteEvent) -> bool {
        self.insert_note_with_id(track_id, note).is_some()
    }

    /// 批量插入音符（O(N+M) 归并，单次重建，内存可控）
    ///
    /// `notes` 按 `start_tick` 升序归并到目标轨，同 tick 稳定插在已有事件之后。
    /// 单次 `from_sorted_iter` 流式分块构建，峰值仅单块 500k（8MB）。
    /// 返回实际插入数（track 越界为 0）。`notes` 为空直接返回 0。
    pub fn batch_insert_notes(&mut self, track_id: usize, notes: Vec<NoteEvent>) -> usize {
        self.batch_insert_notes_with_range(track_id, notes).0
    }

    /// 批量插入无序音符并返回插入数与音符覆盖的 tick 区间。
    ///
    /// 与 [`Self::batch_insert_notes`] 行为一致，额外返回实际插入音符的
    /// `(最小 start_tick, 最大范围结束 tick)`，供编辑器记录 CPU 洋葱皮脏区
    /// 而无需再次扫描输入。空输入或轨越界返回 `(0, None)`。
    ///
    /// 目标轨为空且输入达到 [`crate::note_sort::PARALLEL_SORT_MIN_NOTES`] 时，
    /// 走并行稳定基数排序并直接写入 `ChunkedList` 分块，避免“排成连续 Vec
    /// 再拷贝到分块”的二次搬运。
    pub fn batch_insert_notes_with_range(
        &mut self,
        track_id: usize,
        mut notes: Vec<NoteEvent>,
    ) -> (usize, Option<(u32, u32)>) {
        crate::profiling::tracy_span!("midi.doc.batch_insert");
        if notes.is_empty() || track_id >= self.notes.len() {
            return (0, None);
        }
        let inserted = notes.len();
        let empty_track = self
            .notes
            .get(track_id)
            .is_some_and(crate::chunked_list::ChunkedList::is_empty);
        let info = if empty_track && notes.len() >= crate::note_sort::PARALLEL_SORT_MIN_NOTES {
            let (chunks, info) = crate::note_sort::sort_note_events_into_chunks(notes);
            let Some(track_notes) = self.notes.get_mut(track_id) else {
                return (0, None);
            };
            *track_notes = crate::chunked_list::ChunkedList::from_sorted_chunks(chunks);
            info
        } else {
            let info = crate::note_sort::sort_note_events_by_start_tick(&mut notes);
            let Some(track_notes) = self.notes.get_mut(track_id) else {
                return (0, None);
            };
            track_notes.extend_sorted(notes);
            info
        };
        let max_end = info.max_end_tick;
        self.update_track_max_end_cache(track_id, max_end);
        (inserted, Some(info.range()))
    }

    /// 批量插入多轨乱序音符（每项 `(track_id, notes)`，同一 `track_id` 不可重复）。
    ///
    /// 多个空轨且输入达到并行排序阈值时，一次统一并行排序并直接接管分块；
    /// 其余（非空轨/小批量）保持原有单轨归并语义。返回与输入同序的
    /// `(track_id, 实际插入数, 覆盖 tick 区间)`。
    pub fn batch_insert_event_tracks(
        &mut self,
        batches: Vec<(usize, Vec<NoteEvent>)>,
    ) -> Vec<crate::TrackInsertResult> {
        crate::profiling::tracy_span!("midi.doc.batch_insert_tracks");
        if batches.is_empty() {
            return Vec::new();
        }
        let mut results: Vec<Option<crate::TrackInsertResult>> = vec![None; batches.len()];
        let mut parallel_jobs: Vec<(usize, usize, Vec<NoteEvent>)> = Vec::new();
        let mut parallel_track_ids: Vec<usize> = Vec::new();
        let mut fallback: Vec<(usize, usize, Vec<NoteEvent>)> = Vec::new();
        for (result_idx, (track_id, notes)) in batches.into_iter().enumerate() {
            if notes.is_empty() || track_id >= self.notes.len() {
                results[result_idx] = Some((track_id, 0, None));
                continue;
            }
            let can_parallel = self.notes[track_id].is_empty()
                && notes.len() >= crate::note_sort::PARALLEL_SORT_MIN_NOTES
                && !parallel_track_ids.contains(&track_id);
            if can_parallel {
                parallel_track_ids.push(track_id);
                parallel_jobs.push((result_idx, track_id, notes));
            } else {
                fallback.push((result_idx, track_id, notes));
            }
        }
        if !parallel_jobs.is_empty() {
            let job_meta: Vec<(usize, usize)> = parallel_jobs
                .iter()
                .map(|(result_idx, track_id, _)| (*result_idx, *track_id))
                .collect();
            let track_inputs: Vec<Vec<NoteEvent>> = parallel_jobs
                .into_iter()
                .map(|(_, _, notes)| notes)
                .collect();
            let sorted = crate::note_sort::sort_note_event_tracks_into_chunks(track_inputs);
            for ((result_idx, track_id), (chunks, info)) in job_meta.into_iter().zip(sorted) {
                let inserted: usize = chunks.iter().map(Vec::len).sum();
                if let Some(track_notes) = self.notes.get_mut(track_id) {
                    *track_notes = crate::chunked_list::ChunkedList::from_sorted_chunks(chunks);
                }
                self.update_track_max_end_cache(track_id, info.max_end_tick);
                results[result_idx] = Some((track_id, inserted, Some(info.range())));
            }
        }
        for (result_idx, track_id, notes) in fallback {
            let (inserted, range) = self.batch_insert_notes_with_range(track_id, notes);
            results[result_idx] = Some((track_id, inserted, range));
        }
        results
            .into_iter()
            .map(|entry| entry.unwrap_or((0, 0, None)))
            .collect()
    }

    /// 批量插入已排序音符分块（每块 ≤ `EVENT_CHUNK_CAPACITY`，块内/块间有序）。
    ///
    /// 目标轨为空或所有新音符都晚于轨尾时直接拼接 `Arc` 分块（零音符拷贝）；
    /// 否则回退为展平后排序归并，保持语义不变。`max_end_tick` 由调用方从
    /// 解码/扫描元数据提供，避免再次全量扫描。
    pub fn batch_insert_sorted_note_chunks(
        &mut self,
        track_id: usize,
        chunks: Vec<Vec<NoteEvent>>,
        max_end_tick: u32,
    ) -> usize {
        crate::profiling::tracy_span!("midi.doc.batch_insert_sorted_chunks");
        if chunks.is_empty() || track_id >= self.notes.len() {
            return 0;
        }
        let inserted: usize = chunks.iter().map(Vec::len).sum();
        if inserted == 0 {
            return 0;
        }
        let Some(first_tick) = chunks
            .iter()
            .find_map(|chunk| chunk.first())
            .map(|note| note.start_tick)
        else {
            return 0;
        };
        let can_append = self.notes.get(track_id).is_some_and(|track| {
            track.is_empty()
                || track
                    .last()
                    .is_some_and(|last| last.start_tick < first_tick)
        });
        let max_end = if can_append {
            let Some(track_notes) = self.notes.get_mut(track_id) else {
                return 0;
            };
            track_notes.append_sorted_chunks(chunks);
            max_end_tick
        } else {
            let mut notes: Vec<NoteEvent> = chunks.into_iter().flatten().collect();
            let info = crate::note_sort::sort_note_events_by_start_tick(&mut notes);
            let Some(track_notes) = self.notes.get_mut(track_id) else {
                return 0;
            };
            track_notes.extend_sorted(notes);
            max_end_tick.max(info.max_end_tick)
        };
        self.update_track_max_end_cache(track_id, max_end);
        inserted
    }

    /// 批量插入并回传占位 ID（兼容旧签名，按输入顺序对齐）。
    ///
    /// 去 ID 后无真实 ID，返回与输入一一对应的占位 0，供调用方保持批量语义。
    /// 粘贴/协作广播改按值引用，不再依赖返回值定位。
    pub fn batch_insert_notes_with_ids(
        &mut self,
        track_id: usize,
        notes: Vec<NoteEvent>,
    ) -> Vec<u64> {
        let n = notes.len();
        if n == 0 || track_id >= self.notes.len() {
            return Vec::new();
        }
        self.batch_insert_notes(track_id, notes);
        vec![0u64; n]
    }

    /// 批量插入**已按 `start_tick` 升序**的音符并回传占位 ID（O(N+M)，免排序）。
    ///
    /// 前置：`notes` 须已按 `start_tick` 升序。去 ID 后仅为兼容旧签名保留。
    pub fn batch_insert_sorted_notes_with_ids(
        &mut self,
        track_id: usize,
        notes: Vec<NoteEvent>,
    ) -> Vec<u64> {
        let n = notes.len();
        if n == 0 || track_id >= self.notes.len() {
            return Vec::new();
        }
        self.batch_insert_notes_sorted(track_id, notes);
        vec![0u64; n]
    }

    /// 批量插入已排序音符（O(N+M)，免排序）
    ///
    /// 前置：`notes` 已按 `start_tick` 升序。适合 I2M 放置等已排序路径。
    pub fn batch_insert_notes_sorted(&mut self, track_id: usize, notes: Vec<NoteEvent>) -> usize {
        crate::profiling::tracy_span!("midi.doc.batch_insert_sorted");
        if notes.is_empty() {
            return 0;
        }
        if track_id >= self.notes.len() {
            return 0;
        }
        let inserted = notes.len();
        let max_end = notes.iter().map(|n| n.end_tick).max().unwrap_or(0);
        let Some(track_notes) = self.notes.get_mut(track_id) else {
            return 0;
        };
        track_notes.extend_sorted(notes);
        self.update_track_max_end_cache(track_id, max_end);
        inserted
    }

    /// 更新音轨 max_end_tick 缓存：已有缓存取大；空缓存（新轨/脏）首插写入非零值。
    fn update_track_max_end_cache(&self, track_id: usize, max_end: u32) {
        let Some(cell) = self.track_max_end_ticks.get(track_id) else {
            return;
        };
        let mut guard = cell.lock().unwrap_or_else(|e| e.into_inner());
        match *guard {
            Some(current) if max_end > current => *guard = Some(max_end),
            None if max_end > 0 => *guard = Some(max_end),
            _ => {}
        }
    }

    /// 使指定音轨的 max_end_tick 缓存失效（置脏），下次查询时惰性重算。
    ///
    /// 毒锁时恢复（`into_inner`）而非 panic：缓存失效是保守操作，
    /// 即使锁被 panic 污染也不应中断编辑流程。
    fn invalidate_track_max_tick(&self, track_id: usize) {
        if let Some(cell) = self.track_max_end_ticks.get(track_id) {
            *cell.lock().unwrap_or_else(|e| e.into_inner()) = None;
        }
    }

    /// 删除指定音轨指定索引处的音符，返回被删除的音符副本。
    /// track_id 越界或 index 越界返回 None。
    pub fn remove_note(&mut self, track_id: usize, index: usize) -> Option<NoteEvent> {
        let removed = {
            let track_notes = self.notes.get_mut(track_id)?;
            track_notes.remove(index)
        };
        // 保守置脏：被删音符可能是当前 max，查询时惰性重算
        self.invalidate_track_max_tick(track_id);
        removed
    }

    /// 批量删除指定音轨的降序区间（单次索引重建，见 `ChunkedList::remove_ranges`）。
    ///
    /// `ranges` 为 `(起始索引, 数量)`，需按起始索引降序、互不重叠；
    /// track_id 越界返回 0。返回实际删除的事件数。
    pub fn remove_note_ranges(&mut self, track_id: usize, ranges: &[(usize, usize)]) -> usize {
        crate::profiling::tracy_span!("midi.doc.remove_ranges");
        let removed = match self.notes.get_mut(track_id) {
            Some(track_notes) => track_notes.remove_ranges(ranges),
            None => 0,
        };
        if removed > 0 {
            // 保守置脏：被删区间可能包含当前 max，查询时惰性重算
            self.invalidate_track_max_tick(track_id);
        }
        removed
    }

    /// 替换指定音轨指定索引处的音符：删除旧音符后按 start_tick 升序重新插入新音符，
    /// 保持每轨有序不变式。track_id 或 index 越界返回 false。
    /// 按值引用：新音符即其音乐内容，不保留旧身份。
    pub fn update_note(&mut self, track_id: usize, index: usize, note: NoteEvent) -> bool {
        // 先删除旧音符；删除失败（track_id/index 越界）直接返回 false
        let Some(_) = self.remove_note(track_id, index) else {
            return false;
        };
        // 删除成功已证明音轨存在，插入必然成功，不会出现中间不一致状态
        self.insert_note(track_id, note)
    }

    /// 返回指定音轨的可变音符引用（供批量编辑/排序场景使用）。
    /// track_id 越界返回 None。
    /// 注意：调用方必须保持 start_tick 升序不变式，本方法不校验。
    /// 返回后 max 缓存被置脏，下次 `track_max_end_tick` 查询时惰性重算。
    pub fn track_notes_mut(
        &mut self,
        track_id: usize,
    ) -> Option<&mut crate::chunked_list::ChunkedList<NoteEvent>> {
        // 可变引用逃逸后无法感知修改内容，保守置脏
        self.invalidate_track_max_tick(track_id);
        self.notes.get_mut(track_id)
    }

    /// 整轨替换音符（undo/redo 快照恢复专用）。
    ///
    /// `notes` 需按 start_tick 升序（调用方负责排序）；本方法直接整体赋值，
    /// 不做排序校验。track_id 越界返回 false。按值引用，无 ID 分配。
    pub fn replace_track_notes(&mut self, track_id: usize, notes: Vec<NoteEvent>) -> bool {
        if track_id >= self.notes.len() {
            return false;
        }
        let Some(track) = self.notes.get_mut(track_id) else {
            return false;
        };
        *track = crate::chunked_list::ChunkedList::from_sorted(notes);
        self.invalidate_track_max_tick(track_id);
        true
    }

    /// 整轨替换音符（undo/redo 快照恢复专用，O(块数) 浅拷贝版）。
    ///
    /// 直接共享 `notes` 的块 Arc（`ChunkedList::clone` 为 O(块数) 指针拷贝），
    /// 不做数据复制——1600W 音符工程 undo/redo 恢复不再产生整轨拷贝。
    /// track_id 越界返回 false。
    pub fn replace_track_notes_chunked(
        &mut self,
        track_id: usize,
        notes: &crate::chunked_list::ChunkedList<NoteEvent>,
    ) -> bool {
        let Some(track) = self.notes.get_mut(track_id) else {
            return false;
        };
        *track = notes.clone();
        self.invalidate_track_max_tick(track_id);
        true
    }

    /// 清空指定音轨的所有音符。track_id 越界返回 false。
    pub fn clear_track_notes(&mut self, track_id: usize) -> bool {
        let Some(track) = self.notes.get_mut(track_id) else {
            return false;
        };
        track.clear();
        // 空轨缓存置脏（None），与 recompute 的空轨处理一致，避免残留 Some(0) 误判
        self.invalidate_track_max_tick(track_id);
        true
    }
}
