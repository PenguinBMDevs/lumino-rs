//! 剪贴板 v2 快速解码：按块并行还原为可直接落轨的 `NoteEvent` 分块。
//!
//! 单轨粘贴热路径（钢琴卷帘）直接消费本模块产物：
//! - 每块解码为一个 `Vec<NoteEvent>`（≤ `EVENT_CHUNK_CAPACITY`），
//!   与 `ChunkedList` 分块布局天然对齐，追加时无需再拷贝；
//! - 同时统计 min/max tick/key 与有序性，供编辑器直接设置选区边界与
//!   判断是否可走尾部追加快速路径；
//! - 旧版 v1 载荷仍走顺序解码，行为向后兼容。

use std::thread;

use super::v2::{clipboard_worker_count, parse_v2_block_spans};
use super::{ClipMeta, parse_clipboard_header};
use crate::chunked_list::EVENT_CHUNK_CAPACITY;
use crate::note_event::NoteEvent;

/// 解码后的音符分块及统计信息（供粘贴快速提交）。
#[derive(Debug)]
pub struct DecodedClipboardNotes {
    /// 剪贴板头部元数据。
    pub meta: ClipMeta,
    /// 按原顺序切分的 `NoteEvent` 块（每块长度 ≤ 50 万）。
    pub chunks: Vec<Vec<NoteEvent>>,
    /// 解码音符总数。
    pub count: usize,
    /// 最早/最晚开始 tick 与最大结束 tick。
    pub min_start_tick: u32,
    pub max_start_tick: u32,
    pub max_end_tick: u32,
    /// CPU 洋葱皮脏区右端：`max(max(end_tick, start_tick + 1))`。
    pub range_end_tick: u32,
    /// 解码后的最小/最大音高（用于选区包围盒）。
    pub min_key: u8,
    pub max_key: u8,
    /// 解码结果是否已按 `start_tick` 非降序排列。
    pub sorted: bool,
}

/// 解码参数（对同一载荷内所有音符相同）。
#[derive(Clone, Copy)]
struct DecodeParams {
    anchor_tick: f32,
    /// 仅当 ratio==1 且锚点/偏移落在 f32 精确整数范围内时启用整数快路径。
    anchor_int: Option<u32>,
    max_key: i32,
    ratio: f64,
    origin_key: i32,
}

impl DecodeParams {
    fn new(meta: &ClipMeta, anchor_tick: f32, max_key: u16, ratio: f64) -> Self {
        let anchor_int = if ratio == 1.0
            && anchor_tick.is_finite()
            && anchor_tick >= 0.0
            && anchor_tick.fract() == 0.0
            && anchor_tick <= 16_777_216.0
        {
            Some(anchor_tick as u32)
        } else {
            None
        };
        Self {
            anchor_tick,
            anchor_int,
            max_key: max_key as i32,
            ratio,
            origin_key: meta.origin_key as i32,
        }
    }
}

/// 与编辑器 `f32_to_tick` 同值的转换（无损整数优先，异常亚 tick 四舍五入）。
#[inline(always)]
fn f32_to_tick(tick: f32) -> u32 {
    if tick.fract() == 0.0 {
        tick as u32
    } else {
        tick.round() as u32
    }
}

/// 把一条记录的字段还原为 `NoteEvent`（与旧粘贴路径含 PPQN 重采样逐值一致）。
#[inline(always)]
fn make_note(
    tick_offset: u32,
    length: u32,
    key_offset: u8,
    velocity: u8,
    channel: u8,
    params: &DecodeParams,
) -> NoteEvent {
    let (start, end) = if let Some(anchor) = params.anchor_int {
        let start = anchor.saturating_add(tick_offset);
        let end = start.saturating_add(length);
        if start <= 16_777_216 && end <= 16_777_216 {
            (start, end)
        } else {
            f32_tick_pair(tick_offset, length, params)
        }
    } else {
        f32_tick_pair(tick_offset, length, params)
    };
    let key = (params.origin_key + key_offset as i32).clamp(0, params.max_key) as u8;
    NoteEvent::new(start, end, key, velocity, channel)
}

/// 走 f32 舍入路径（PPQN 不一致或锚点非整数时与旧路径逐值一致）。
#[inline]
fn f32_tick_pair(tick_offset: u32, length: u32, params: &DecodeParams) -> (u32, u32) {
    let to = if params.ratio == 1.0 {
        tick_offset as f64
    } else {
        (tick_offset as f64 * params.ratio).round()
    };
    let le = if params.ratio == 1.0 {
        length as f64
    } else {
        (length as f64 * params.ratio).round()
    };
    let tick = (params.anchor_tick + to as f32).max(0.0);
    let length_f = le as f32;
    (f32_to_tick(tick), f32_to_tick(tick + length_f))
}

