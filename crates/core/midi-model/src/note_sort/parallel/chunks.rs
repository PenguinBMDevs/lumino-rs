//! 单轨分块委托：按工作线程数并行稳定排序并直接写入 50 万分块。
//!
//! 从 `parallel.rs` 拆出以保持单文件 ≤600 行；桶计数、首趟扫描与散写内核
//! 仍在父模块，供此处编排及各趟复用。

use crate::chunked_list::EVENT_CHUNK_CAPACITY;
use crate::note_event::NoteEvent;
use crate::note_sort::RADIX_BITS;

use super::{
    NoteEventSortInfo, PassPlan, WritePtr, prepare_first_pass, prepare_pass, scatter_chunks_plan,
    scatter_contig_plan,
};

/// 音符分块排序统一入口（`workers` 小于等于可用并行度，调用方保证 ≥1）。
pub(super) fn sort_note_events_into_chunks_with_workers(
    mut notes: Vec<NoteEvent>,
    workers: usize,
) -> (Vec<Vec<NoteEvent>>, NoteEventSortInfo) {
    let n = notes.len();
    if n == 0 {
        return (Vec::new(), NoteEventSortInfo::empty());
    }
    let workers = workers.max(1);
    // 第一趟一次读入同时完成低 10 位桶计数与元数据扫描，避免排序前额外全量扫描。
    let (first_plan, info) = prepare_first_pass(&notes, workers);
    let chunk_count = n.div_ceil(EVENT_CHUNK_CAPACITY);
    let mut chunks: Vec<Vec<NoteEvent>> = (0..chunk_count)
        .map(|i| {
            Vec::with_capacity(EVENT_CHUNK_CAPACITY.min(n.saturating_sub(i * EVENT_CHUNK_CAPACITY)))
        })
        .collect();

    if info.sorted {
        for (i, chunk) in chunks.iter_mut().enumerate() {
            let start = i * EVENT_CHUNK_CAPACITY;
            let end = (start + EVENT_CHUNK_CAPACITY).min(n);
            chunk.extend_from_slice(&notes[start..end]);
        }
        return (chunks, info);
    }

    let chunk_ptrs: Vec<WritePtr> = chunks
        .iter_mut()
        .map(|chunk| WritePtr {
            ptr: chunk.as_mut_ptr(),
        })
        .collect();
    let bits = 32 - info.max_start_tick.leading_zeros() as usize;
    let passes = bits.div_ceil(RADIX_BITS as usize).max(1);

    if passes == 1 {
        scatter_chunks_plan(&notes, &chunk_ptrs, first_plan, 0);
    } else {
        // 前 passes-1 趟在输入缓冲与 scratch 之间乒乓，最后一趟直接写分块。
        let mut scratch = Vec::<NoteEvent>::with_capacity(n);
        let mut dst = WritePtr {
            ptr: scratch.as_mut_ptr(),
        };
        let mut other = WritePtr {
            ptr: notes.as_mut_ptr(),
        };
        scatter_contig_plan(&notes, &dst, first_plan, 0);
        // SAFETY: pass 0 的分布恰好写入 0..n 每个位置一次；
        // 若线程 panic，作用域会向上传播且不会执行到这里（scratch 长度为 0，
        // 析构时不会读取未初始化元素）。
        unsafe { scratch.set_len(n) };
        std::mem::swap(&mut dst.ptr, &mut other.ptr);
        for pass_idx in 1..passes {
            let shift = pass_idx as u32 * RADIX_BITS;
            let src: &[NoteEvent] = if pass_idx % 2 == 1 { &scratch } else { &notes };
            let plan: PassPlan = prepare_pass(src, shift, workers);
            if pass_idx == passes - 1 {
                scatter_chunks_plan(src, &chunk_ptrs, plan, shift);
                break;
            }
            scatter_contig_plan(src, &dst, plan, shift);
            std::mem::swap(&mut dst.ptr, &mut other.ptr);
        }
    }
    drop(chunk_ptrs);

    for (i, chunk) in chunks.iter_mut().enumerate() {
        let len = EVENT_CHUNK_CAPACITY.min(n.saturating_sub(i * EVENT_CHUNK_CAPACITY));
        // SAFETY: 最后一趟 scatter_chunks 已把每个全局输出位置 0..n 全部写入，
        // 对应分块前缀 0..len 均已初始化；若线程 panic，不会执行到此处。
        unsafe { chunk.set_len(len) };
    }
    (chunks, info)
}
