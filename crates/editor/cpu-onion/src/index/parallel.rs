//! `TrackIndex::build` 的按轨并行路径（P3）。
//!
//! 224M 音符文档单线程扫描索引约 1.9 s；这里把轨道切成连续分片，各线程
//! 独立聚合后再按轨序合并。合并语义与单线程逐字一致：
//! - 每轨的 `max_len` / `long_notes` / 音符数 / 最大 key 按分片顺序拼接；
//! - `measure_counts` 与长度直方图逐项饱和相加；
//! - `key_masks` 任一音符越过预估小节容量时整体清空（与单线程的
//!   `key_masks.clear(); key_mask_measures = 0` 同义）。
//!
//! 任一线程 panic 时返回 `None`，调用方退回单线程路径，绝不产出残缺索引。

use std::sync::Arc;
use std::sync::atomic::AtomicUsize;

use lumino_midi_model::{MidiDocument, NoteEvent};

use super::{
    LOOKBACK_TICKS, MAX_KEY_MASK_CELLS, SHORT_HISTOGRAM_TICKS, TrackIndex, grow_measure_buckets,
    occupancy::{self, OccupancyBuilder, OccupancyPlan, TrackOccupancy},
    short_percentile,
};

/// 单线程分片的聚合结果（按轨道切片，合并时按分片顺序拼接）。
struct IndexShard {
    max_len: Vec<u32>,
    long_notes: Vec<Vec<NoteEvent>>,
    measure_counts: Vec<u32>,
    track_note_counts: Vec<u64>,
    track_max_keys: Vec<u16>,
    length_histogram: Vec<u64>,
    key_masks: Vec<Vec<u128>>,
    key_masks_overflow: bool,
    long_note_count: u64,
    total_notes: u64,
    /// 本分片的占用桶表；`None` = 规划未启用或分片溢出（整体占用索引放弃）。
    occupancy: Option<Vec<Vec<u32>>>,
}

/// 并行构建索引；任一线程 panic 返回 `None`（调用方回退单线程）。
pub(super) fn build_parallel(document: &MidiDocument, workers: usize) -> Option<TrackIndex> {
    crate::profiling::tracy_span!("cpu_onion.index.build_scan");
    let track_count = document.notes.len();
    let measure_ticks = u32::from(document.division()).saturating_mul(4).max(1);
    let estimated_measures =
        (document.total_ticks() as usize / measure_ticks as usize).saturating_add(2);
    let key_mask_measures = if estimated_measures
        .saturating_mul(track_count)
        .le(&MAX_KEY_MASK_CELLS)
    {
        estimated_measures
    } else {
        0
    };
    // 大文档切细粒度分片（workers×4）均衡各轨音符数差异：固定 workers 等分
    // 时最慢分片 537ms / 均值 245ms；小块由 OS 调度，合并仍严格按分片顺序。
    let chunks = if track_count >= 256 {
        workers.saturating_mul(4).min(track_count)
    } else {
        workers.min(track_count)
    };
    let chunk = track_count.div_ceil(chunks).max(1);
    let occupancy_plan = occupancy::plan_occupancy(document.total_ticks(), track_count);
    let occupancy_used = Arc::new(AtomicUsize::new(0));
    let mut shards = std::thread::scope(|scope| {
        let mut handles = Vec::new();
        for worker in 0..chunks {
            let start = worker * chunk;
            let end = (start + chunk).min(track_count);
            if start >= end {
                continue;
            }
            let used = Arc::clone(&occupancy_used);
            handles.push(scope.spawn(move || {
                build_shard(
                    document,
                    start,
                    end,
                    measure_ticks,
                    key_mask_measures,
                    occupancy_plan,
                    used,
                )
            }));
        }
        let mut shards = Vec::with_capacity(handles.len());
        for handle in handles {
            shards.push(handle.join().ok()?);
        }
        Some(shards)
    })?;
    let occupancy = match occupancy_plan {
        Some(plan) => {
            let mut tables = Vec::with_capacity(shards.len());
            let mut complete = true;
            for shard in &mut shards {
                match shard.occupancy.take() {
                    Some(table) => tables.push(table),
                    None => {
                        complete = false;
                        break;
                    }
                }
            }
            complete.then(|| occupancy::merge(plan, tables)).flatten()
        }
        None => None,
    };
    Some(merge_shards(shards, measure_ticks, occupancy))
}