#[inline(always)]
fn read_varint_fast(bytes: &[u8], pos: &mut usize, end: usize) -> Result<u32, String> {
    let mut value = 0u32;
    let mut shift = 0u32;
    loop {
        if *pos >= end {
            return Err("clipboard: v2 varint 越界".to_string());
        }
        let byte = bytes[*pos];
        *pos += 1;
        value |= ((byte & 0x7f) as u32) << shift;
        if byte & 0x80 == 0 {
            return Ok(value);
        }
        shift += 7;
        if shift >= 32 {
            return Err("clipboard: v2 varint 超长".to_string());
        }
    }
}

#[inline(always)]
fn read_u8_fast(bytes: &[u8], pos: &mut usize, end: usize) -> Result<u8, String> {
    if *pos >= end {
        return Err("clipboard: v2 字节越界".to_string());
    }
    let value = bytes[*pos];
    *pos += 1;
    Ok(value)
}

#[inline(always)]
fn read_u16_fast(bytes: &[u8], pos: &mut usize, end: usize) -> Result<u16, String> {
    if *pos + 2 > end {
        return Err("clipboard: v2 u16 越界".to_string());
    }
    let value = u16::from_le_bytes([bytes[*pos], bytes[*pos + 1]]);
    *pos += 2;
    Ok(value)
}

/// 单块/全局统计信息（有序性、范围包围盒）。
#[derive(Clone, Copy)]
struct NoteStats {
    sorted: bool,
    has_data: bool,
    first_start: u32,
    last_start: u32,
    min_start: u32,
    max_start: u32,
    max_end: u32,
    range_end: u32,
    min_key: u8,
    max_key: u8,
    count: usize,
}

impl NoteStats {
    const fn new() -> Self {
        Self {
            sorted: true,
            has_data: false,
            first_start: 0,
            last_start: 0,
            min_start: u32::MAX,
            max_start: 0,
            max_end: 0,
            range_end: 0,
            min_key: u8::MAX,
            max_key: 0,
            count: 0,
        }
    }

    #[inline(always)]
    fn record(&mut self, start: u32, end: u32, key: u8) {
        if !self.has_data {
            self.has_data = true;
            self.first_start = start;
            self.last_start = start;
            self.min_start = start;
            self.max_start = start;
            self.max_end = end;
            self.range_end = end.max(start.saturating_add(1));
            self.min_key = key;
            self.max_key = key;
            self.count = 1;
            return;
        }
        if start < self.last_start {
            self.sorted = false;
        }
        self.last_start = start;
        self.min_start = self.min_start.min(start);
        self.max_start = self.max_start.max(start);
        self.max_end = self.max_end.max(end);
        self.range_end = self.range_end.max(end.max(start.saturating_add(1)));
        self.min_key = self.min_key.min(key);
        self.max_key = self.max_key.max(key);
        self.count += 1;
    }

    /// 按块顺序合并：除范围外还校验跨块 tick 有序性。
    fn merge(&mut self, other: &NoteStats) {
        if !other.has_data {
            return;
        }
        if !self.has_data {
            *self = *other;
            return;
        }
        if !other.sorted || other.first_start < self.last_start {
            self.sorted = false;
        }
        self.last_start = other.last_start;
        self.min_start = self.min_start.min(other.min_start);
        self.max_start = self.max_start.max(other.max_start);
        self.max_end = self.max_end.max(other.max_end);
        self.range_end = self.range_end.max(other.range_end);
        self.min_key = self.min_key.min(other.min_key);
        self.max_key = self.max_key.max(other.max_key);
        self.count += other.count;
    }
}

/// 解码一个 v2 块为 `Vec<NoteEvent>` + 统计。
fn decode_block(
    block: &[u8],
    count: usize,
    params: &DecodeParams,
) -> Result<(Vec<NoteEvent>, NoteStats), String> {
    if block.len() < 4 {
        return Err("clipboard: v2 块头越界".to_string());
    }
    let end = block.len();
    let base_tick = u32::from_le_bytes([block[0], block[1], block[2], block[3]]);
    let mut pos = 4usize;
    let mut prev_abs = base_tick;
    let mut notes = Vec::with_capacity(count);
    let mut stats = NoteStats::new();
    for _ in 0..count {
        let delta = read_varint_fast(block, &mut pos, end)?;
        let abs = prev_abs.wrapping_add(delta);
        prev_abs = abs;
        let key_offset = read_u8_fast(block, &mut pos, end)?;
        let length = read_varint_fast(block, &mut pos, end)?;
        let velocity = read_u8_fast(block, &mut pos, end)?;
        let channel = read_u8_fast(block, &mut pos, end)?;
        let _track = read_u16_fast(block, &mut pos, end)?;
        let note = make_note(abs, length, key_offset, velocity, channel, params);
        stats.record(note.start_tick, note.end_tick, note.key);
        notes.push(note);
    }
    if pos != end {
        return Err("clipboard: v2 块存在未消费字节".to_string());
    }
    Ok((notes, stats))
}

