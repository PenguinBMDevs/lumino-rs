//! 单分片流式编码：按 tick 事件驱动，滑动窗口桶合并 NoteOff / NoteOn / 小事件。
//!
//! 不落盘全局 NoteOff 排序数组：音符按 `start_tick` 扫描时，NoteOff 进入以
//! `end_tick & (ring_size - 1)` 为槽位的环形桶；桶内用固定内联数组避免每音符
//! 堆分配，溢出才进 HashMap。活动窗口不超过 `max_note_len`，因此 `ring_size`
//! 取大于等于 `max_note_len + 1` 的 2 的幂即可无冲突。槽位占用位图配合环形
//! 扫描给出最早待发 NoteOff tick，省掉每个音符数的堆比较。

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};

use super::encode::{FirstEvent, RestEncoder, build_first_prefix, pack_note_word};
use super::{FastEvent, FastTrackContext};

/// 每个 tick 桶内联容量；20M 均匀黑乐谱均值约 20，32 覆盖绝大多数 tick。
const BUCKET_INLINE: usize = 32;

/// 分片工作描述（按 start_tick 范围划分）。
#[derive(Clone, Copy)]
pub(super) struct PartitionWork {
    pub(super) lo: u64,
    pub(super) hi: u64,
    pub(super) small_range: (usize, usize),
    pub(super) on_range: (usize, usize),
    pub(super) cand_range: (usize, usize),
}

/// 分片编码输出：首事件待边界状态组装，`rest` 为其余事件的完整字节。
pub(super) struct PartitionBuf {
    pub(super) prefix: Vec<u8>,
    pub(super) rest: Vec<u8>,
    pub(super) final_len: usize,
    pub(super) first: Option<FirstEvent>,
    pub(super) last_tick: u32,
    pub(super) end_status: Option<u8>,
}

impl PartitionBuf {
    /// 顺序传播跨分片边界，生成首事件前缀并得到本片最终字节数。
    pub(super) fn finalize_prefix(&mut self, prev_tick: u32, prev_status: Option<u8>) -> bool {
        if let Some(first) = &self.first {
            self.prefix = build_first_prefix(first, prev_tick, prev_status);
            self.final_len = self.prefix.len() + self.rest.len();
            true
        } else {
            self.prefix.clear();
            self.final_len = 0;
            false
        }
    }
}

/// 流式编码一个分片。
pub(super) fn encode_partition_stream(
    ctx: &FastTrackContext<'_>,
    work: PartitionWork,
    max_note_len: u32,
    too_long: &AtomicBool,
) -> crate::error::ExportResult<PartitionBuf> {
    let capacity = partition_capacity(ctx, work)?;
    let mut encoder = RestEncoder::new(capacity);
    let mut buckets = OffBuckets::new(max_note_len);

    // 1) 起始 tick < lo、结束落在本片内的音符：只补 NoteOff（NoteOn 属于前一片）
    prime_prefix_notes(ctx, work, &mut buckets);

    // 2) 主循环：按事件 tick 归并 NoteOff / 小事件 / NoteOn
    let mut on_iter = NoteRangeIterLocal::new(ctx, work.on_range.0, work.on_range.1);
    let small_events = ctx.small().events();
    let mut small_i = work.small_range.0.min(small_events.len());
    let small_end = work.small_range.1.min(small_events.len());
    let mut group_ons = OnGroup::new();
    let mut search_base: u64 = work.lo;

    loop {
        let on_tick = on_iter.peek().map(|note| note.start_tick);
        let small_tick = (small_i < small_end).then(|| small_events[small_i].tick);
        let off_tick = buckets.next_tick(search_base);
        let Some(tick) = min3(on_tick, small_tick, off_tick) else {
            break;
        };

        // 同 tick 音符一次性消费：按当前块切片批量遍历（跨块时续扫同 tick）
        if on_tick == Some(tick) {
            group_ons.clear();
            consume_note_group(
                &mut on_iter,
                tick,
                work,
                &mut buckets,
                &mut group_ons,
                max_note_len,
                too_long,
            );
        }

        // priority 0：Meta / SysEx
        while small_i < small_end
            && small_events[small_i].tick == tick
            && small_events[small_i].priority == 0
        {
            emit_small(ctx, small_i, tick, &mut encoder);
            small_i += 1;
        }

        // priority 1：NoteOff（含刚加入的零长度 NoteOff）
        buckets.drain_if_present(tick, &mut encoder);

        // priority 2/3/4：小事件按稳定排序序写出
        while small_i < small_end && small_events[small_i].tick == tick {
            emit_small(ctx, small_i, tick, &mut encoder);
            small_i += 1;
        }

        // priority 5：NoteOn（仅当前 tick 有音符起点时写出本组）
        if on_tick == Some(tick) {
            group_ons.emit_once(tick, &mut encoder);
        }
        search_base = u64::from(tick) + 1;
    }

    let (rest, first, last_tick, end_status) = encoder.finish();
    Ok(PartitionBuf {
        prefix: Vec::new(),
        rest,
        final_len: 0,
        first,
        last_tick,
        end_status,
    })
}

