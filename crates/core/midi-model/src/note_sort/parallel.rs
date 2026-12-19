//! NoteEvent 并行稳定基数排序、元数据扫描与“直接写入分块”快速路径。
//!
//! 20M 乱序音符一次性插入空轨时，若先排成连续 `Vec` 再拷贝进 `ChunkedList`
//! 分块，会产生两轮 240MB 级数据搬运。这里把最后一趟基数分布直接写入
//! 目标分块，省掉连续 `Vec` 到分块的二次拷贝；前置元数据扫描与前几趟
//! 分布按输入分段并行执行，同时用每线程桶计数前缀保证稳定顺序不变。
//!
//! 稳定性：输入按连续分段分给各线程，每个桶内线程偏移按线程序号累加，
//! 线程内按输入顺序追加，因此与 `sort_by_key(|n| n.start_tick)` 逐元素一致。

use std::thread;

use super::{RADIX, RADIX_MASK};
use crate::chunked_list::EVENT_CHUNK_CAPACITY;
use crate::note_event::NoteEvent;

/// 桶计数自增（`digit` 必为 `RADIX_MASK` 掩码结果；热循环免逐项边界检查）。
#[inline(always)]
fn bump_count(counts: &mut [usize; RADIX], digit: usize) {
    // SAFETY: 调用方传入 digit = (tick >> shift) & RADIX_MASK，恒 < RADIX。
    unsafe {
        *counts.get_unchecked_mut(digit) += 1;
    }
}

mod chunks;
use chunks::sort_note_events_into_chunks_with_workers;

/// 大输入启用并行扫描 / 直接分块排序的最小音符数。
pub(crate) const PARALLEL_SORT_MIN_NOTES: usize = 1_000_000;
/// 每个工作线程至少处理的音符数（避免小任务被线程启动开销支配）。
const MIN_NOTES_PER_WORKER: usize = 250_000;
/// 工作线程上限。
///
/// 该路径以内存带宽为主，超过 8 个线程后 SMT 争用往往抵消并行收益；
/// 物理核更多的机器用 8 线程也足够低于验收线。
const MAX_WORKERS: usize = 8;

/// 一次扫描得到的排序与插入范围元数据。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct NoteEventSortInfo {
    /// 输入是否已经按 `start_tick` 非降序排列。
    pub(crate) sorted: bool,
    /// 最早就绪的 `start_tick`（空输入为 0）。
    pub(crate) min_start_tick: u32,
    /// 最晚的 `start_tick`（空输入为 0）。
    pub(crate) max_start_tick: u32,
    /// 最大的 `end_tick`（用于更新轨道 max_end 缓存）。
    pub(crate) max_end_tick: u32,
    /// 插入范围右端：`max(max(end_tick, start_tick + 1))`。
    pub(crate) range_end_tick: u32,
}

impl NoteEventSortInfo {
    /// 空输入元数据。
    const fn empty() -> Self {
        Self {
            sorted: true,
            min_start_tick: 0,
            max_start_tick: 0,
            max_end_tick: 0,
            range_end_tick: 0,
        }
    }

    /// 返回 CPU 洋葱皮脏区间 `(lo, hi)`。
    pub(crate) fn range(&self) -> (u32, u32) {
        (self.min_start_tick, self.range_end_tick)
    }
}

/// 根据输入规模与可用并行度确定工作线程数。
fn worker_count(n: usize) -> usize {
    if n < PARALLEL_SORT_MIN_NOTES {
        return 1;
    }
    let available = thread::available_parallelism()
        .map(|value| value.get())
        .unwrap_or(1);
    available
        .min(MAX_WORKERS)
        .min(n.div_ceil(MIN_NOTES_PER_WORKER))
        .max(1)
}

/// 单个输入分段的扫描结果（用于并行扫描后按顺序合并）。
#[derive(Clone, Copy)]
struct SegmentScan {
    has_data: bool,
    sorted: bool,
    first_start: u32,
    last_start: u32,
    min_start: u32,
    max_start: u32,
    max_end: u32,
    range_end: u32,
}

impl SegmentScan {
    const fn empty() -> Self {
        Self {
            has_data: false,
            sorted: true,
            first_start: 0,
            last_start: 0,
            min_start: u32::MAX,
            max_start: 0,
            max_end: 0,
            range_end: 0,
        }
    }

