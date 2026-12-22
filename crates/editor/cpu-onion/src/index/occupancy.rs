//! 每轨时间占用倒排索引：Exact 渲染按窗口跳过窗口内没有音符的轨道。
//!
//! # 动机
//!
//! 25,384 轨 / 224M 音符黑乐谱在 Exact（精细渲染）下，每个 1~13px 的滚动窄条
//! 仍要遍历全部 25k 轨、逐轨做两次 `ChunkedList::partition_point` 二分；实测
//! `cpu_onion.band.tracks` 16.8 ms/帧，其中真正命中的轨只有 6.6 条。
//!
//! 倒排表把「轨 → tick 桶」倒过来存成「桶 → 升序轨 id 列表」：查询窗口时只
//! 合并窗口覆盖桶里的轨 id（升序去重），再交给现有 `draw_track`；绘制顺序仍是
//! 轨下标升序，first-wins 像素输出与全轨扫描逐像素一致。
//!
//! # 粒度与内存
//!
//! 25k 轨黑乐谱实测：桶宽 512 tick 时候选率 3.57%、条目 22.1 MiB；2048 tick
//! 时候选率 4.05%、条目 6.8 MiB，再放大桶宽候选率也几乎不变（约 4%）。故取
//! 2048 tick 为基准；文档更长时桶宽翻倍，桶数不超过 [`MAX_BUCKET_COUNT`]。
//!
//! 条目数超过 [`MAX_OCCUPANCY_ENTRIES`] 或音符越过桶容量时放弃建立（返回
//! `None`），调用方回退全轨扫描——优化绝不换 OOM 或漏画。
//!
//! # 增量编辑
//!
//! `TrackIndex` 的增量克隆只共享 `Arc<TrackOccupancy>`；插入音符 / 直写补齐的
//! 轨道记入 `occupancy_extra`，查询时与桶候选并集（删除不改表只产生陈旧候选，
//! 多扫不会错画）。`occupancy_extra` 超过 [`MAX_OCCUPANCY_EXTRA`] 时丢弃占用
//! 索引回退全扫。

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use lumino_midi_model::NoteEvent;

use super::LOOKBACK_TICKS;

/// 基础桶宽（tick）= 2048 = 2^11。
const BASE_BUCKET_SHIFT: u32 = 11;
/// 桶数上限（单轨桶表头 ≤ 16k 个 `Vec`，避免超长文档把内存耗在桶头上）。
const MAX_BUCKET_COUNT: usize = 16_384;
/// 倒排表条目上限（u32 个数；25k 轨黑乐谱实测约 1.78M ≈ 7 MiB）。
pub(super) const MAX_OCCUPANCY_ENTRIES: usize = 8_000_000;
/// 增量编辑额外候选轨上限；超过即丢弃占用索引回退全扫。
pub(super) const MAX_OCCUPANCY_EXTRA: usize = 512;

/// 占用索引规划（单线程 / 并行两条构建路径共用，保证结果一致）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct OccupancyPlan {
    /// 桶宽对数：桶宽 = `1 << bucket_shift`（≥ 11，即 2048 tick）。
    /// 用移位而非除法：索引构建逐音符切片 224M 次，运行时 u32 除法约占新增构建耗时 90%。
    pub(super) bucket_shift: u32,
    /// 桶数量（≥ 2）。
    pub(super) bucket_count: usize,
}

/// 规划桶宽与桶数；无轨道时返回 `None`。
pub(super) fn plan_occupancy(total_ticks: u32, track_count: usize) -> Option<OccupancyPlan> {
    if track_count == 0 {
        return None;
    }
    let mut bucket_shift = BASE_BUCKET_SHIFT;
    loop {
        let bucket_count = ((u64::from(total_ticks) >> bucket_shift) as usize).saturating_add(2);
        if bucket_count <= MAX_BUCKET_COUNT {
            return Some(OccupancyPlan {
                bucket_shift,
                bucket_count,
            });
        }
        if bucket_shift >= 31 {
            return None;
        }
        bucket_shift += 1;
    }
}

/// 倒排占用索引（只读、可跨 `TrackIndex` 克隆共享）。
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct TrackOccupancy {
    bucket_shift: u32,
    bucket_count: usize,
    /// 前缀和：桶 `b` 的轨列表为 `tracks[offsets[b]..offsets[b + 1]]`（升序）。
    offsets: Vec<u32>,
    tracks: Vec<u32>,
}

impl TrackOccupancy {
    /// 把窗口 `[tick_lo, tick_hi]` 的候选轨追加到 `out`，升序去重。
    ///
    /// 返回 `false` 表示窗口起点超出桶覆盖范围（保守回退全轨扫描）。
    pub(super) fn fill_candidates(
        &self,
        tick_lo: u32,
        tick_hi: u32,
        extra: &[u32],
        out: &mut Vec<u32>,
    ) -> bool {
        let query_lo = tick_lo.saturating_sub(LOOKBACK_TICKS);
        let first_bucket = (query_lo >> self.bucket_shift) as usize;
        if first_bucket >= self.bucket_count {
            return false;
        }
        let last_bucket = ((tick_hi >> self.bucket_shift) as usize).min(self.bucket_count - 1);
        for bucket in first_bucket..=last_bucket {
            let start = self.offsets.get(bucket).copied().unwrap_or(0) as usize;
            let end = self.offsets.get(bucket + 1).copied().unwrap_or(0) as usize;
            if let Some(slice) = self.tracks.get(start..end) {
                out.extend_from_slice(slice);
            }
        }
        out.extend_from_slice(extra);
        out.sort_unstable();
        out.dedup();
        true
    }

