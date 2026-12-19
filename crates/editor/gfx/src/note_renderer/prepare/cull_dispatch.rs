//! cull 区间 dispatch 规划（纯逻辑，可单测）。
//!
//! 把「全局实例区间列表」按 chunk 切片换算为 chunk 内区间 → 每区间一次
//! compute dispatch（`CullRangeUniform` 动态 offset 槽位）。无计划时退回
//! 旧行为：每 chunk 一个 `(start=0, len=chunk_len)` 全量区间。

use crate::note_renderer::chunk::{ChunkLayout, MAX_CHUNKS, MAX_RANGE_SLOTS};
use crate::note_renderer::types::CullRange;

/// 单次 cull dispatch：目标 chunk + chunk 内实例子区间 + range uniform 槽位。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct CullDispatch {
    /// chunk 绑定组索引（同时是 indirect / cull uniform 槽位号）
    pub chunk_idx: usize,
    /// chunk 内起始实例索引（含）
    pub start: u32,
    /// 区间长度（实例数，> 0）
    pub len: u32,
    /// range uniform 槽位（动态 offset = slot × slot_align）
    pub slot: usize,
}

/// 计算本帧 cull dispatch 列表；返回实际槽位数。
///
/// 输入约束：
/// - `plan = None`：旧全量路径，每 chunk 一个区间（≤ [`MAX_CHUNKS`] 槽）；
/// - `plan = Some(ranges)`：`ranges` 为全局实例索引半开区间（排序、互不重叠），
///   只分发与各 chunk 相交的部分；空列表 = 不产生任何 dispatch；
/// - 总区间数超过 [`MAX_RANGE_SLOTS`] 时整帧回退全量区间（保证正确性；
///   调用方据此仍可读 `out` 得到完整覆盖）。
pub(super) fn build_cull_dispatches(
    out: &mut Vec<CullDispatch>,
    layout: &ChunkLayout,
    count: usize,
    plan: Option<&[CullRange]>,
    bind_group_count: usize,
) -> usize {
    out.clear();
    if count == 0 || bind_group_count == 0 {
        return 0;
    }
    let chunk_count = layout.chunk_count(count).min(MAX_CHUNKS);
    let dispatch_chunks = chunk_count.min(bind_group_count);

    match plan {
        None => {
            for chunk_idx in 0..dispatch_chunks {
                let (_, chunk_len) = layout.chunk_range(count, chunk_idx);
                if chunk_len > 0 {
                    push_dispatch(out, chunk_idx, 0, chunk_len_u32(chunk_len));
                }
            }
        }
        Some(ranges) => {
            let mut overflow = false;
            'chunks: for chunk_idx in 0..dispatch_chunks {
                let (chunk_start, chunk_len) = layout.chunk_range(count, chunk_idx);
                if chunk_len == 0 {
                    continue;
                }
                let chunk_end = chunk_start.saturating_add(chunk_len);
                for range in ranges {
                    let start = (range.start as usize).max(chunk_start);
                    let end = (range.end as usize).min(chunk_end);
                    if end <= start {
                        continue;
                    }
                    let Some(len) = u32::try_from(end - start).ok() else {
                        continue;
                    };
                    push_dispatch(
                        out,
                        chunk_idx,
                        u32::try_from(start - chunk_start).unwrap_or(u32::MAX),
                        len,
                    );
                    if out.len() > MAX_RANGE_SLOTS {
                        // 边构建边防爆：轨道/区间极多时不得先收集完再回退。
                        overflow = true;
                        break 'chunks;
                    }
                }
            }
            if overflow {
                out.clear();
                for chunk_idx in 0..dispatch_chunks {
                    let (_, chunk_len) = layout.chunk_range(count, chunk_idx);
                    if chunk_len > 0 {
                        push_dispatch(out, chunk_idx, 0, chunk_len_u32(chunk_len));
                    }
                }
            }
        }
    }
    out.len()
}

fn chunk_len_u32(len: usize) -> u32 {
    len.min(u32::MAX as usize) as u32
}