    /// 记录一条音符（同一分块内按输入顺序调用）。
    #[inline(always)]
    fn record(&mut self, note: &NoteEvent) {
        let start = note.start_tick;
        let end = note.end_tick;
        let range_end = end.max(start.saturating_add(1));
        if !self.has_data {
            self.has_data = true;
            self.first_start = start;
            self.last_start = start;
            self.min_start = start;
            self.max_start = start;
            self.max_end = end;
            self.range_end = range_end;
            return;
        }
        // 逐音符排序稳定性检查避免随机输入下的不可预测分支：按位与等价于条件分支，
        // 却可编译为无分支比较/清零，首趟扫描同时计数时不再被 50% 误预测拖慢。
        self.sorted &= start >= self.last_start;
        self.last_start = start;
        self.min_start = self.min_start.min(start);
        self.max_start = self.max_start.max(start);
        self.max_end = self.max_end.max(end);
        self.range_end = self.range_end.max(range_end);
    }
}

/// 扫描单个分段。
fn scan_segment(segment: &[NoteEvent]) -> SegmentScan {
    let mut out = SegmentScan::empty();
    for note in segment {
        out.record(note);
    }
    out
}

/// 合并分段扫描结果（跨段边界也检查有序性）。
fn combine_segments(segments: &[SegmentScan]) -> NoteEventSortInfo {
    let mut sorted = true;
    let mut min_start = u32::MAX;
    let mut max_start = 0u32;
    let mut max_end = 0u32;
    let mut range_end = 0u32;
    let mut prev_last: Option<u32> = None;
    for segment in segments {
        if !segment.has_data {
            continue;
        }
        if !segment.sorted {
            sorted = false;
        }
        if let Some(prev) = prev_last
            && segment.first_start < prev
        {
            sorted = false;
        }
        prev_last = Some(segment.last_start);
        min_start = min_start.min(segment.min_start);
        max_start = max_start.max(segment.max_start);
        max_end = max_end.max(segment.max_end);
        range_end = range_end.max(segment.range_end);
    }
    if min_start == u32::MAX {
        return NoteEventSortInfo::empty();
    }
    NoteEventSortInfo {
        sorted,
        min_start_tick: min_start,
        max_start_tick: max_start,
        max_end_tick: max_end,
        range_end_tick: range_end,
    }
}

/// 扫描 `NoteEvent` 切片，大输入按分段并行统计。
pub(crate) fn scan_note_events(notes: &[NoteEvent]) -> NoteEventSortInfo {
    if notes.is_empty() {
        return NoteEventSortInfo::empty();
    }
    let workers = worker_count(notes.len());
    if workers <= 1 {
        return combine_segments(&[scan_segment(notes)]);
    }
    let chunk_len = notes.len().div_ceil(workers).max(1);
    let actual_workers = notes.len().div_ceil(chunk_len);
    let mut results = vec![SegmentScan::empty(); actual_workers];
    thread::scope(|scope| {
        for (segment, out) in notes.chunks(chunk_len).zip(results.iter_mut()) {
            scope.spawn(move || {
                *out = scan_segment(segment);
            });
        }
    });
    combine_segments(&results)
}

/// 只读原始指针的写包装：用于各线程写入互不重叠的输出区间。
struct WritePtr {
    ptr: *mut NoteEvent,
}

// SAFETY: `WritePtr` 只指向本次排序独占的输出缓冲；调用方通过每线程桶偏移
// 保证不同线程写入的索引两两不重叠，且输出缓冲在作用域结束前不会被移动或释放。
unsafe impl Sync for WritePtr {}

impl WritePtr {
    /// # Safety
    ///
    /// `index` 必须小于目标缓冲容量，且同一索引只能被写入一次。
    #[inline(always)]
    unsafe fn write(&self, index: usize, note: NoteEvent) {
        // SAFETY: 由调用方保证索引覆盖范围与互斥性。
        unsafe {
            self.ptr.add(index).write(note);
        }
    }
}

/// 把各线程桶计数转换为“全局桶起点 + 每线程桶内偏移”。
fn finalize_counts(mut all_counts: Vec<[usize; RADIX]>, n: usize) -> Vec<[usize; RADIX]> {
    let mut bucket_start = [0usize; RADIX];
    let mut sum = 0usize;
    for bucket in 0..RADIX {
        bucket_start[bucket] = sum;
        let mut total = 0usize;
        for counts in &all_counts {
            total += counts[bucket];
        }
        sum += total;
    }
    debug_assert_eq!(sum, n, "基数分布计数总和必须等于输入长度");
    let mut thread_offsets = bucket_start;
    for counts in &mut all_counts {
        for (slot, offset) in counts.iter_mut().zip(thread_offsets.iter_mut()) {
            let count = *slot;
            *slot = *offset;
            *offset += count;
        }
    }
    all_counts
}