/// 补入起始 tick 小于分片下界、但结束落在本片内的 NoteOff。
fn prime_prefix_notes(ctx: &FastTrackContext<'_>, work: PartitionWork, buckets: &mut OffBuckets) {
    if work.cand_range.0 >= work.on_range.0 {
        return;
    }
    let mut prefix = NoteRangeIterLocal::new(ctx, work.cand_range.0, work.on_range.0);
    while let Some(note) = prefix.peek() {
        let end_tick = note.end_tick.max(note.start_tick);
        let end64 = u64::from(end_tick);
        if end64 >= work.lo && end64 < work.hi {
            let word = pack_note_word(note.key, note.release_velocity, note.channel, 0x80);
            buckets.push(end_tick, word);
        }
        prefix.advance();
    }
}

/// 消费某个 tick 的全部音符起点：NoteOff 入桶、NoteOn 暂存；跨块时续扫同 tick。
#[inline(always)]
fn consume_note_group(
    on_iter: &mut NoteRangeIterLocal<'_, '_>,
    tick: u32,
    work: PartitionWork,
    buckets: &mut OffBuckets,
    group_ons: &mut OnGroup,
    max_note_len: u32,
    too_long: &AtomicBool,
) {
    loop {
        if on_iter.remaining == 0 {
            break;
        }
        let local = on_iter.local;
        let available = on_iter.slice.len() - local;
        let take = available.min(on_iter.remaining);
        let slice = &on_iter.slice[local..local + take];
        let mut consumed = 0usize;
        for note in slice {
            let start_tick = note.start_tick;
            if start_tick != tick {
                break;
            }
            // NoteEvent 为 repr(C) 且尾部 4 字节即 key/vel/release/channel
            let tail = unsafe {
                std::ptr::read_unaligned(
                    (note as *const lumino_midi_model::NoteEvent as *const u8)
                        .add(std::mem::offset_of!(lumino_midi_model::NoteEvent, key))
                        as *const u32,
                )
            };
            let raw_end = note.end_tick;
            let end_tick = if raw_end >= start_tick {
                raw_end
            } else {
                start_tick
            };
            if end_tick - start_tick > max_note_len {
                too_long.store(true, Ordering::Relaxed);
            }
            let key = (tail & 0xFF) as u8;
            let channel = ((tail >> 24) & 0x0F) as u8;
            let base = ((0x80 | channel) as u32) << 8 | (u32::from(key) << 16);
            if u64::from(end_tick) < work.hi {
                let word = base | (u32::from((tail >> 16) as u8 & 0x7F) << 24);
                buckets.push(end_tick, word);
            }
            let velocity = (tail >> 8) as u8 & 0x7F;
            group_ons.push(base | 0x1000 | (u32::from(velocity) << 24));
            consumed += 1;
        }
        on_iter.local += consumed;
        on_iter.remaining -= consumed;
        if consumed < take {
            break;
        }
        if on_iter.remaining == 0 || on_iter.local < on_iter.slice.len() {
            break;
        }
        on_iter.advance_chunk();
        if on_iter
            .slice
            .first()
            .is_none_or(|note| note.start_tick != tick)
        {
            break;
        }
    }
}

