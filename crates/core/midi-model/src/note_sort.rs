//! 轨内音符排序：稳定基数排序（巨轨）+ 标准库稳定排序（小轨）。
//!
//! 背景（164M 素材实测，见 midly-fork `perf/results/p5-sort-proto.tsv`）：
//! 逐轨 handler 中「按 start_tick 排序」占 62%；8.8M 音符巨轨的稳定比较排序
//! 330ms，基数排序 80ms（-76%），端到端 754 → 557ms（-26%）。
//!
//! 语义：LSD 基数排序是**稳定**的，输出与 `sort_by_key(|n| n.start_tick)`
//! 逐元素一致（单测 + 164M digest 对拍）。
//!
//! 分流规则：
//! - 音符数 < [`RADIX_MIN_NOTES`]：标准库稳定排序。小数组在缓存内比较更快，
//!   且标准库对「已排序 / 长 run」自适应（Pi 最大轨已排序时仅 0.17ms）。
//! - 巨轨：先一次线性扫描（已排序则直接跳过 / 取 max tick），再按实际位宽
//!   做 2–3 趟 10 位基数排序（1024 桶；11 位在 6C/12T 上散写桶数过多反而降速）。
//!   已排序的大轨（真实单乐器轨常见）因此几乎零成本。

use midly::loader::PackedNote;

use crate::note_event::NoteEvent;

mod parallel;

pub(crate) use parallel::{
    NoteEventSortInfo, PARALLEL_SORT_MIN_NOTES, sort_note_event_tracks_into_chunks,
    sort_note_events_into_chunks,
};

/// 基数排序的位数（每趟 2^11 个桶）。
const RADIX_BITS: u32 = 10;
const RADIX: usize = 1 << RADIX_BITS;
const RADIX_MASK: u32 = (RADIX as u32) - 1;

/// 低于该音符数时用标准库稳定排序。
///
/// 依据：262k 未排序音符时基数排序仍快 3×，但真实素材的小轨多为「已排序 /
/// 长 run」，标准库自适应后远快于基数排序；1M（14MB）以上才稳定进入
/// 「比较排序被缓存未命中支配」的区间。
pub const RADIX_MIN_NOTES: usize = 1_000_000;

/// 按 `start_tick` 稳定升序排序（与 `notes.sort_by_key(|n| n.start_tick)` 等价）。
pub fn sort_by_start_tick(notes: &mut Vec<PackedNote>) {
    sort_with_threshold(notes, RADIX_MIN_NOTES);
}

/// 按 `start_tick` 稳定升序排序 `NoteEvent`，并返回排序/范围元数据。
///
/// 批量插入随机顺序音符时复用同一套 LSD 基数排序；已排序输入由
/// 线性扫描短路，因此也适用于不确定输入顺序的批量入口。
/// 大输入的前置扫描并行执行；空轨超大乱序插入另走
/// [`sort_note_events_into_chunks`] 的“直接写入分块”路径。
pub(crate) fn sort_note_events_by_start_tick(notes: &mut Vec<NoteEvent>) -> NoteEventSortInfo {
    let info = parallel::scan_note_events(notes);
    if !info.sorted {
        if notes.len() >= RADIX_MIN_NOTES {
            radix_sort(
                notes,
                info.max_start_tick,
                |note| note.start_tick,
                NoteEvent {
                    start_tick: 0,
                    end_tick: 0,
                    key: 0,
                    velocity: 0,
                    release_velocity: 0,
                    channel: 0,
                },
            );
        } else {
            notes.sort_by_key(|note| note.start_tick);
        }
    }
    info
}

/// 一次线性扫描：是否已按 start_tick 升序 + 最大 start_tick。
fn scan_start_ticks<T: Copy, F: Fn(&T) -> u32>(notes: &[T], tick: F) -> (bool, u32) {
    let mut sorted = true;
    let mut max = 0u32;
    let mut prev = 0u32;
    for (i, note) in notes.iter().enumerate() {
        let current = tick(note);
        if i > 0 && current < prev {
            sorted = false;
        }
        prev = current;
        max = max.max(current);
    }
    (sorted, max)
}

/// 稳定 LSD 基数排序；趟数按 `max_tick` 实际位宽自适应。
///
/// `notes` 长度必须 ≥ 1，且 `max_tick` 必须是真实最大值（由调用方扫描保证）。
fn radix_sort<T: Copy, F: Fn(&T) -> u32>(notes: &mut Vec<T>, max_tick: u32, tick: F, zero: T) {
    let n = notes.len();
    let bits = 32 - max_tick.leading_zeros() as usize;
    let passes = bits.div_ceil(RADIX_BITS as usize);
    if passes == 0 {
        // 所有 start_tick 都是 0：已有序。
        return;
    }
    let mut scratch = vec![zero; n];
    let mut count = [0usize; RADIX];
    let mut data = std::mem::take(notes);
    for pass in 0..passes {
        let shift = pass as u32 * RADIX_BITS;
        count.fill(0);
        for note in &data {
            count[((tick(note) >> shift) & RADIX_MASK) as usize] += 1;
        }
        let mut sum = 0usize;
        for slot in count.iter_mut() {
            let n = *slot;
            *slot = sum;
            sum += n;
        }
        for note in &data {
            let digit = ((tick(note) >> shift) & RADIX_MASK) as usize;
            scratch[count[digit]] = *note;
            count[digit] += 1;
        }
        std::mem::swap(&mut data, &mut scratch);
    }
    *notes = data;
}

/// 可注入阈值的内核（单测用小阈值覆盖基数路径）。
fn sort_with_threshold(notes: &mut Vec<PackedNote>, threshold: usize) {
    sort_with_threshold_generic(
        notes,
        threshold,
        |note| note.start_tick,
        PackedNote {
            start_tick: 0,
            end_tick: 0,
            key: 0,
            velocity: 0,
            release_velocity: 0,
            channel: 0,
            track: 0,
        },
    );
}

