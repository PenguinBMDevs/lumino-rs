//! 延迟音符轨道规划：分片边界、流式并行编码、跨片状态传播与块写出。

use super::small::SmallEvents;
use super::stream::{PartitionBuf, PartitionWork, encode_partition_stream};
use std::sync::atomic::{AtomicBool, Ordering};

use super::{
    FAST_ASSUMED_MAX_NOTE_LEN, FastTrackContext, MAX_CANDIDATE_RATIO, MAX_FAST_NOTE_LEN,
    MAX_PARTITIONS, MIN_NOTES_PER_PARTITION,
};
use crate::error::{ExportError, ExportResult};
use crate::midi::MidiTrackData;

/// 20M 音符轨道的快速编码计划（已编码为分片缓冲）。
pub(super) struct MidiFastTrackPlan {
    parts: Vec<PartitionBuf>,
    /// 音轨数据长度（不含 8 字节 `MTrk` 头，含末尾 4 字节 EndOfTrack）。
    track_len: u32,
}

impl MidiFastTrackPlan {
    /// 为一条延迟音符轨道建立快速计划；返回 `None` 表示应回退旧路径。
    pub(super) fn prepare(
        track: &MidiTrackData,
        include_globals: bool,
    ) -> ExportResult<Option<Self>> {
        let Some(deferred) = track.deferred_notes.as_ref() else {
            return Ok(None);
        };
        let note_count = deferred.len();
        if note_count == 0 {
            return Ok(None);
        }
        let chunks: Vec<&[lumino_midi_model::NoteEvent]> = deferred.chunk_slices().collect();
        let mut chunk_offsets = Vec::with_capacity(chunks.len());
        let mut acc = 0usize;
        for chunk in &chunks {
            chunk_offsets.push(acc);
            acc += chunk.len();
        }
        let workers = std::thread::available_parallelism()
            .map(|value| value.get())
            .unwrap_or(1)
            .clamp(1, MAX_PARTITIONS);
        let small = SmallEvents::build(track, include_globals)?;
        let ctx = FastTrackContext {
            chunks,
            chunk_offsets,
            note_count,
            small,
        };

        let desired = (note_count / MIN_NOTES_PER_PARTITION)
            .max(1)
            .min(workers)
            .min(note_count.max(1));
        let mut bounds: Vec<u64> = Vec::with_capacity(desired + 1);
        bounds.push(0);
        if desired > 1 {
            for k in 1..desired {
                let idx = ((note_count as u128 * k as u128) / desired as u128) as usize;
                let idx = idx.min(note_count - 1);
                let tick = note_tick_at(&ctx, idx) as u64;
                let prev = bounds.last().copied().unwrap_or(0);
                if tick > prev {
                    bounds.push(tick);
                }
            }
        }
        bounds.push(1u64 << 32);

        // 先按典型最大音符长度投机编码；所有音符都在分片扫描中校验，超长则
        // 精确扫描最大长度后重试（正确性不依赖猜测，只影响是否多跑一趟）。
        let Some((mut parts, too_long)) =
            Self::run_workers(&ctx, &bounds, deferred, FAST_ASSUMED_MAX_NOTE_LEN)?
        else {
            return Ok(None);
        };
        if too_long {
            let exact = scan_max_note_len(ctx.chunks(), workers)?;
            if exact > MAX_FAST_NOTE_LEN {
                return Ok(None);
            }
            let Some((retry_parts, retry_too_long)) =
                Self::run_workers(&ctx, &bounds, deferred, exact)?
            else {
                return Ok(None);
            };
            if retry_too_long {
                return Ok(None);
            }
            parts = retry_parts;
        }

        // 顺序传播跨片边界：首事件 delta varint 与状态字节省略取决于前片末状态
        let mut prev_tick = 0u32;
        let mut prev_status: Option<u8> = None;
        let mut track_data_len = 4usize; // EndOfTrack: 00 FF 2F 00
        for part in &mut parts {
            if part.finalize_prefix(prev_tick, prev_status) {
                track_data_len = track_data_len
                    .checked_add(part.final_len)
                    .ok_or_else(|| ExportError::Encoding("MIDI 音轨长度溢出".into()))?;
                prev_tick = part.last_tick;
                prev_status = part.end_status;
            }
        }
        let track_len = u32::try_from(track_data_len)
            .map_err(|_| ExportError::MidiWrite("midi chunk size exceeds 32 bit range".into()))?;
        Ok(Some(Self { parts, track_len }))
    }