/// 同 tick 的 NoteOn 暂存组（内联数组覆盖常见和弦，溢出才进 Vec）。
struct OnGroup {
    inline: [u32; 64],
    len: usize,
    overflow: Vec<u32>,
}

impl OnGroup {
    #[inline(always)]
    fn new() -> Self {
        Self {
            inline: [0u32; 64],
            len: 0,
            overflow: Vec::new(),
        }
    }

    #[inline(always)]
    fn clear(&mut self) {
        self.len = 0;
        self.overflow.clear();
    }

    #[inline(always)]
    fn push(&mut self, payload: u32) {
        let len = self.len;
        if len < self.inline.len() {
            self.inline[len] = payload;
        } else {
            self.overflow.push(payload);
        }
        self.len = len + 1;
    }

    #[inline(always)]
    fn emit_once(&mut self, tick: u32, encoder: &mut RestEncoder) {
        let inline_count = self.len.min(self.inline.len());
        encoder.emit_note_batch(tick, &self.inline[..inline_count]);
        if self.len > self.inline.len() {
            encoder.emit_note_batch(tick, &self.overflow);
        }
        self.clear();
    }
}

/// 滑动窗口 NoteOff 桶：固定内联 + 位图找最早 tick。
struct OffBuckets {
    ring_size: usize,
    mask: usize,
    counts: Vec<u32>,
    data: Vec<u32>,
    bits: Vec<u64>,
    overflow: HashMap<u32, Vec<u32>>,
}

impl OffBuckets {
    fn new(max_note_len: u32) -> Self {
        let ring_size = (max_note_len as usize + 1).next_power_of_two().max(64);
        let words = ring_size / 64;
        Self {
            ring_size,
            mask: ring_size - 1,
            counts: vec![0u32; ring_size],
            data: vec![0u32; ring_size * BUCKET_INLINE],
            bits: vec![0u64; words],
            overflow: HashMap::new(),
        }
    }

    #[inline(always)]
    fn push(&mut self, tick: u32, payload: u32) {
        let slot = (tick as usize) & self.mask;
        // SAFETY: slot < ring_size；counts/data/bits 均按 ring_size 分配。
        let count = unsafe { *self.counts.get_unchecked(slot) };
        if count == 0 {
            unsafe {
                *self.bits.get_unchecked_mut(slot >> 6) |= 1u64 << (slot & 63);
            }
        }
        if (count as usize) < BUCKET_INLINE {
            let index = slot * BUCKET_INLINE + count as usize;
            // SAFETY: index < ring_size * BUCKET_INLINE
            unsafe {
                *self.data.get_unchecked_mut(index) = payload;
            }
        } else {
            self.overflow.entry(slot as u32).or_default().push(payload);
        }
        // SAFETY: 同上
        unsafe {
            *self.counts.get_unchecked_mut(slot) = count + 1;
        }
    }

