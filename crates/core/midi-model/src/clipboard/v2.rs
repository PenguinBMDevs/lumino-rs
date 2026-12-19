//! 剪贴板二进制格式 v2：分块帧 + 并行编解码。
//!
//! 背景：v1 是单条 delta 流，无法随机定位记录，只能单线程顺序扫 20M 条；
//! 且排序/粘贴期间还伴随多次全量转换。v2 将记录按块切分，每块自带首个
//! `base_tick` 与记录数，头部带块偏移表，从而支持：
//! - 编码端按源音轨分块并行编码（钢琴卷帘整轨复制）；
//! - 解码端按块并行还原，且每块产物可直接作为 `ChunkedList` 的一个分块；
//! - 保持 v1 相同的紧凑字段编码（delta varint），载荷体积基本不变。
//!
//! v2 头部布局（小端）：
//! `magic[4] version[1] flags[1] division[2] origin_tick[4] origin_key[1]
//!  track_hint[2] total_count[4] block_count[4]`
//! 随后是 `block_count` 个 12 字节表项：`offset u64 + note_count u32`，
//! 最后是各块数据；每块以 `base_tick u32` 开头，再接 `note_count` 条
//! 与 v1 同构的记录。

use std::thread;

use super::{CLIP_MAGIC, CLIP_VERSION, ClipRecord, HEADER_LEN, MIN_RECORD_BYTES};
use crate::chunked_list::EVENT_CHUNK_CAPACITY;
use crate::note_event::NoteEvent;

/// 每块最多携带的音符数（与 `ChunkedList` 单块容量一致）。
pub(super) const CLIP_BLOCK_NOTES: usize = EVENT_CHUNK_CAPACITY;
/// v2 固定头长度：19 字节公共头 + 4 字节块数。
pub(super) const V2_HEADER_FIXED_LEN: usize = HEADER_LEN + 4;
/// v2 块表项长度：offset u64 + note_count u32。
const V2_TABLE_ENTRY_LEN: usize = 12;
/// 合法块数量上限（防恶意载荷构造海量表项）。
const V2_MAX_BLOCKS: usize = 65_536;
/// 并行编解码工作线程上限（与主排序路径一致，避免超线程争用）。
pub(super) const MAX_CLIPBOARD_WORKERS: usize = 8;
/// 小载荷跳过线程启动开销的阈值。
pub(super) const PARALLEL_CLIPBOARD_MIN_NOTES: usize = 200_000;

/// 一个已编码的 v2 数据块。
pub(super) struct ClipboardBlock {
    pub(super) bytes: Vec<u8>,
    pub(super) count: u32,
}

/// v2 中一个块的字节范围与记录数。
#[derive(Debug, Clone, Copy)]
pub(super) struct BlockSpan {
    pub(super) start: usize,
    pub(super) end: usize,
    pub(super) count: usize,
}

/// 单条记录编码所需的字段（与 v1 记录体逐字段同构）。
#[derive(Clone, Copy)]
struct RecordFields {
    tick_offset: u32,
    key_offset: u8,
    length: u32,
    velocity: u8,
    channel: u8,
    track: u16,
}

/// 写一条记录的公共字段编码（与 v1 逐字节同构）。
#[inline(always)]
fn encode_record_fields(
    out: &mut Vec<u8>,
    buf: &mut [u8; 16],
    record: RecordFields,
    prev_abs: &mut u32,
) {
    let delta = record.tick_offset.wrapping_sub(*prev_abs);
    let mut n = 0usize;
    let mut v = delta;
    loop {
        let mut b = (v & 0x7f) as u8;
        v >>= 7;
        if v != 0 {
            b |= 0x80;
        }
        buf[n] = b;
        n += 1;
        if v == 0 {
            break;
        }
    }
    buf[n] = record.key_offset;
    n += 1;
    let mut v = record.length;
    loop {
        let mut b = (v & 0x7f) as u8;
        v >>= 7;
        if v != 0 {
            b |= 0x80;
        }
        buf[n] = b;
        n += 1;
        if v == 0 {
            break;
        }
    }
    buf[n] = record.velocity;
    n += 1;
    buf[n] = record.channel;
    n += 1;
    buf[n..n + 2].copy_from_slice(&record.track.to_le_bytes());
    n += 2;
    out.extend_from_slice(&buf[..n]);
    *prev_abs = record.tick_offset;
}