    /// 按给定最大音符长度构造分片并并行编码；发现更长音符返回假设值哨兵。
    fn run_workers(
        ctx: &FastTrackContext<'_>,
        bounds: &[u64],
        deferred: &lumino_midi_model::chunked_list::ChunkedList<lumino_midi_model::NoteEvent>,
        assumed_max: u32,
    ) -> ExportResult<Option<(Vec<PartitionBuf>, bool)>> {
        let note_count = ctx.note_count();
        let mut total_candidates = 0usize;
        for pair in bounds.windows(2) {
            let lo = pair[0];
            let hi = pair[1];
            let cand_lo = lower_bound_notes(deferred, lo.saturating_sub(u64::from(assumed_max)));
            let cand_hi = lower_bound_notes(deferred, hi);
            total_candidates = total_candidates
                .checked_add(cand_hi.saturating_sub(cand_lo))
                .ok_or_else(|| ExportError::Encoding("MIDI 快速路径候选计数溢出".into()))?;
        }
        let candidate_limit = note_count
            .saturating_mul(MAX_CANDIDATE_RATIO)
            .saturating_add(1_000_000);
        if total_candidates > candidate_limit {
            return Ok(None);
        }
        let small_events = ctx.small().events();
        let mut works = Vec::with_capacity(bounds.len().saturating_sub(1));
        for pair in bounds.windows(2) {
            let lo = pair[0];
            let hi = pair[1];
            let small_range = (
                small_events.partition_point(|event| u64::from(event.tick) < lo),
                small_events.partition_point(|event| u64::from(event.tick) < hi),
            );
            let on_range = (
                lower_bound_notes(deferred, lo),
                lower_bound_notes(deferred, hi),
            );
            let cand_range = (
                lower_bound_notes(deferred, lo.saturating_sub(u64::from(assumed_max))),
                on_range.1,
            );
            works.push(PartitionWork {
                lo,
                hi,
                small_range,
                on_range,
                cand_range,
            });
        }
        let too_long = AtomicBool::new(false);
        let parts = if works.len() > 1 {
            let too_long_ref = &too_long;
            let joined = std::thread::scope(|scope| -> ExportResult<Vec<PartitionBuf>> {
                let mut handles = Vec::with_capacity(works.len());
                for work in works {
                    handles.push(scope.spawn(move || {
                        encode_partition_stream(ctx, work, assumed_max, too_long_ref)
                    }));
                }
                join_all(handles)
            });
            joined?
        } else if let Some(work) = works.first().copied() {
            vec![encode_partition_stream(ctx, work, assumed_max, &too_long)?]
        } else {
            Vec::new()
        };
        Ok(Some((parts, too_long.load(Ordering::Relaxed))))
    }

    /// 消耗式写出 `MTrk` 块：每个分片缓冲在拷贝线程内拷贝并就地释放，
    /// 释放与并行 memcpy 重叠，省掉独立 drop 线程的等待。
    pub(super) fn encode_chunk_consuming(self, dst: &mut [u8]) -> ExportResult<usize> {
        let Self { parts, track_len } = self;
        let chunk_len = 8usize
            .checked_add(track_len as usize)
            .ok_or_else(|| ExportError::MidiWrite("midi chunk size exceeds usize range".into()))?;
        if dst.len() < chunk_len {
            return Err(ExportError::Encoding(
                "MIDI 音轨输出缓冲空间不足".to_string(),
            ));
        }
        dst[0..4].copy_from_slice(b"MTrk");
        dst[4..8].copy_from_slice(&track_len.to_be_bytes());
        let data_len = track_len as usize - 4;
        let data = &mut dst[8..8 + data_len];
        let mut rest = data;
        let mut workers = Vec::with_capacity(parts.len());
        for part in parts {
            let (segment, tail) = rest.split_at_mut(part.final_len);
            rest = tail;
            workers.push((part, segment));
        }
        let non_empty = workers
            .iter()
            .filter(|(part, _)| part.final_len > 0)
            .count();
        if workers.len() > 1 && non_empty > 1 {
            let joined = std::thread::scope(|scope| -> ExportResult<()> {
                let mut handles = Vec::with_capacity(workers.len());
                for (part, segment) in workers {
                    handles.push(scope.spawn(move || -> ExportResult<()> {
                        copy_partition_owned(part, segment);
                        Ok(())
                    }));
                }
                join_all(handles)?;
                Ok(())
            });
            joined?;
        } else {
            for (part, segment) in workers {
                copy_partition_owned(part, segment);
            }
        }
        let eot_off = 8 + data_len;
        dst[eot_off..eot_off + 4].copy_from_slice(&[0x00, 0xFF, 0x2F, 0x00]);
        Ok(chunk_len)
    }