    /// 找出 `base_tick`（含）之后最早待发的 NoteOff tick（按环形槽位顺序）。
    #[inline(always)]
    fn next_tick(&self, base_tick: u64) -> Option<u32> {
        if base_tick > u64::from(u32::MAX) {
            return None;
        }
        let start_slot = (base_tick as usize) & self.mask;
        let start_word = start_slot >> 6;
        let start_bit = start_slot & 63;
        // SAFETY: start_word < bits.len()（ring_size 至少 64 且是 2 的幂）
        let mut word = unsafe { *self.bits.get_unchecked(start_word) } & (!0u64 << start_bit);
        if word != 0 {
            let slot = (start_word << 6) + word.trailing_zeros() as usize;
            return Some(Self::slot_to_tick(
                base_tick,
                start_slot,
                slot,
                self.mask,
                self.ring_size,
            ));
        }
        for wi in (start_word + 1)..self.bits.len() {
            // SAFETY: wi < bits.len()
            word = unsafe { *self.bits.get_unchecked(wi) };
            if word != 0 {
                let slot = (wi << 6) + word.trailing_zeros() as usize;
                return Some(Self::slot_to_tick(
                    base_tick,
                    start_slot,
                    slot,
                    self.mask,
                    self.ring_size,
                ));
            }
        }
        for wi in 0..start_word {
            // SAFETY: wi < start_word < bits.len()
            word = unsafe { *self.bits.get_unchecked(wi) };
            if word != 0 {
                let slot = (wi << 6) + word.trailing_zeros() as usize;
                return Some(Self::slot_to_tick(
                    base_tick,
                    start_slot,
                    slot,
                    self.mask,
                    self.ring_size,
                ));
            }
        }
        if start_bit > 0 {
            word = unsafe { *self.bits.get_unchecked(start_word) } & ((1u64 << start_bit) - 1);
            if word != 0 {
                let slot = (start_word << 6) + word.trailing_zeros() as usize;
                return Some(Self::slot_to_tick(
                    base_tick,
                    start_slot,
                    slot,
                    self.mask,
                    self.ring_size,
                ));
            }
        }
        None
    }

    #[inline(always)]
    fn slot_to_tick(
        base_tick: u64,
        start_slot: usize,
        slot: usize,
        mask: usize,
        ring_size: usize,
    ) -> u32 {
        let delta = (slot + ring_size - start_slot) & mask;
        // 待发 tick 来自真实事件的 u32 tick，窗口内不回绕超过 u32::MAX
        (base_tick + delta as u64) as u32
    }

    #[inline(always)]
    fn drain_if_present(&mut self, tick: u32, encoder: &mut RestEncoder) {
        let slot = (tick as usize) & self.mask;
        // SAFETY: slot < ring_size
        let count = unsafe { *self.counts.get_unchecked(slot) };
        if count == 0 {
            return;
        }
        let inline_count = (count as usize).min(BUCKET_INLINE);
        let base = slot * BUCKET_INLINE;
        // SAFETY: base + inline_count <= ring_size * BUCKET_INLINE
        let inline_slice =
            unsafe { std::slice::from_raw_parts(self.data.as_ptr().add(base), inline_count) };
        encoder.emit_note_batch(tick, inline_slice);
        if (count as usize) > BUCKET_INLINE
            && let Some(extra) = self.overflow.remove(&(slot as u32))
        {
            encoder.emit_note_batch(tick, &extra);
        }
        // SAFETY: 同上
        unsafe {
            *self.counts.get_unchecked_mut(slot) = 0;
            *self.bits.get_unchecked_mut(slot >> 6) &= !(1u64 << (slot & 63));
        }
    }
}

#[inline(always)]
fn emit_small(ctx: &FastTrackContext<'_>, index: usize, tick: u32, encoder: &mut RestEncoder) {
    match ctx.small().to_fast(index) {
        FastEvent::Raw(bytes) => encoder.emit_raw(tick, bytes),
        FastEvent::Midi { status, data, len } => {
            encoder.emit_midi(tick, status, data[0], data[1], len >= 2);
        }
    }
}

#[inline(always)]
fn min3(a: Option<u32>, b: Option<u32>, c: Option<u32>) -> Option<u32> {
    match (a, b, c) {
        (None, None, None) => None,
        (Some(v), None, None) | (None, Some(v), None) | (None, None, Some(v)) => Some(v),
        (Some(v), None, Some(w)) | (Some(v), Some(w), None) | (None, Some(v), Some(w)) => {
            Some(v.min(w))
        }
        (Some(x), Some(y), Some(z)) => Some(x.min(y).min(z)),
    }
}