impl From<ClipRecord> for RecordFields {
    #[inline(always)]
    fn from(record: ClipRecord) -> Self {
        Self {
            tick_offset: record.tick_offset,
            key_offset: record.key_offset,
            length: record.length,
            velocity: record.velocity,
            channel: record.channel,
            track: record.track,
        }
    }
}

/// 组装 v2 头部 + 块表 + 块体。
fn assemble_v2(
    blocks: Vec<ClipboardBlock>,
    division: u16,
    origin_tick: u32,
    origin_key: u8,
    track_hint: u16,
    total_count: u32,
) -> Vec<u8> {
    let block_count = blocks.len();
    let table_end = V2_HEADER_FIXED_LEN + block_count * V2_TABLE_ENTRY_LEN;
    let body_len: usize = blocks.iter().map(|b| b.bytes.len()).sum();
    let mut out = Vec::with_capacity(table_end + body_len);
    out.extend_from_slice(&CLIP_MAGIC);
    out.push(CLIP_VERSION);
    out.push(0); // flags
    out.extend_from_slice(&division.to_le_bytes());
    out.extend_from_slice(&origin_tick.to_le_bytes());
    out.push(origin_key);
    out.extend_from_slice(&track_hint.to_le_bytes());
    out.extend_from_slice(&total_count.to_le_bytes());
    out.extend_from_slice(&(block_count as u32).to_le_bytes());
    let mut offset = table_end;
    for block in &blocks {
        out.extend_from_slice(&(offset as u64).to_le_bytes());
        out.extend_from_slice(&block.count.to_le_bytes());
        offset += block.bytes.len();
    }
    for block in blocks {
        out.extend_from_slice(&block.bytes);
    }
    debug_assert_eq!(out.len(), table_end + body_len);
    out
}

/// 通用记录流编码为 v2（按 50 万条分块，顺序编码）。
pub(super) fn encode_clipboard_v2(
    records: impl Iterator<Item = ClipRecord>,
    count_hint: usize,
    division: u16,
    origin_tick: u32,
    origin_key: u8,
    track_hint: u16,
) -> Vec<u8> {
    let mut iter = records;
    let per_block_cap = 4 + count_hint.clamp(1, CLIP_BLOCK_NOTES) * 9;
    let mut blocks = Vec::with_capacity(count_hint.div_ceil(CLIP_BLOCK_NOTES).max(1));
    let mut total_count = 0u32;
    while let Some(first) = iter.next() {
        let block_iter = std::iter::once(first).chain(iter.by_ref().take(CLIP_BLOCK_NOTES - 1));
        let first_tick = first.tick_offset;
        let mut bytes = Vec::with_capacity(per_block_cap);
        bytes.extend_from_slice(&first_tick.to_le_bytes());
        let mut prev_abs = first_tick;
        let mut buf = [0u8; 16];
        let mut block_count = 0u32;
        for record in block_iter {
            encode_record_fields(&mut bytes, &mut buf, record.into(), &mut prev_abs);
            block_count += 1;
        }
        total_count = total_count.wrapping_add(block_count);
        blocks.push(ClipboardBlock {
            bytes,
            count: block_count,
        });
    }
    assemble_v2(
        blocks,
        division,
        origin_tick,
        origin_key,
        track_hint,
        total_count,
    )
}