/// 一趟基数分布的桶计数与每线程写偏移。
struct PassPlan {
    chunk_len: usize,
    counts: Vec<[usize; RADIX]>,
}

/// 第一趟：一次读入同时完成低 10 位桶计数与排序/范围元数据扫描。
///
/// 这样 20M 插入无需在基数排序前再额外扫一遍全量音符；调用线程承担首段，
/// 只派生 `workers-1` 个辅助线程，减少多轨场景的线程创建与上下文切换。
fn prepare_first_pass(data: &[NoteEvent], workers: usize) -> (PassPlan, NoteEventSortInfo) {
    let n = data.len();
    let chunk_len = n.div_ceil(workers.max(1)).max(1);
    let actual_workers = n.div_ceil(chunk_len).max(1);
    let mut all_counts = vec![[0usize; RADIX]; actual_workers];
    let mut scans = vec![SegmentScan::empty(); actual_workers];
    if actual_workers == 1 {
        let counts = &mut all_counts[0];
        let scan = &mut scans[0];
        for note in data {
            bump_count(counts, (note.start_tick & RADIX_MASK) as usize);
            scan.record(note);
        }
    } else {
        let (main_counts_slice, rest_counts) = all_counts.split_at_mut(1);
        let (main_scans_slice, rest_scans) = scans.split_at_mut(1);
        let main_counts = &mut main_counts_slice[0];
        let main_scan = &mut main_scans_slice[0];
        thread::scope(|scope| {
            for (offset, (counts, scan_out)) in rest_counts
                .iter_mut()
                .zip(rest_scans.iter_mut())
                .enumerate()
            {
                let t = offset + 1;
                let start = t * chunk_len;
                let end = ((t + 1) * chunk_len).min(n);
                let segment = &data[start..end];
                scope.spawn(move || {
                    let mut scan = SegmentScan::empty();
                    for note in segment {
                        bump_count(counts, (note.start_tick & RADIX_MASK) as usize);
                        scan.record(note);
                    }
                    *scan_out = scan;
                });
            }
            let end = chunk_len.min(n);
            for note in &data[..end] {
                bump_count(main_counts, (note.start_tick & RADIX_MASK) as usize);
                main_scan.record(note);
            }
        });
    }
    let info = combine_segments(&scans);
    let counts = finalize_counts(all_counts, n);
    (PassPlan { chunk_len, counts }, info)
}

/// 统计桶计数（不扫描范围元数据）；调用线程承担首段，只派生辅助线程。
fn prepare_pass(data: &[NoteEvent], shift: u32, workers: usize) -> PassPlan {
    let n = data.len();
    let chunk_len = n.div_ceil(workers.max(1)).max(1);
    let actual_workers = n.div_ceil(chunk_len).max(1);
    let mut all_counts = vec![[0usize; RADIX]; actual_workers];
    if actual_workers == 1 {
        let counts = &mut all_counts[0];
        for note in data {
            bump_count(counts, ((note.start_tick >> shift) & RADIX_MASK) as usize);
        }
    } else {
        let (main_slice, rest_counts) = all_counts.split_at_mut(1);
        let main_counts = &mut main_slice[0];
        thread::scope(|scope| {
            for (offset, counts) in rest_counts.iter_mut().enumerate() {
                let t = offset + 1;
                let start = t * chunk_len;
                let end = ((t + 1) * chunk_len).min(n);
                let segment = &data[start..end];
                scope.spawn(move || {
                    for note in segment {
                        bump_count(counts, ((note.start_tick >> shift) & RADIX_MASK) as usize);
                    }
                });
            }
            let end = chunk_len.min(n);
            for note in &data[..end] {
                bump_count(
                    main_counts,
                    ((note.start_tick >> shift) & RADIX_MASK) as usize,
                );
            }
        });
    }
    let counts = finalize_counts(all_counts, n);
    PassPlan { chunk_len, counts }
}

/// 单段稳定基数分布（连续缓冲）。
#[inline(always)]
fn scatter_segment_contig(
    segment: &[NoteEvent],
    counts: &mut [usize; RADIX],
    out: &WritePtr,
    shift: u32,
) {
    for note in segment {
        let digit = ((note.start_tick >> shift) & RADIX_MASK) as usize;
        // SAFETY: digit 为掩码结果 < RADIX；每线程在各桶拥有互不重叠的递增必须区间。
        let slot = unsafe { counts.get_unchecked_mut(digit) };
        let pos = *slot;
        *slot = pos + 1;
        // SAFETY: 每线程在各桶拥有互不重叠的递增写出区间，
        // 所有桶合计恰好覆盖 0..n。
        unsafe { out.write(pos, *note) };
    }
}