/// 每个事件的字节上界：MIDI 事件最多 4(delta)+1(status)+2(data)=7；
/// Raw 事件最多 4(delta)+body_len。
fn partition_capacity(
    ctx: &FastTrackContext<'_>,
    work: PartitionWork,
) -> crate::error::ExportResult<usize> {
    let on_count = work.on_range.1.saturating_sub(work.on_range.0);
    let cand_count = work
        .cand_range
        .1
        .saturating_sub(work.cand_range.0.min(work.cand_range.1));
    let small_events = ctx.small().events();
    let small_lo = work.small_range.0.min(small_events.len());
    let small_hi = work.small_range.1.min(small_events.len());
    let mut small_midi = 0usize;
    let mut small_raw = 0usize;
    let mut small_raw_body = 0usize;
    for event in &small_events[small_lo..small_hi] {
        if event.status == 0 {
            small_raw += 1;
            small_raw_body = small_raw_body
                .checked_add(event.body_len)
                .ok_or_else(|| crate::error::ExportError::Encoding("MIDI 小事件体过大".into()))?;
        } else {
            small_midi += 1;
        }
    }
    let midi_events = cand_count
        .checked_add(on_count)
        .and_then(|value| value.checked_add(small_midi))
        .ok_or_else(|| crate::error::ExportError::Encoding("MIDI 分片容量溢出".into()))?;
    let midi_bytes = midi_events
        .checked_mul(7)
        .ok_or_else(|| crate::error::ExportError::Encoding("MIDI 分片容量溢出".into()))?;
    let raw_bytes = small_raw
        .checked_mul(4)
        .and_then(|value| value.checked_add(small_raw_body))
        .ok_or_else(|| crate::error::ExportError::Encoding("MIDI 分片容量溢出".into()))?;
    midi_bytes
        .checked_add(raw_bytes)
        .and_then(|value| value.checked_add(32))
        .ok_or_else(|| crate::error::ExportError::Encoding("MIDI 分片容量溢出".into()))
}

/// 流式版本的范围迭代器（与旧 `encode.rs` 同构，避免每音符二次分支）。
struct NoteRangeIterLocal<'s, 'a> {
    chunks: &'s [&'a [lumino_midi_model::NoteEvent]],
    chunk_i: usize,
    slice: &'a [lumino_midi_model::NoteEvent],
    local: usize,
    remaining: usize,
}

impl<'s, 'a> NoteRangeIterLocal<'s, 'a> {
    fn new(ctx: &'s FastTrackContext<'a>, start: usize, end: usize) -> Self {
        let end = end.min(ctx.note_count());
        let start = start.min(end);
        if start >= end {
            return Self {
                chunks: ctx.chunks(),
                chunk_i: 0,
                slice: &[],
                local: 0,
                remaining: 0,
            };
        }
        let offsets = ctx.chunk_offsets();
        let mut chunk_i = offsets
            .partition_point(|&offset| offset <= start)
            .saturating_sub(1);
        while chunk_i < ctx.chunks().len()
            && start >= offsets[chunk_i] + ctx.chunks()[chunk_i].len()
        {
            chunk_i += 1;
        }
        let local = start.saturating_sub(offsets.get(chunk_i).copied().unwrap_or(start));
        Self {
            chunks: ctx.chunks(),
            chunk_i,
            slice: ctx.chunks().get(chunk_i).copied().unwrap_or(&[]),
            local,
            remaining: end - start,
        }
    }

    #[inline(always)]
    fn advance(&mut self) {
        if self.remaining == 0 {
            return;
        }
        self.remaining -= 1;
        self.local += 1;
        if self.local >= self.slice.len() {
            self.advance_chunk();
        }
    }

    #[inline(always)]
    fn peek(&self) -> Option<&'a lumino_midi_model::NoteEvent> {
        if self.remaining == 0 {
            None
        } else {
            // SAFETY: remaining > 0 时 local 位于当前 slice 内
            unsafe { Some(self.slice.get_unchecked(self.local)) }
        }
    }

    #[inline(always)]
    fn advance_chunk(&mut self) {
        self.chunk_i += 1;
        self.local = 0;
        while self.chunk_i < self.chunks.len()
            && unsafe { self.chunks.get_unchecked(self.chunk_i).is_empty() }
        {
            self.chunk_i += 1;
        }
        self.slice = self.chunks.get(self.chunk_i).copied().unwrap_or(&[]);
    }
}