/// 编码单个 NoteEvent 分块（源分块直接成为一个 v2 块）。
fn encode_note_block(slice: &[NoteEvent], origin_tick: u32, origin_key: u8) -> ClipboardBlock {
    let count = slice.len();
    let base_tick = slice
        .first()
        .map(|n| n.start_tick.saturating_sub(origin_tick))
        .unwrap_or(0);
    let mut bytes = Vec::with_capacity(4 + count * 9);
    bytes.extend_from_slice(&base_tick.to_le_bytes());
    let mut prev_abs = base_tick;
    let mut buf = [0u8; 16];
    for note in slice {
        let abs = note.start_tick.saturating_sub(origin_tick);
        let key_offset = (note.key as i32 - origin_key as i32).max(0) as u8;
        let length = note.end_tick.saturating_sub(note.start_tick);
        encode_record_fields(
            &mut bytes,
            &mut buf,
            RecordFields {
                tick_offset: abs,
                key_offset,
                length,
                velocity: note.velocity,
                channel: note.channel,
                track: 0,
            },
            &mut prev_abs,
        );
    }
    ClipboardBlock {
        bytes,
        count: count as u32,
    }
}

/// 确定并行工作线程数。
pub(super) fn clipboard_worker_count(items: usize, total_notes: usize) -> usize {
    if total_notes < PARALLEL_CLIPBOARD_MIN_NOTES || items <= 1 {
        return 1;
    }
    let available = thread::available_parallelism()
        .map(|value| value.get())
        .unwrap_or(1);
    available.min(MAX_CLIPBOARD_WORKERS).min(items).max(1)
}

/// 并行编码 NoteEvent 分块（钢琴卷帘整轨全选复制热路径）。
///
/// `chunks` 中每个非空切片编码为一个 v2 块；返回完整 v2 载荷。
/// `origin_tick` 取首个音符的 `start_tick`（轨道按 tick 升序的不变式），
/// `origin_key` 取全量最小音高（并行扫描，保持与 v1 头语义一致）。
pub(super) fn encode_note_chunks_v2(
    chunks: &[&[NoteEvent]],
    division: u16,
    track_hint: u16,
) -> Vec<u8> {
    let nonempty: Vec<&[NoteEvent]> = chunks
        .iter()
        .copied()
        .filter(|slice| !slice.is_empty())
        .collect();
    let Some(first_note) = nonempty.first().and_then(|slice| slice.first()) else {
        return assemble_v2(Vec::new(), division, 0, 0, track_hint, 0);
    };
    let origin_tick = first_note.start_tick;
    let total_notes: usize = nonempty.iter().map(|slice| slice.len()).sum();
    let workers = clipboard_worker_count(nonempty.len(), total_notes);

    let origin_key = if workers <= 1 {
        nonempty
            .iter()
            .flat_map(|slice| slice.iter())
            .map(|note| note.key)
            .min()
            .unwrap_or(0)
    } else {
        let groups_per_worker = nonempty.len().div_ceil(workers);
        let group_count = nonempty.len().div_ceil(groups_per_worker);
        let mut mins = vec![u8::MAX; group_count];
        thread::scope(|scope| {
            for (group, out) in nonempty.chunks(groups_per_worker).zip(mins.iter_mut()) {
                scope.spawn(move || {
                    let mut min_key = u8::MAX;
                    for slice in group {
                        for note in *slice {
                            min_key = min_key.min(note.key);
                        }
                    }
                    *out = min_key;
                });
            }
        });
        mins.into_iter().min().unwrap_or(0)
    };

    let blocks: Vec<ClipboardBlock> = if workers <= 1 {
        nonempty
            .iter()
            .map(|slice| encode_note_block(slice, origin_tick, origin_key))
            .collect()
    } else {
        let groups_per_worker = nonempty.len().div_ceil(workers);
        let group_count = nonempty.len().div_ceil(groups_per_worker);
        let mut results: Vec<Vec<ClipboardBlock>> = (0..group_count).map(|_| Vec::new()).collect();
        thread::scope(|scope| {
            for (group, out) in nonempty.chunks(groups_per_worker).zip(results.iter_mut()) {
                scope.spawn(move || {
                    let mut local = Vec::with_capacity(group.len());
                    for slice in group {
                        local.push(encode_note_block(slice, origin_tick, origin_key));
                    }
                    *out = local;
                });
            }
        });
        results.into_iter().flatten().collect()
    };

    let total_count = total_notes as u32;
    assemble_v2(
        blocks,
        division,
        origin_tick,
        origin_key,
        track_hint,
        total_count,
    )
}