/// 聚合 `[start, end)` 轨道的分片。
#[allow(clippy::too_many_arguments)]
fn build_shard(
    document: &MidiDocument,
    start: usize,
    end: usize,
    measure_ticks: u32,
    key_mask_measures: usize,
    occupancy_plan: Option<OccupancyPlan>,
    occupancy_used: Arc<AtomicUsize>,
) -> IndexShard {
    crate::profiling::tracy_span!("cpu_onion.index.build_scan_worker");
    let count = end.saturating_sub(start);
    let mut max_len = vec![0u32; count];
    let mut long_notes: Vec<Vec<NoteEvent>> = (0..count).map(|_| Vec::new()).collect();
    let mut measure_counts = vec![0u32; 1];
    let mut track_note_counts = vec![0u64; count];
    let mut track_max_keys = vec![0u16; count];
    let mut length_histogram = vec![0u64; SHORT_HISTOGRAM_TICKS + 1];
    let mut key_masks = if key_mask_measures > 0 {
        vec![vec![0u128; key_mask_measures]; count]
    } else {
        Vec::new()
    };
    let mut key_masks_overflow = false;
    let mut long_note_count = 0u64;
    let mut total_notes = 0u64;
    let mut occupancy = occupancy_plan.map(|plan| OccupancyBuilder::new(plan, occupancy_used));

    for (local, notes) in document.notes.iter().skip(start).take(count).enumerate() {
        let track_id = (start + local) as u32;
        let mut track_max = 0u32;
        let mut track_max_key = 0u16;
        let mut track_notes = 0u64;
        for note in notes.iter() {
            if let Some(builder) = occupancy.as_mut() {
                builder.push_note(track_id, note);
            }
            let len = note.length();
            track_max = track_max.max(len);
            track_max_key = track_max_key.max(u16::from(note.key));
            length_histogram[(len as usize).min(SHORT_HISTOGRAM_TICKS)] += 1;
            if key_mask_measures > 0 && !key_masks_overflow && note.key < 128 {
                let first = (note.start_tick / measure_ticks) as usize;
                if first >= key_mask_measures {
                    key_masks_overflow = true;
                } else {
                    let last = ((note.end_tick / measure_ticks) as usize)
                        .min(key_mask_measures.saturating_sub(1));
                    let bit = 1u128 << (note.key as u32);
                    if let Some(slot) = key_masks.get_mut(local) {
                        for cell in &mut slot[first..=last] {
                            *cell |= bit;
                        }
                    }
                }
            }
            if len > LOOKBACK_TICKS
                && let Some(slot) = long_notes.get_mut(local)
            {
                slot.push(*note);
                long_note_count = long_note_count.saturating_add(1);
            }
            let measure = (note.start_tick / measure_ticks) as usize;
            grow_measure_buckets(&mut measure_counts, measure);
            if let Some(slot) = measure_counts.get_mut(measure) {
                *slot = slot.saturating_add(1);
            }
            track_notes = track_notes.saturating_add(1);
            total_notes = total_notes.saturating_add(1);
        }
        if let Some(builder) = occupancy.as_mut() {
            builder.finish_track(track_id);
        }
        if let Some(slot) = max_len.get_mut(local) {
            *slot = track_max;
        }
        if let Some(slot) = track_note_counts.get_mut(local) {
            *slot = track_notes;
        }
        if let Some(slot) = track_max_keys.get_mut(local) {
            *slot = track_max_key;
        }
    }

    IndexShard {
        max_len,
        long_notes,
        measure_counts,
        track_note_counts,
        track_max_keys,
        length_histogram,
        key_masks,
        key_masks_overflow,
        long_note_count,
        total_notes,
        occupancy: occupancy.and_then(OccupancyBuilder::finish),
    }
}

/// 按分片顺序合并聚合结果（与单线程逐轨扫描结果等价）。
fn merge_shards(
    shards: Vec<IndexShard>,
    measure_ticks: u32,
    occupancy: Option<Arc<TrackOccupancy>>,
) -> TrackIndex {
    let track_count: usize = shards.iter().map(|shard| shard.max_len.len()).sum();
    let mut max_len = Vec::with_capacity(track_count);
    let mut long_notes = Vec::with_capacity(track_count);
    let mut track_note_counts = Vec::with_capacity(track_count);
    let mut track_max_keys = Vec::with_capacity(track_count);
    let mut measure_counts = vec![0u32; 1];
    let mut length_histogram = vec![0u64; SHORT_HISTOGRAM_TICKS + 1];
    let mut key_masks: Vec<Vec<u128>> = Vec::new();
    let mut key_mask_measures = 0usize;
    let mut key_masks_overflow = false;
    let mut total_notes = 0u64;
    let mut long_note_count = 0u64;

    for shard in shards {
        max_len.extend(shard.max_len);
        long_notes.extend(shard.long_notes);
        track_note_counts.extend(shard.track_note_counts);
        track_max_keys.extend(shard.track_max_keys);
        total_notes = total_notes.saturating_add(shard.total_notes);
        long_note_count = long_note_count.saturating_add(shard.long_note_count);
        for (slot, value) in length_histogram.iter_mut().zip(shard.length_histogram) {
            *slot = slot.saturating_add(value);
        }
        if shard.measure_counts.len() > measure_counts.len() {
            measure_counts.resize(shard.measure_counts.len(), 0);
        }
        for (slot, value) in measure_counts.iter_mut().zip(shard.measure_counts) {
            *slot = slot.saturating_add(value);
        }
        key_masks_overflow |= shard.key_masks_overflow;
        if !key_masks_overflow && !shard.key_masks.is_empty() {
            if key_mask_measures == 0 {
                key_mask_measures = shard.key_masks.first().map_or(0, Vec::len);
            }
            key_masks.extend(shard.key_masks);
        }
    }
    if key_masks_overflow || key_masks.len() != track_count {
        key_masks.clear();
        key_mask_measures = 0;
    }

    TrackIndex {
        max_len,
        short_note_ticks: short_percentile(&length_histogram, total_notes),
        long_notes,
        long_note_count,
        measure_counts,
        measure_ticks,
        densest_measure: 0,
        densest_measure_notes: 0,
        total_notes,
        track_note_counts,
        track_max_keys,
        key_masks,
        key_mask_measures,
        occupancy,
        occupancy_extra: Vec::new(),
    }
}