    /// 条目总数（诊断 plot）。
    pub(super) fn entries(&self) -> usize {
        self.tracks.len()
    }

    /// 倒排表占用字节数（诊断 plot）。
    pub(super) fn bytes(&self) -> usize {
        self.offsets.len().saturating_mul(4) + self.tracks.len().saturating_mul(4)
    }
}

/// 分片 / 顺序路径共用的桶表累加器（嵌在既有逐音符扫描循环内，不二次遍历音符）。
pub(super) struct OccupancyBuilder {
    plan: OccupancyPlan,
    buckets: Vec<Vec<u32>>,
    used: Arc<AtomicUsize>,
    overflow: bool,
    open: Option<(u32, u32)>,
}

impl OccupancyBuilder {
    pub(super) fn new(plan: OccupancyPlan, used: Arc<AtomicUsize>) -> Self {
        Self {
            plan,
            buckets: vec![Vec::new(); plan.bucket_count],
            used,
            overflow: false,
            open: None,
        }
    }

    /// 喂入一个音符（同一轨内必须按 `start_tick` 升序，与 `ChunkedList` 不变式一致）。
    ///
    /// `track` 为全局轨下标；同轨音符的桶区间在扫描中顺带合并，避免为每个音符
    /// 重复写同一批桶。
    #[inline]
    pub(super) fn push_note(&mut self, track: u32, note: &NoteEvent) {
        if self.overflow {
            return;
        }
        let lo = note.start_tick >> self.plan.bucket_shift;
        let end_tick = note.end_tick.saturating_sub(1);
        let hi = (end_tick >> self.plan.bucket_shift).max(lo);
        if lo as usize >= self.plan.bucket_count || hi as usize >= self.plan.bucket_count {
            self.overflow = true;
            self.open = None;
            return;
        }
        match self.open {
            Some((cur_lo, cur_hi)) if lo <= cur_hi.saturating_add(1) => {
                self.open = Some((cur_lo, cur_hi.max(hi)));
            }
            Some((cur_lo, cur_hi)) => {
                self.flush(track, cur_lo, cur_hi);
                self.open = Some((lo, hi));
            }
            None => self.open = Some((lo, hi)),
        }
    }

    /// 结束当前轨（刷新尚未闭合的区间）。
    pub(super) fn finish_track(&mut self, track: u32) {
        if self.overflow {
            self.open = None;
            return;
        }
        if let Some((lo, hi)) = self.open.take() {
            self.flush(track, lo, hi);
        }
    }

    fn flush(&mut self, track: u32, lo: u32, hi: u32) {
        if self.overflow {
            return;
        }
        let added = (hi - lo) as usize + 1;
        let previous = self.used.fetch_add(added, Ordering::Relaxed);
        if previous.saturating_add(added) > MAX_OCCUPANCY_ENTRIES {
            self.overflow = true;
            return;
        }
        for bucket in lo..=hi {
            if let Some(slot) = self.buckets.get_mut(bucket as usize) {
                slot.push(track);
            }
        }
    }

    /// 取出桶表；溢出 / 越界时返回 `None`（调用方放弃占用索引）。
    pub(super) fn finish(self) -> Option<Vec<Vec<u32>>> {
        if self.overflow {
            None
        } else {
            Some(self.buckets)
        }
    }
}

/// 合并各分片桶表为压平倒排表。
///
/// 分片按轨下标连续且升序，桶表内轨 id 天然升序，按分片顺序拼接即全局升序；
/// 结果与单线程路径逐字一致。任一分片溢出（`None`）时整体返回 `None`。
pub(super) fn merge(
    plan: OccupancyPlan,
    shards: Vec<Vec<Vec<u32>>>,
) -> Option<Arc<TrackOccupancy>> {
    if shards.is_empty() {
        return None;
    }
    let total: usize = shards
        .iter()
        .flat_map(|shard| shard.iter())
        .map(Vec::len)
        .sum();
    if total > MAX_OCCUPANCY_ENTRIES || total > u32::MAX as usize {
        return None;
    }
    let mut offsets = Vec::with_capacity(plan.bucket_count + 1);
    let mut tracks: Vec<u32> = Vec::with_capacity(total);
    offsets.push(0);
    for bucket in 0..plan.bucket_count {
        for shard in &shards {
            if let Some(items) = shard.get(bucket) {
                tracks.extend_from_slice(items);
            }
        }
        offsets.push(tracks.len() as u32);
    }
    Some(Arc::new(TrackOccupancy {
        bucket_shift: plan.bucket_shift,
        bucket_count: plan.bucket_count,
        offsets,
        tracks,
    }))
}