/// 校验 v2 头与块表，返回 `(table_end, block_count)`（不分配 spans）。
pub(super) fn validate_v2_table(bytes: &[u8], count: u32) -> Result<(usize, usize), String> {
    if bytes.len() < V2_HEADER_FIXED_LEN {
        return Err("clipboard: v2 头部过短".to_string());
    }
    let block_count = u32::from_le_bytes([bytes[19], bytes[20], bytes[21], bytes[22]]) as usize;
    let count = count as usize;
    if block_count == 0 {
        if count != 0 {
            return Err("clipboard: v2 缺少数据块".to_string());
        }
        return Ok((V2_HEADER_FIXED_LEN, 0));
    }
    if block_count > V2_MAX_BLOCKS || block_count > count {
        return Err("clipboard: v2 块数量非法".to_string());
    }
    let table_end = V2_HEADER_FIXED_LEN
        .checked_add(
            block_count
                .checked_mul(V2_TABLE_ENTRY_LEN)
                .ok_or_else(|| "clipboard: v2 块表长度溢出".to_string())?,
        )
        .ok_or_else(|| "clipboard: v2 块表长度溢出".to_string())?;
    if bytes.len() < table_end {
        return Err("clipboard: v2 块表越界".to_string());
    }

    let mut total = 0usize;
    let mut prev_offset: Option<usize> = None;
    let mut prev_count = 0usize;
    for index in 0..block_count {
        let base = V2_HEADER_FIXED_LEN + index * V2_TABLE_ENTRY_LEN;
        let offset_u64 = u64::from_le_bytes([
            bytes[base],
            bytes[base + 1],
            bytes[base + 2],
            bytes[base + 3],
            bytes[base + 4],
            bytes[base + 5],
            bytes[base + 6],
            bytes[base + 7],
        ]);
        let offset = usize::try_from(offset_u64)
            .map_err(|_| "clipboard: v2 块偏移超出地址空间".to_string())?;
        let note_count = u32::from_le_bytes([
            bytes[base + 8],
            bytes[base + 9],
            bytes[base + 10],
            bytes[base + 11],
        ]) as usize;
        if note_count == 0 || note_count > CLIP_BLOCK_NOTES {
            return Err("clipboard: v2 块音符数非法".to_string());
        }
        total = total
            .checked_add(note_count)
            .ok_or_else(|| "clipboard: v2 总音符数溢出".to_string())?;
        if index == 0 {
            if offset != table_end {
                return Err("clipboard: v2 首块偏移不紧接头".to_string());
            }
        } else {
            let prev = prev_offset.ok_or_else(|| "clipboard: v2 块表损坏".to_string())?;
            let block_len = offset
                .checked_sub(prev)
                .ok_or_else(|| "clipboard: v2 块偏移非递增".to_string())?;
            let min_len = 4usize
                .checked_add(
                    prev_count
                        .checked_mul(MIN_RECORD_BYTES)
                        .ok_or_else(|| "clipboard: v2 块最小长度溢出".to_string())?,
                )
                .ok_or_else(|| "clipboard: v2 块最小长度溢出".to_string())?;
            if block_len < min_len {
                return Err("clipboard: v2 块长度不足以容纳记录".to_string());
            }
        }
        prev_offset = Some(offset);
        prev_count = note_count;
    }
    if total != count {
        return Err("clipboard: v2 块音符总数与头部不一致".to_string());
    }
    let last_offset = prev_offset.ok_or_else(|| "clipboard: v2 块表损坏".to_string())?;
    if last_offset > bytes.len() {
        return Err("clipboard: v2 末块偏移越界".to_string());
    }
    let last_len = bytes.len() - last_offset;
    let min_last = 4usize
        .checked_add(
            prev_count
                .checked_mul(MIN_RECORD_BYTES)
                .ok_or_else(|| "clipboard: v2 末块最小长度溢出".to_string())?,
        )
        .ok_or_else(|| "clipboard: v2 末块最小长度溢出".to_string())?;
    if last_len < min_last {
        return Err("clipboard: v2 末块长度不足".to_string());
    }
    Ok((table_end, block_count))
}