fn push_dispatch(out: &mut Vec<CullDispatch>, chunk_idx: usize, start: u32, len: u32) {
    let slot = out.len();
    out.push(CullDispatch {
        chunk_idx,
        start,
        len,
        slot,
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::note_renderer::types::NoteInstance;

    fn layout(per_chunk: usize) -> ChunkLayout {
        ChunkLayout {
            instances_per_chunk: per_chunk,
            slot_align: 256,
        }
    }

    fn range(start: u32, end: u32) -> CullRange {
        CullRange { start, end }
    }

    #[test]
    fn no_plan_dispatches_one_full_range_per_chunk() {
        let layout = layout(100);
        let mut out = Vec::new();
        let slots = build_cull_dispatches(&mut out, &layout, 250, None, 16);
        assert_eq!(slots, 3);
        assert_eq!(
            out,
            vec![
                CullDispatch {
                    chunk_idx: 0,
                    start: 0,
                    len: 100,
                    slot: 0
                },
                CullDispatch {
                    chunk_idx: 1,
                    start: 0,
                    len: 100,
                    slot: 1
                },
                CullDispatch {
                    chunk_idx: 2,
                    start: 0,
                    len: 50,
                    slot: 2
                },
            ]
        );
    }

    #[test]
    fn empty_plan_dispatches_nothing() {
        let layout = layout(100);
        let mut out = Vec::new();
        let slots = build_cull_dispatches(&mut out, &layout, 250, Some(&[]), 16);
        assert_eq!(slots, 0);
        assert!(out.is_empty());
    }

    #[test]
    fn plan_ranges_are_clipped_and_split_across_chunks() {
        let layout = layout(100);
        let mut out = Vec::new();
        let plan = [range(0, 10), range(95, 130), range(200, 260)];
        let slots = build_cull_dispatches(&mut out, &layout, 250, Some(&plan), 16);
        assert_eq!(slots, 4);
        assert_eq!(
            out,
            vec![
                CullDispatch {
                    chunk_idx: 0,
                    start: 0,
                    len: 10,
                    slot: 0
                },
                CullDispatch {
                    chunk_idx: 0,
                    start: 95,
                    len: 5,
                    slot: 1
                },
                CullDispatch {
                    chunk_idx: 1,
                    start: 0,
                    len: 30,
                    slot: 2
                },
                CullDispatch {
                    chunk_idx: 2,
                    start: 0,
                    len: 50,
                    slot: 3
                },
            ]
        );
    }

    #[test]
    fn plan_ranges_outside_data_count_are_clipped() {
        let layout = layout(100);
        let mut out = Vec::new();
        // [110, 999) 跨出数据总量 120：裁剪到 chunk1 内 [10, 20)
        let slots = build_cull_dispatches(&mut out, &layout, 120, Some(&[range(110, 999)]), 16);
        assert_eq!(slots, 1);
        assert_eq!(
            out[0],
            CullDispatch {
                chunk_idx: 1,
                start: 10,
                len: 10,
                slot: 0
            }
        );
    }

    #[test]
    fn bind_group_shortage_limits_chunks_dispatched() {
        let layout = layout(100);
        let mut out = Vec::new();
        let slots = build_cull_dispatches(&mut out, &layout, 250, None, 2);
        assert_eq!(slots, 2);
        assert!(out.iter().all(|d| d.chunk_idx < 2));
    }

    #[test]
    fn range_overflow_falls_back_to_full_chunks() {
        // 每 chunk 1 实例：3 chunk；构造 > MAX_RANGE_SLOTS 个区间迫使回退。
        let layout = layout(1);
        let mut out = Vec::new();
        let ranges: Vec<CullRange> = (0..(MAX_RANGE_SLOTS as u32 + 10))
            .map(|i| range(i % 3, (i % 3) + 1))
            .collect();
        let slots = build_cull_dispatches(&mut out, &layout, 3, Some(&ranges), 16);
        assert_eq!(slots, 3, "超槽位必须退回每 chunk 全量区间");
        assert!(out.iter().all(|d| d.start == 0 && d.len == 1));
    }

    #[test]
    fn empty_inputs_dispatch_nothing() {
        let layout = layout(100);
        let mut out = Vec::new();
        assert_eq!(
            build_cull_dispatches(&mut out, &layout, 0, None, 16),
            0,
            "空实例不 dispatch"
        );
        assert_eq!(
            build_cull_dispatches(&mut out, &layout, 50, None, 0),
            0,
            "无绑定组不 dispatch"
        );
    }

    #[test]
    fn note_instance_type_unchanged() {
        // 守门：本模块只消费全局区间，不依赖实例布局变化。
        assert_eq!(std::mem::size_of::<NoteInstance>(), 16);
    }
}