    /// 并行释放分片编码缓冲：12×13 MiB 的 `Vec` 顺序释放实测约 8 ms，
    /// 并行释放约 3 ms，避免释放阶段吃掉导出预算。
    pub(super) fn drop_parts_parallel(self) {
        let Self { parts, .. } = self;
        if parts.len() <= 1 {
            drop(parts);
            return;
        }
        std::thread::scope(|scope| {
            for part in parts {
                scope.spawn(move || drop(part));
            }
        });
    }

    /// 整条音轨块的字节数（8 字节 `MTrk` 头 + 数据）。
    pub(super) fn chunk_len(&self) -> ExportResult<usize> {
        8usize
            .checked_add(self.track_len as usize)
            .ok_or_else(|| ExportError::MidiWrite("midi chunk size exceeds usize range".into()))
    }

    /// 把 `MTrk` 块写入 `dst` 起始位置，返回写入字节数。
    pub(super) fn encode_chunk_into(&self, dst: &mut [u8]) -> ExportResult<usize> {
        let chunk_len = self.chunk_len()?;
        if dst.len() < chunk_len {
            return Err(ExportError::Encoding(
                "MIDI 音轨输出缓冲空间不足".to_string(),
            ));
        }
        dst[0..4].copy_from_slice(b"MTrk");
        dst[4..8].copy_from_slice(&self.track_len.to_be_bytes());
        let data_len = self.track_len as usize - 4;
        let data = &mut dst[8..8 + data_len];

        let non_empty = self.parts.iter().filter(|part| part.final_len > 0).count();
        if non_empty > 1 {
            let tasks = build_copy_tasks(&self.parts);
            let workers = COPY_WORKERS_MAX.min(tasks.len());
            // SAFETY: 每个任务的 dst 区间按顺序切分且互不重叠，覆盖整个 data 段；
            // 源缓冲在 self 中存活到作用域结束。
            if workers > 1 {
                let dst_base = data.as_mut_ptr() as usize;
                let joined = std::thread::scope(|scope| -> ExportResult<()> {
                    let mut handles = Vec::with_capacity(workers);
                    for worker in 0..workers {
                        let tasks_ref = &tasks;
                        handles.push(scope.spawn(move || -> ExportResult<()> {
                            // SAFETY: dst_base 指向 data，任务互不重叠。
                            unsafe {
                                let base = dst_base as *mut u8;
                                for task in tasks_ref.iter().skip(worker).step_by(workers) {
                                    std::ptr::copy_nonoverlapping(
                                        task.src.as_ptr(),
                                        base.add(task.dst),
                                        task.src.len(),
                                    );
                                }
                            }
                            Ok(())
                        }));
                    }
                    join_all(handles)?;
                    Ok(())
                });
                joined?;
            } else {
                copy_tasks_inline(&tasks, data);
            }
        } else if non_empty == 1 {
            for part in &self.parts {
                if part.final_len > 0 {
                    let prefix = &part.prefix;
                    let rest = &part.rest;
                    data[..prefix.len()].copy_from_slice(prefix);
                    data[prefix.len()..prefix.len() + rest.len()].copy_from_slice(rest);
                    break;
                }
            }
        }

        let eot_off = 8 + data_len;
        dst[eot_off..eot_off + 4].copy_from_slice(&[0x00, 0xFF, 0x2F, 0x00]);
        Ok(chunk_len)
    }
}

/// 写出阶段的并行拷贝线程上限（8 线程在本机 IO 带宽上优于 12 线程）。
const COPY_WORKERS_MAX: usize = 8;
/// 拷贝任务切片大小：让 12 个分片也能均摊到 8 个线程。
const COPY_CHUNK_BYTES: usize = 4 * 1024 * 1024;

struct CopyTask<'a> {
    src: &'a [u8],
    dst: usize,
}