/// 在已验证表的前提下收集块 spans。
pub(super) fn parse_v2_block_spans(bytes: &[u8], count: u32) -> Result<Vec<BlockSpan>, String> {
    let (table_end, block_count) = validate_v2_table(bytes, count)?;
    if block_count == 0 {
        return Ok(Vec::new());
    }
    let mut offsets = Vec::with_capacity(block_count);
    let mut counts = Vec::with_capacity(block_count);
    for index in 0..block_count {
        let base = V2_HEADER_FIXED_LEN + index * V2_TABLE_ENTRY_LEN;
        let offset_u64 = u64::from_le_bytes([
            bytes[base],
            bytes[base + 1],
            bytes[base + 2],
            bytes[base + 3],
            bytes[base + 4],
            bytes[base + 5],
            bytes[base + 6],
            bytes[base + 7],
        ]);
        let offset = usize::try_from(offset_u64)
            .map_err(|_| "clipboard: v2 块偏移超出地址空间".to_string())?;
        let note_count = u32::from_le_bytes([
            bytes[base + 8],
            bytes[base + 9],
            bytes[base + 10],
            bytes[base + 11],
        ]) as usize;
        offsets.push(offset);
        counts.push(note_count);
    }
    let mut spans = Vec::with_capacity(block_count);
    for index in 0..block_count {
        let start = offsets[index];
        let end = offsets.get(index + 1).copied().unwrap_or(bytes.len());
        spans.push(BlockSpan {
            start: if index == 0 { table_end } else { start },
            end,
            count: counts[index],
        });
    }
    Ok(spans)
}

/// 顺序解码 v2 记录到回调（供通用 API / 走带路径使用）。
pub(super) fn decode_v2_records(
    bytes: &[u8],
    count: u32,
    mut f: impl FnMut(u32, u32, u8, u8, u8, u16),
) -> Result<(), String> {
    let spans = parse_v2_block_spans(bytes, count)?;
    for span in spans {
        let block = &bytes[..span.end];
        let mut pos = span.start;
        let base_tick = u32::from_le_bytes([
            *block
                .get(pos)
                .ok_or_else(|| "clipboard: v2 块头越界".to_string())?,
            *block
                .get(pos + 1)
                .ok_or_else(|| "clipboard: v2 块头越界".to_string())?,
            *block
                .get(pos + 2)
                .ok_or_else(|| "clipboard: v2 块头越界".to_string())?,
            *block
                .get(pos + 3)
                .ok_or_else(|| "clipboard: v2 块头越界".to_string())?,
        ]);
        pos += 4;
        let mut prev_abs = base_tick;
        for _ in 0..span.count {
            let delta = super::read_varint(block, &mut pos)?;
            let abs = prev_abs.wrapping_add(delta);
            prev_abs = abs;
            let key_offset = super::rd_u8(block, &mut pos)?;
            let length = super::read_varint(block, &mut pos)?;
            let velocity = super::rd_u8(block, &mut pos)?;
            let channel = super::rd_u8(block, &mut pos)?;
            let track = super::rd_u16(block, &mut pos)?;
            f(abs, length, key_offset, velocity, channel, track);
        }
        if pos != span.end {
            return Err("clipboard: v2 块存在未消费字节".to_string());
        }
    }
    Ok(())
}
