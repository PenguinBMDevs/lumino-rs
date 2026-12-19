//! 音符层 cull 范围裁剪计划 → 全局实例区间解析（纯逻辑，可单测）。
//!
//! 卷帘洋葱皮与走带共用同一份 `OnionCullPlan` 结构：UI 侧按文档排序给出每轨
//! 候选区间（轨道内音符索引），只是可见轨集合不同（洋葱皮按开关/范围/静音，
//! 走带按可见泳道/静音）；渲染线程在这里用当前段表（`OnionSegment`）把轨道内
//! 区间映射为全局实例区间。任何版本不匹配、流式会话进行中、段表与计划不一致
//! 都返回 `None`（旧全量 cull 兜底）。

use crate::render_thread::params::OnionCullPlan;
use crate::{ArrangementLodPlan, ArrangementNotePlan, CullRange};

use super::super::onion_segments::OnionSegment;

/// 解析 UI 的 cull 裁剪计划为全局实例区间列表。
///
/// 返回：
/// - `None`：不启用裁剪，退回旧全量 cull（默认/版本不匹配/流式进行中/计划与段表不一致）；
/// - `Some(ranges)`：只扫描这些全局实例区间（已按 `start` 升序合并相邻/重叠；
///   空列表 = 本帧没有可见候选，跳过全部 cull 分发）。
///
/// 安全不变量：
/// - 仅当 `plan.enabled && plan.data_seq == applied_seq`（且非流式）才启用——
///   确保 UI 计划与 GPU 数据/段表版本一致；
/// - 计划中 `hi` 超出段长、段偏移越界、同一轨多个段等异常一律整帧回退全量；
/// - 计划未列出的轨道视为不可见整轨跳过（与 `track_visible` 同源，见 UI 侧计算）；
///   计划列出但段表没有的轨道（如 CPU 单轨模式）直接跳过（GPU 无该轨数据）。
pub(super) fn resolve_track_cull_ranges(
    plan: &OnionCullPlan,
    applied_seq: u64,
    streaming: bool,
    segments: &[OnionSegment],
    total_instances: usize,
) -> Option<Vec<CullRange>> {
    if !plan.enabled || streaming || plan.data_seq != applied_seq {
        return None;
    }
    if total_instances > 0 && segments.is_empty() {
        return None;
    }

    let total_u32 = u32::try_from(total_instances).ok()?;
    let mut ranges: Vec<CullRange> = Vec::with_capacity(plan.tracks.len());
    for entry in &plan.tracks {
        let mut found: Option<OnionSegment> = None;
        for seg in segments {
            if seg.track_id == entry.track_id as usize {
                if found.is_some() {
                    // 同轨出现多段：段表非规范形态，无法安全映射轨道内索引。
                    return None;
                }
                found = Some(*seg);
            }
        }
        let Some(seg) = found else {
            // 段表无该轨：GPU 缓冲没有该轨实例（如 CPU 单轨模式仅驻留当前轨）。
            continue;
        };
        let seg_end = seg.offset.checked_add(seg.len)?;
        if seg_end > total_instances {
            return None;
        }
        let lo = entry.lo as usize;
        let hi = entry.hi as usize;
        if lo > hi || hi > seg.len {
            // 计划与段数据不一致：整帧回退全量，绝不静默漏音。
            return None;
        }
        if lo == hi {
            continue;
        }
        let start = seg.offset.checked_add(lo)?;
        let end = seg.offset.checked_add(hi)?;
        let start = u32::try_from(start).ok()?;
        let end = u32::try_from(end).ok()?;
        if end > total_u32 {
            return None;
        }
        ranges.push(CullRange { start, end });
    }

    // 段表可能不按 track_id 升序（TrackLayout/TrackDelta 历史变更）：排序并合并
    // 相邻/重叠区间，满足 cull dispatch 规划的「有序不重叠」输入契约。
    ranges.sort_unstable_by_key(|r| r.start);
    let mut merged: Vec<CullRange> = Vec::with_capacity(ranges.len());
    for r in ranges {
        if let Some(last) = merged.last_mut()
            && r.start <= last.end
        {
            last.end = last.end.max(r.end);
            continue;
        }
        merged.push(r);
    }
    Some(merged)
}