struct DecodedBlock {
    notes: Vec<NoteEvent>,
    stats: NoteStats,
}

/// 兼容旧版 v1：顺序解码并按 50 万切成块。
fn decode_v1_notes(
    bytes: &[u8],
    meta: ClipMeta,
    params: DecodeParams,
) -> Result<DecodedClipboardNotes, String> {
    let total = meta.count as usize;
    let mut chunks: Vec<Vec<NoteEvent>> = Vec::new();
    let mut current: Vec<NoteEvent> = Vec::with_capacity(EVENT_CHUNK_CAPACITY.min(total).max(1));
    let mut stats = NoteStats::new();
    super::decode_clipboard_records(bytes, |tick, length, key, velocity, channel, _track| {
        let note = make_note(tick, length, key, velocity, channel, &params);
        stats.record(note.start_tick, note.end_tick, note.key);
        current.push(note);
        if current.len() == EVENT_CHUNK_CAPACITY {
            chunks.push(std::mem::take(&mut current));
            current = Vec::with_capacity(EVENT_CHUNK_CAPACITY);
        }
    })?;
    if !current.is_empty() {
        chunks.push(current);
    }
    if stats.count != total {
        return Err("clipboard: v1 解码记录数与头部不一致".to_string());
    }
    Ok(into_decoded(meta, chunks, stats))
}

fn into_decoded(
    meta: ClipMeta,
    chunks: Vec<Vec<NoteEvent>>,
    stats: NoteStats,
) -> DecodedClipboardNotes {
    if !stats.has_data {
        return DecodedClipboardNotes {
            meta,
            chunks,
            count: 0,
            min_start_tick: 0,
            max_start_tick: 0,
            max_end_tick: 0,
            range_end_tick: 0,
            min_key: 0,
            max_key: 0,
            sorted: true,
        };
    }
    DecodedClipboardNotes {
        meta,
        chunks,
        count: stats.count,
        min_start_tick: stats.min_start,
        max_start_tick: stats.max_start,
        max_end_tick: stats.max_end,
        range_end_tick: stats.range_end,
        min_key: stats.min_key,
        max_key: stats.max_key,
        sorted: stats.sorted,
    }
}

/// 解码到 `NoteEvent` 分块（v2 按块并行，v1 顺序兼容）。
pub(super) fn decode_clipboard_note_chunks(
    bytes: &[u8],
    anchor_tick: f32,
    max_key: u16,
    ratio: f64,
) -> Result<DecodedClipboardNotes, String> {
    crate::profiling::tracy_span!("midi.clipboard.decode_notes");
    let meta = parse_clipboard_header(bytes)?;
    let params = DecodeParams::new(&meta, anchor_tick, max_key, ratio);
    if bytes.get(4) == Some(&super::CLIP_VERSION_V1) {
        return decode_v1_notes(bytes, meta, params);
    }

    let spans = parse_v2_block_spans(bytes, meta.count)?;
    let total = meta.count as usize;
    if spans.is_empty() {
        if total != 0 {
            return Err("clipboard: v2 缺少数据块".to_string());
        }
        return Ok(into_decoded(meta, Vec::new(), NoteStats::new()));
    }
    let workers = clipboard_worker_count(spans.len(), total);
    let mut decoded_blocks: Vec<DecodedBlock> = Vec::with_capacity(spans.len());
    if workers <= 1 {
        for span in &spans {
            let (notes, stats) = decode_block(&bytes[span.start..span.end], span.count, &params)?;
            decoded_blocks.push(DecodedBlock { notes, stats });
        }
    } else {
        let blocks_per_worker = spans.len().div_ceil(workers);
        let group_count = spans.len().div_ceil(blocks_per_worker);
        let mut results: Vec<Result<Vec<DecodedBlock>, String>> =
            (0..group_count).map(|_| Ok(Vec::new())).collect();
        thread::scope(|scope| {
            for (group, out) in spans.chunks(blocks_per_worker).zip(results.iter_mut()) {
                scope.spawn(move || {
                    let mut local = Vec::with_capacity(group.len());
                    for span in group {
                        match decode_block(&bytes[span.start..span.end], span.count, &params) {
                            Ok((notes, stats)) => local.push(DecodedBlock { notes, stats }),
                            Err(error) => {
                                *out = Err(error);
                                return;
                            }
                        }
                    }
                    *out = Ok(local);
                });
            }
        });
        for result in results {
            let mut blocks = result?;
            decoded_blocks.append(&mut blocks);
        }
    }

    let mut stats = NoteStats::new();
    let mut chunks = Vec::with_capacity(decoded_blocks.len());
    for block in decoded_blocks {
        stats.merge(&block.stats);
        chunks.push(block.notes);
    }
    if stats.count != total {
        return Err("clipboard: v2 块记录数与头部不一致".to_string());
    }
    Ok(into_decoded(meta, chunks, stats))
}