/// 使用已准备好的桶偏移执行一趟稳定基数分布（输出到连续缓冲）。
fn scatter_contig_plan(data: &[NoteEvent], out: &WritePtr, plan: PassPlan, shift: u32) {
    let n = data.len();
    let chunk_len = plan.chunk_len;
    let mut counts = plan.counts;
    let workers = counts.len();
    if workers == 1 {
        let end = chunk_len.min(n);
        scatter_segment_contig(&data[..end], &mut counts[0], out, shift);
    } else if workers > 1 {
        let (main_counts_slice, rest_counts) = counts.split_at_mut(1);
        let main_counts = &mut main_counts_slice[0];
        thread::scope(|scope| {
            for (offset, counts) in rest_counts.iter_mut().enumerate() {
                let t = offset + 1;
                let start = t * chunk_len;
                let end = ((t + 1) * chunk_len).min(n);
                let segment = &data[start..end];
                scope.spawn(move || {
                    scatter_segment_contig(segment, counts, out, shift);
                });
            }
            let end = chunk_len.min(n);
            scatter_segment_contig(&data[..end], main_counts, out, shift);
        });
    }
}

/// 单段稳定基数分布（直接写入 50 万分块输出）。
#[inline(always)]
fn scatter_segment_chunks(
    segment: &[NoteEvent],
    chunks: &[WritePtr],
    counts: &mut [usize; RADIX],
    shift: u32,
) {
    let chunk_capacity = EVENT_CHUNK_CAPACITY;
    for note in segment {
        let digit = ((note.start_tick >> shift) & RADIX_MASK) as usize;
        // SAFETY: digit 为掩码结果 < RADIX。
        let slot = unsafe { counts.get_unchecked_mut(digit) };
        let pos = *slot;
        *slot = pos + 1;
        let chunk_index = pos / chunk_capacity;
        let local_index = pos - chunk_index * chunk_capacity;
        // SAFETY: 全局输出位置 pos 唯一且 < n，chunk_index 必在 chunks 长度内；
        // 按分块容量映射到对应分块范围内，各线程写入位置互不重叠。
        let chunk = unsafe { chunks.get_unchecked(chunk_index) };
        unsafe { chunk.write(local_index, *note) };
    }
}

/// 使用已准备好的桶偏移执行最后一趟稳定基数分布（输出直接写入分块缓冲）。
fn scatter_chunks_plan(data: &[NoteEvent], chunks: &[WritePtr], plan: PassPlan, shift: u32) {
    let n = data.len();
    let chunk_len = plan.chunk_len;
    let mut counts = plan.counts;
    let workers = counts.len();
    if workers == 1 {
        let end = chunk_len.min(n);
        scatter_segment_chunks(&data[..end], chunks, &mut counts[0], shift);
    } else if workers > 1 {
        let (main_counts_slice, rest_counts) = counts.split_at_mut(1);
        let main_counts = &mut main_counts_slice[0];
        thread::scope(|scope| {
            for (offset, counts) in rest_counts.iter_mut().enumerate() {
                let t = offset + 1;
                let start = t * chunk_len;
                let end = ((t + 1) * chunk_len).min(n);
                let segment = &data[start..end];
                scope.spawn(move || {
                    scatter_segment_chunks(segment, chunks, counts, shift);
                });
            }
            let end = chunk_len.min(n);
            scatter_segment_chunks(&data[..end], chunks, main_counts, shift);
        });
    }
}

/// 把乱序音符并行稳定排序并直接写入按 50 万切分的分块缓冲。
///
/// 返回 `(chunks, info)`；`chunks` 已按 `start_tick` 升序且每块长度
/// 不超过 [`EVENT_CHUNK_CAPACITY`]，供 [`crate::ChunkedList::from_sorted_chunks`]
/// 零拷贝接管。输入已排序时直接按块拷贝，不建立基数排序临时缓冲。
pub(crate) fn sort_note_events_into_chunks(
    notes: Vec<NoteEvent>,
) -> (Vec<Vec<NoteEvent>>, NoteEventSortInfo) {
    let workers = if notes.is_empty() {
        1
    } else {
        worker_count(notes.len())
    };
    sort_note_events_into_chunks_with_workers(notes, workers)
}