/// 解析走带渲染计划（cull + 可选 LOD）：LOD 只在 cull 版本栅栏解析成功时启用。
///
/// 版本不匹配 / 流式会话中 / 计划缺失时两者都返回 `None`（回退全量 cull + 精确渲染）。
pub(super) fn resolve_arrangement_note_plan(
    plan: Option<&ArrangementNotePlan>,
    applied_seq: u64,
    streaming: bool,
    segments: &[OnionSegment],
    total_instances: usize,
) -> (Option<Vec<CullRange>>, Option<ArrangementLodPlan>) {
    let Some(plan) = plan else {
        return (None, None);
    };
    let ranges = resolve_track_cull_ranges(
        &plan.cull,
        applied_seq,
        streaming,
        segments,
        total_instances,
    );
    let lod = if ranges.is_some() {
        plan.lod.clone()
    } else {
        None
    };
    (ranges, lod)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render_thread::params::OnionTrackCullRange;

    fn seg(track_id: usize, offset: usize, len: usize) -> OnionSegment {
        OnionSegment {
            track_id,
            offset,
            len,
        }
    }

    fn entry(track_id: u32, lo: u32, hi: u32) -> OnionTrackCullRange {
        OnionTrackCullRange { track_id, lo, hi }
    }

    fn plan(tracks: Vec<OnionTrackCullRange>) -> OnionCullPlan {
        OnionCullPlan {
            data_seq: 7,
            enabled: true,
            tracks,
        }
    }

    #[test]
    fn disabled_or_mismatched_plan_falls_back_to_full() {
        let segments = [seg(0, 0, 10)];
        let mut p = plan(vec![entry(0, 0, 5)]);
        p.enabled = false;
        assert!(resolve_track_cull_ranges(&p, 7, false, &segments, 10).is_none());

        let p = plan(vec![entry(0, 0, 5)]);
        assert!(
            resolve_track_cull_ranges(&p, 6, false, &segments, 10).is_none(),
            "序号不一致必须退回全量"
        );
        assert!(
            resolve_track_cull_ranges(&p, 7, true, &segments, 10).is_none(),
            "流式会话进行中必须退回全量"
        );
    }

    #[test]
    fn maps_track_ranges_to_global_and_sorts_also_merges_adjacent() {
        // 段表顺序故意非 track_id 升序；两段区间相邻 → 合并。
        let segments = [seg(2, 100, 20), seg(0, 0, 30), seg(1, 30, 70)];
        let p = plan(vec![
            entry(0, 10, 30), // global [10,30)
            entry(1, 0, 70),  // global [30,100) → 与 [10,30) 相邻合并
            entry(2, 5, 8),   // global [105,108)
        ]);
        let got =
            resolve_track_cull_ranges(&p, 7, false, &segments, 120).expect("版本匹配应启用裁剪");
        assert_eq!(
            got,
            vec![
                CullRange {
                    start: 10,
                    end: 100
                },
                CullRange {
                    start: 105,
                    end: 108
                },
            ]
        );
    }

    #[test]
    fn empty_plan_skips_everything_when_segments_exist() {
        let segments = [seg(0, 0, 10)];
        let p = plan(vec![]);
        assert_eq!(
            resolve_track_cull_ranges(&p, 7, false, &segments, 10),
            Some(vec![]),
            "计划启用且无可见候选 → 跳过整趟 cull"
        );
    }

    #[test]
    fn missing_segment_track_is_skipped_not_fatal() {
        // 如 CPU 单轨模式：UI 列出多轨，GPU 段表只有当前轨。
        let segments = [seg(0, 0, 10)];
        let p = plan(vec![entry(0, 2, 4), entry(5, 0, 10)]);
        let got = resolve_track_cull_ranges(&p, 7, false, &segments, 10).expect("应启用计划");
        assert_eq!(got, vec![CullRange { start: 2, end: 4 }]);
    }

    #[test]
    fn inconsistent_or_unsafe_segment_tables_fall_back_to_full() {
        // hi 超出段长
        let segments = [seg(0, 0, 10)];
        let p = plan(vec![entry(0, 0, 11)]);
        assert!(resolve_track_cull_ranges(&p, 7, false, &segments, 10).is_none());

        // 段偏移+长度越出总实例数
        let segments = [seg(0, 5, 10)];
        let p = plan(vec![entry(0, 0, 5)]);
        assert!(resolve_track_cull_ranges(&p, 7, false, &segments, 10).is_none());

        // 同轨多段：非规范段表
        let segments = [seg(0, 0, 5), seg(0, 5, 5)];
        let p = plan(vec![entry(0, 0, 5)]);
        assert!(resolve_track_cull_ranges(&p, 7, false, &segments, 10).is_none());

        // 有数据但段表为空
        let p = plan(vec![entry(0, 0, 5)]);
        assert!(resolve_track_cull_ranges(&p, 7, false, &[], 10).is_none());
    }

    #[test]
    fn empty_range_entries_produce_no_dispatch_and_len_zero_track_ok() {
        let segments = [seg(0, 0, 0), seg(1, 0, 10)];
        let p = plan(vec![entry(0, 0, 0), entry(1, 3, 3), entry(1, 4, 6)]);
        let got = resolve_track_cull_ranges(&p, 7, false, &segments, 10).expect("应启用计划");
        assert_eq!(got, vec![CullRange { start: 4, end: 6 }]);
    }

    #[test]
    fn empty_buffer_with_empty_segments_is_valid_empty_plan() {
        let p = plan(vec![]);
        assert_eq!(
            resolve_track_cull_ranges(&p, 7, false, &[], 0),
            Some(vec![])
        );
    }

    #[test]
    fn plan_default_is_disabled() {
        let p = OnionCullPlan::default();
        assert!(!p.enabled);
        assert_eq!(p.data_seq, 0);
        assert!(p.tracks.is_empty());
    }

    #[test]
    fn arrangement_plan_lod_requires_valid_cull_version_gate() {
        let plan = ArrangementNotePlan {
            cull: OnionCullPlan {
                data_seq: 7,
                enabled: true,
                tracks: vec![crate::OnionTrackCullRange {
                    track_id: 0,
                    lo: 0,
                    hi: 5,
                }],
            },
            lod: Some(ArrangementLodPlan {
                first_lane: 0,
                lane_count: 1,
                columns: 10,
                cell_px: 1.0,
                lane_colors: vec![0x0012_3456],
            }),
        };
        let segments = [seg(0, 0, 10)];
        let (ranges, lod) = resolve_arrangement_note_plan(Some(&plan), 7, false, &segments, 10);
        assert!(
            ranges.is_some() && lod.is_some(),
            "版本一致时 cull 与 LOD 同时启用"
        );

        let (ranges, lod) = resolve_arrangement_note_plan(Some(&plan), 6, false, &segments, 10);
        assert!(
            ranges.is_none() && lod.is_none(),
            "序号不匹配必须同时禁用 LOD"
        );
        let (ranges, lod) = resolve_arrangement_note_plan(Some(&plan), 7, true, &segments, 10);
        assert!(
            ranges.is_none() && lod.is_none(),
            "流式会话中必须同时禁用 LOD"
        );
        let (ranges, lod) = resolve_arrangement_note_plan(None, 7, false, &segments, 10);
        assert!(
            ranges.is_none() && lod.is_none(),
            "无计划必须回退精确全量路径"
        );
    }
}