fn sort_with_threshold_generic<T: Copy, F: Fn(&T) -> u32 + Copy>(
    notes: &mut Vec<T>,
    threshold: usize,
    tick: F,
    zero: T,
) {
    if notes.len() < threshold {
        notes.sort_by_key(|note| tick(note));
        return;
    }
    let (sorted, max_tick) = scan_start_ticks(notes, tick);
    if sorted {
        return;
    }
    radix_sort(notes, max_tick, tick, zero);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 确定性伪随机音符（LCG），start_tick 有重复以覆盖稳定性。
    fn notes_with_dups(n: usize, tick_span: u32) -> Vec<PackedNote> {
        let mut out = Vec::with_capacity(n);
        let mut state = 0x9E37_79B9_7F4A_7C15u64;
        for i in 0..n {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            let start = ((state >> 33) % tick_span as u64) as u32;
            out.push(PackedNote {
                start_tick: start,
                end_tick: start + 1 + (i % 60) as u32,
                key: (i % 128) as u8,
                velocity: 90,
                release_velocity: 0,
                channel: (i % 16) as u8,
                track: 0,
            });
        }
        out
    }

    fn reference(notes: &[PackedNote]) -> Vec<PackedNote> {
        let mut v = notes.to_vec();
        v.sort_by_key(|n| n.start_tick);
        v
    }

    /// 基数路径必须与标准库稳定排序逐元素一致（含重复 tick 的稳定顺序）。
    #[test]
    fn radix_matches_stable_sort_exactly() {
        let pristine = notes_with_dups(5000, 64);
        let expected = reference(&pristine);
        let mut got = pristine;
        sort_with_threshold(&mut got, 1024);
        assert_eq!(got, expected);
    }

    /// 已排序的大输入应被扫描短路（输出不变）。
    #[test]
    fn sorted_input_is_short_circuited() {
        let mut notes = notes_with_dups(4096, 4096);
        notes.sort_by_key(|n| n.start_tick);
        let before = notes.clone();
        sort_with_threshold(&mut notes, 1024);
        assert_eq!(notes, before);
    }

    /// 小输入走标准库路径，结果与参考一致。
    #[test]
    fn small_input_matches_reference() {
        let pristine = notes_with_dups(512, 32);
        let expected = reference(&pristine);
        let mut got = pristine;
        sort_with_threshold(&mut got, RADIX_MIN_NOTES);
        assert_eq!(got, expected);
    }

    /// 阈值边界（n == threshold）必须走基数路径且正确。
    #[test]
    fn threshold_boundary_uses_radix() {
        let pristine = notes_with_dups(2048, 16);
        let expected = reference(&pristine);
        let mut got = pristine;
        sort_with_threshold(&mut got, 2048);
        assert_eq!(got, expected);
    }

    /// 全部 start_tick 相同：不得 panic，顺序保持输入序（稳定）。
    #[test]
    fn all_same_tick_keeps_input_order() {
        let mut notes = notes_with_dups(3000, 1);
        let before = notes.clone();
        sort_with_threshold(&mut notes, 1024);
        assert_eq!(notes, before);
    }

    /// NoteEvent 批量排序同样必须与标准库稳定排序逐元素一致（含重复 tick）。
    #[test]
    fn note_event_radix_matches_stable_sort_exactly() {
        let mut pristine: Vec<NoteEvent> = notes_with_dups(5000, 64)
            .into_iter()
            .map(NoteEvent::from)
            .collect();
        // Mix in full field payloads so equality checks the whole record, not just tick.
        for (i, note) in pristine.iter_mut().enumerate() {
            note.velocity = (i % 128) as u8;
            note.channel = (i % 16) as u8;
            note.release_velocity = (i % 7) as u8;
        }
        let mut expected = pristine.clone();
        expected.sort_by_key(|note| note.start_tick);
        let mut got = pristine;
        sort_with_threshold_generic(
            &mut got,
            1024,
            |note| note.start_tick,
            NoteEvent::new(0, 0, 0, 0, 0),
        );
        assert_eq!(got, expected);
    }

    /// NoteEvent 已排序输入应被扫描短路且内容不变。
    #[test]
    fn note_event_sorted_input_short_circuits() {
        let mut notes: Vec<NoteEvent> = notes_with_dups(4096, 4096)
            .into_iter()
            .map(NoteEvent::from)
            .collect();
        notes.sort_by_key(|note| note.start_tick);
        let before = notes.clone();
        let info = sort_note_events_by_start_tick(&mut notes);
        assert!(info.sorted);
        assert_eq!(notes, before);
    }

    /// 元数据扫描：min/max 开始 tick 与范围结束 tick 必须与逐条扫描一致。
    #[test]
    fn note_event_scan_metadata_matches_reference() {
        let notes: Vec<NoteEvent> = notes_with_dups(5000, 64)
            .into_iter()
            .map(NoteEvent::from)
            .collect();
        let expected_min = notes.iter().map(|n| n.start_tick).min();
        let expected_max = notes.iter().map(|n| n.start_tick).max();
        let expected_end = notes.iter().map(|n| n.end_tick).max();
        let expected_range_end = notes
            .iter()
            .map(|n| n.end_tick.max(n.start_tick.saturating_add(1)))
            .max();
        let info = parallel::scan_note_events(&notes);
        assert_eq!(Some(info.min_start_tick), expected_min);
        assert_eq!(Some(info.max_start_tick), expected_max);
        assert_eq!(Some(info.max_end_tick), expected_end);
        assert_eq!(Some(info.range_end_tick), expected_range_end);
    }
}