/// 把各分片的前缀与主体拆成 4 MiB 块，目的偏移连续且互不重叠。
fn build_copy_tasks(parts: &[PartitionBuf]) -> Vec<CopyTask<'_>> {
    let mut tasks = Vec::new();
    let mut offset = 0usize;
    for part in parts {
        if part.final_len == 0 {
            continue;
        }
        for slice in [part.prefix.as_slice(), part.rest.as_slice()] {
            let mut rest = slice;
            while !rest.is_empty() {
                let take = rest.len().min(COPY_CHUNK_BYTES);
                tasks.push(CopyTask {
                    src: &rest[..take],
                    dst: offset,
                });
                offset += take;
                rest = &rest[take..];
            }
        }
    }
    tasks
}

fn copy_tasks_inline(tasks: &[CopyTask<'_>], data: &mut [u8]) {
    // SAFETY: 任务目的区间互不重叠且覆盖 data 的合法范围。
    unsafe {
        let base = data.as_mut_ptr();
        for task in tasks {
            std::ptr::copy_nonoverlapping(task.src.as_ptr(), base.add(task.dst), task.src.len());
        }
    }
}

/// 拷贝单个分片的 prefix + rest 到目标切片，函数返回时释放源缓冲。
fn copy_partition_owned(part: PartitionBuf, segment: &mut [u8]) {
    debug_assert_eq!(segment.len(), part.final_len);
    if part.final_len > 0 {
        let prefix_len = part.prefix.len();
        // SAFETY: segment 长度为 prefix+rest 之和；两段写入不重叠。
        unsafe {
            let dst = segment.as_mut_ptr();
            if prefix_len > 0 {
                std::ptr::copy_nonoverlapping(part.prefix.as_ptr(), dst, prefix_len);
            }
            if !part.rest.is_empty() {
                std::ptr::copy_nonoverlapping(
                    part.rest.as_ptr(),
                    dst.add(prefix_len),
                    part.rest.len(),
                );
            }
        }
    }
    drop(part);
}

fn join_all<'scope, T>(
    handles: Vec<std::thread::ScopedJoinHandle<'scope, ExportResult<T>>>,
) -> ExportResult<Vec<T>> {
    let mut values = Vec::with_capacity(handles.len());
    for handle in handles {
        match handle.join() {
            Ok(result) => values.push(result?),
            Err(_) => {
                return Err(ExportError::Encoding(
                    "MIDI 并行工作线程异常中止".to_string(),
                ));
            }
        }
    }
    Ok(values)
}

/// 并行扫描所有音符的最大长度（`max(end, start) - start`）。
fn scan_max_note_len(
    chunks: &[&[lumino_midi_model::NoteEvent]],
    workers: usize,
) -> ExportResult<u32> {
    if chunks.is_empty() {
        return Ok(0);
    }
    let scan_one = |slice: &[&[lumino_midi_model::NoteEvent]]| -> u32 {
        let mut max_len = 0u32;
        for chunk in slice {
            for note in *chunk {
                max_len = max_len.max(note.end_tick.max(note.start_tick) - note.start_tick);
            }
        }
        max_len
    };
    if workers <= 1 || chunks.len() == 1 {
        return Ok(scan_one(chunks));
    }
    let group_size = chunks.len().div_ceil(workers);
    std::thread::scope(|scope| -> ExportResult<u32> {
        let mut handles = Vec::new();
        for group in chunks.chunks(group_size) {
            handles.push(scope.spawn(move || scan_one(group)));
        }
        let mut max_len = 0u32;
        for handle in handles {
            match handle.join() {
                Ok(value) => max_len = max_len.max(value),
                Err(_) => {
                    return Err(ExportError::Encoding(
                        "MIDI 并行扫描线程异常中止".to_string(),
                    ));
                }
            }
        }
        Ok(max_len)
    })
}

fn note_tick_at(ctx: &FastTrackContext<'_>, index: usize) -> u32 {
    let offsets = ctx.chunk_offsets();
    let chunks = ctx.chunks();
    let mut chunk_i = offsets
        .partition_point(|&offset| offset <= index)
        .saturating_sub(1);
    while chunk_i < chunks.len() && index >= offsets[chunk_i] + chunks[chunk_i].len() {
        chunk_i += 1;
    }
    let local = index.saturating_sub(offsets.get(chunk_i).copied().unwrap_or(index));
    chunks
        .get(chunk_i)
        .and_then(|chunk| chunk.get(local))
        .map_or(0, |note| note.start_tick)
}

fn lower_bound_notes(
    deferred: &lumino_midi_model::chunked_list::ChunkedList<lumino_midi_model::NoteEvent>,
    tick: u64,
) -> usize {
    if tick >= (1u64 << 32) {
        deferred.len()
    } else {
        deferred.partition_point(tick as u32)
    }
}