/// 多轨一次性并行排序：每条轨独立稳定升序并直接写入分块。
///
/// 将总工作线程预算按非空轨分摊，在同一外层线程域内并行处理各轨，避免多轨
/// 批量插入时逐轨重复创建线程作用域；单轨直接复用 [`sort_note_events_into_chunks`]。
pub(crate) fn sort_note_event_tracks_into_chunks(
    tracks: Vec<Vec<NoteEvent>>,
) -> Vec<(Vec<Vec<NoteEvent>>, NoteEventSortInfo)> {
    let active_tracks = tracks.iter().filter(|notes| !notes.is_empty()).count();
    if tracks.len() <= 1 || active_tracks <= 1 {
        return tracks
            .into_iter()
            .map(sort_note_events_into_chunks)
            .collect();
    }
    let total_notes: usize = tracks.iter().map(Vec::len).sum();
    let per_track_workers = (worker_count(total_notes) / active_tracks).max(1);
    std::thread::scope(|scope| {
        let handles: Vec<_> = tracks
            .into_iter()
            .map(|notes| {
                let workers = if notes.len() < PARALLEL_SORT_MIN_NOTES {
                    1
                } else {
                    per_track_workers
                };
                scope.spawn(move || sort_note_events_into_chunks_with_workers(notes, workers))
            })
            .collect();
        handles
            .into_iter()
            .map(|handle| match handle.join() {
                Ok(result) => result,
                Err(payload) => std::panic::resume_unwind(payload),
            })
            .collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 确定性伪随机音符，保证包含重复 tick。
    fn sample_notes(n: usize) -> Vec<NoteEvent> {
        let mut notes = Vec::with_capacity(n);
        let mut state = 0x9E37_79B9_7F4A_7C15u64;
        for i in 0..n {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            let start = ((state >> 33) % 100_000) as u32;
            notes.push(NoteEvent::new_with_release(
                start,
                start + 1 + (i % 17) as u32,
                (i % 128) as u8,
                (i % 127) as u8,
                (i % 11) as u8,
                (i % 16) as u8,
            ));
        }
        notes
    }

    /// 直接写分块路径必须与稳定排序逐元素一致（含跨分块与重复 tick）。
    #[test]
    fn chunks_match_stable_sort_exactly() {
        // 缩小单块容量不可行，这里用刚好跨越 50 万边界的数据覆盖分块边界。
        let n = EVENT_CHUNK_CAPACITY + 1234;
        let pristine = sample_notes(n);
        let mut expected = pristine.clone();
        expected.sort_by_key(|note| note.start_tick);
        let (chunks, info) = sort_note_events_into_chunks_with_workers(pristine, 4);
        assert!(!info.sorted);
        assert_eq!(chunks.len(), 2);
        let list = crate::chunked_list::ChunkedList::from_sorted_chunks(chunks);
        assert_eq!(list.len(), expected.len());
        assert_eq!(list.get(0).copied(), expected.first().copied());
        assert_eq!(list.last().copied(), expected.last().copied());
        let got: Vec<NoteEvent> = list.iter().copied().collect();
        assert_eq!(got, expected);
    }

    /// 单趟分块路径（所有 tick < 2^11）也必须保持稳定。
    #[test]
    fn single_pass_chunks_match_stable_sort() {
        let pristine: Vec<NoteEvent> = sample_notes(20_000)
            .into_iter()
            .enumerate()
            .map(|(i, mut note)| {
                note.start_tick %= 1024;
                note.end_tick = note.start_tick + 1 + (i % 7) as u32;
                note
            })
            .collect();
        let mut expected = pristine.clone();
        expected.sort_by_key(|note| note.start_tick);
        let (chunks, info) = sort_note_events_into_chunks_with_workers(pristine, 4);
        assert!(!info.sorted);
        let got: Vec<NoteEvent> = chunks.into_iter().flatten().collect();
        assert_eq!(got, expected);
    }

    /// 已排序输入走拷贝短路，分块内容保持一致。
    #[test]
    fn sorted_input_chunks_keep_order() {
        let mut notes = sample_notes(EVENT_CHUNK_CAPACITY + 10);
        notes.sort_by_key(|note| note.start_tick);
        let expected = notes.clone();
        let (chunks, info) = sort_note_events_into_chunks(notes);
        assert!(info.sorted);
        let got: Vec<NoteEvent> = chunks.into_iter().flatten().collect();
        assert_eq!(got, expected);
    }
}
