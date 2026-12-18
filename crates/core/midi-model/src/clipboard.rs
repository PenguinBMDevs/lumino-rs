//! 剪贴板音符二进制载体（Lumino 程序本体间同步，紧凑 / 流式 / 内存友好）
//!
//! 设计目标：跨 Lumino 实例复制粘贴 10M 级音符时，剪贴板载荷内存 < 100MB、单程 < 500ms。
//! 文本 JSON 在该量级序列化字符串即 500MB+，故改用紧凑二进制：
//! - **MIDI 风格 delta 编码 tick**（LEB128 变长），密集黑键下每音符 tick 仅 ~1 字节
//! - 其余字段定长/变长打包：`key_offset` u8 / `length` varint / `velocity` u8 / `channel` u8 / `track` u16
//! - **流式编码**（不物化 `Vec<NoteEvent>`）；**分块解码**（不物化全量 `Vec`，按块回调）
//! - 载荷自带源 `division`，供粘贴端 PPQN 一致性重采样（多一次同步计算）
//!
//! 前置约定：输入的 `ClipRecord` 流须按 `tick_offset` **升序**（复制端按文档 tick 顺序遍历即天然满足）。

use crate::note_event::NoteEvent;

/// Domino（TAKABO SOFT）剪贴板互通：格式 `MidiPortalSequence` 的解析/编码。
pub mod domino;
mod v2;
mod v2_decode;
pub use domino::{
    CLIPBOARD_FORMAT, PORTAL_MAGIC, decode_domino_clipboard, encode_domino_clipboard,
};
pub use v2_decode::DecodedClipboardNotes;

/// 剪贴板载荷魔数（"LUMC" = Lumino Clip）
pub const CLIP_MAGIC: [u8; 4] = *b"LUMC";
/// 当前格式版本（v2：分块帧，支持并行编解码）。
pub const CLIP_VERSION: u8 = 2;
/// 旧版单流格式版本（仅解码兼容）。
pub const CLIP_VERSION_V1: u8 = 1;

/// 单条剪贴板音符记录（相对 origin 的偏移，紧凑）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClipRecord {
    /// 相对 `origin_tick` 的 tick 偏移（编码时按 MIDI 风格做 delta 累积为绝对偏移）
    pub tick_offset: u32,
    /// 音符时长（tick）：`end_tick - start_tick`
    pub length: u32,
    /// 相对 `origin_key` 的键偏移（0-127，u8 足够）
    pub key_offset: u8,
    pub velocity: u8,
    pub channel: u8,
    /// 相对锚点**视觉轨**的偏移（不是文档轨索引）
    ///
    /// 钢琴卷帘为单轨编辑器，恒写 0；走带写 `visual - origin_visual`。
    /// 绝对落轨由粘贴端结合载荷锚点解析，`record_to_note_event` 不消费本字段。
    pub track: u16,
}

impl ClipRecord {
    #[inline]
    pub fn new(
        tick_offset: u32,
        length: u32,
        key_offset: u8,
        velocity: u8,
        channel: u8,
        track: u16,
    ) -> Self {
        Self {
            tick_offset,
            length,
            key_offset,
            velocity,
            channel,
            track,
        }
    }
}

/// 剪贴板载荷头（解码后回传的元数据）
#[derive(Debug, Clone, Copy)]
pub struct ClipMeta {
    /// 源工程 PPQN（供粘贴端一致性重采样）
    pub division: u16,
    /// `ClipRecord::tick_offset` 的锚点绝对 tick
    pub origin_tick: u32,
    /// `ClipRecord::key_offset` 的锚点音高
    pub origin_key: u8,
    /// 锚点视觉轨；走带二进制子格式复用为哨兵值以区分载荷来源
    pub track_hint: u16,
    /// 记录总数（来自载荷头，属不可信字段，容量需按载荷长度夹紧）
    pub count: u32,
}

const HEADER_LEN: usize = 4 + 1 + 1 + 2 + 4 + 1 + 2 + 4; // 19

/// 单条记录的最小字节数（DEBT-02 #119）：
/// delta varint(≥1) + key(1) + length varint(≥1) + velocity(1) + channel(1) + track(2)。
const MIN_RECORD_BYTES: usize = 7;

/// 记录预分配上限（DEBT-02 #119）：损坏/恶意载荷的 `count` 可达 42.9 亿，
/// 直接 `with_capacity(count)` 会诱发 ~68GB 预分配（OOM abort）。实际记录数
/// 不可能超过载荷字节数 / 单条最小字节数，据此夹紧。
#[inline]
fn record_capacity_hint(payload_len: usize, count: usize) -> usize {
    count.min(payload_len / MIN_RECORD_BYTES + 1)
}

#[inline]
fn read_varint(buf: &[u8], pos: &mut usize) -> Result<u32, String> {
    let mut v: u32 = 0;
    let mut shift = 0u32;
    loop {
        let b = *buf
            .get(*pos)
            .ok_or_else(|| "clipboard: varint 越界".to_string())?;
        *pos += 1;
        v |= ((b & 0x7f) as u32) << shift;
        if b & 0x80 == 0 {
            break;
        }
        shift += 7;
        if shift >= 32 {
            return Err("clipboard: varint 超长".to_string());
        }
    }
    Ok(v)
}

#[inline]
fn rd_u8(buf: &[u8], pos: &mut usize) -> Result<u8, String> {
    let b = *buf
        .get(*pos)
        .ok_or_else(|| "clipboard: 字节越界".to_string())?;
    *pos += 1;
    Ok(b)
}

#[inline]
fn rd_u16(buf: &[u8], pos: &mut usize) -> Result<u16, String> {
    let a = *buf
        .get(*pos)
        .ok_or_else(|| "clipboard: u16 越界".to_string())?;
    let b = *buf
        .get(*pos + 1)
        .ok_or_else(|| "clipboard: u16 越界".to_string())?;
    *pos += 2;
    Ok(u16::from_le_bytes([a, b]))
}

/// 流式编码：输入 `ClipRecord` 迭代器（按 `tick_offset` 升序），输出紧凑二进制载荷。
///
/// 不在堆上物化 `Vec<NoteEvent>` 或 `Vec<ClipRecord>`，仅累积最终 `Vec<u8>`（即剪贴板载荷本身）。
///
/// `count` 为记录总数（调用方第一遍扫描已得知），用于精确预分配 `Vec<u8>` 容量。
/// `filter_map` / `flat_map` 等迭代器的 `size_hint` 下界为 0，若不显式传入 `count`，
/// 10MB 级载荷会反复 realloc 搬迁（~20 次深拷贝），这是钢琴卷帘「全选」复制的隐性悬崖。
pub fn encode_clipboard(
    records: impl Iterator<Item = ClipRecord>,
    count: usize,
    division: u16,
    origin_tick: u32,
    origin_key: u8,
    track_hint: u16,
) -> Vec<u8> {
    crate::profiling::tracy_span!("midi.clipboard.encode");
    v2::encode_clipboard_v2(
        records,
        count,
        division,
        origin_tick,
        origin_key,
        track_hint,
    )
}

/// 整轨 `NoteEvent` 分块并行编码为 v2 剪贴板载荷。
///
/// 供钢琴卷帘「全选复制」热路径使用：按源 `ChunkedList` 分块并行编码，
/// 避免逐条构造 `ClipRecord` 与单线程扫描；返回的头部 origin_tick/origin_key
/// 与 v1 语义保持一致。空输入返回空块表载荷。
pub fn encode_clipboard_note_chunks(
    chunks: &[&[NoteEvent]],
    division: u16,
    track_hint: u16,
) -> Vec<u8> {
    crate::profiling::tracy_span!("midi.clipboard.encode_note_chunks");
    v2::encode_note_chunks_v2(chunks, division, track_hint)
}

/// 解码为 `NoteEvent` 分块（v2 并行；v1 顺序兼容）。
///
/// 供单轨粘贴快速路径使用：`anchor_tick` 为粘贴锚点（f32，与旧路径一致），
/// `max_key` 为目标可见键盘上限，`ratio` 为目标/源 PPQN 比。
pub fn decode_clipboard_note_chunks(
    bytes: &[u8],
    anchor_tick: f32,
    max_key: u16,
    ratio: f64,
) -> Result<DecodedClipboardNotes, String> {
    v2_decode::decode_clipboard_note_chunks(bytes, anchor_tick, max_key, ratio)
}

/// 解析头部，返回元数据（不含 body 偏移）。
pub fn parse_clipboard_header(bytes: &[u8]) -> Result<ClipMeta, String> {
    parse_header(bytes).map(|(m, _)| m)
}

/// 解析头部并返回元数据与 body 起始偏移。
fn parse_header(bytes: &[u8]) -> Result<(ClipMeta, usize), String> {
    if bytes.len() < HEADER_LEN {
        return Err("clipboard: 载荷过短".to_string());
    }
    if bytes[0..4] != CLIP_MAGIC {
        return Err("clipboard: 魔数不匹配".to_string());
    }
    let version = bytes[4];
    if version != CLIP_VERSION_V1 && version != CLIP_VERSION {
        return Err(format!("clipboard: 不支持的版本 {version}"));
    }
    let division = u16::from_le_bytes([bytes[6], bytes[7]]);
    let origin_tick = u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]);
    let origin_key = bytes[12];
    let track_hint = u16::from_le_bytes([bytes[13], bytes[14]]);
    let count = u32::from_le_bytes([bytes[15], bytes[16], bytes[17], bytes[18]]);
    let meta = ClipMeta {
        division,
        origin_tick,
        origin_key,
        track_hint,
        count,
    };
    let body_start = if version == CLIP_VERSION_V1 {
        HEADER_LEN
    } else {
        let (table_end, _) = v2::validate_v2_table(bytes, count)?;
        table_end
    };
    Ok((meta, body_start))
}

/// 分块解码：不物化全量 `Vec<ClipRecord>`，每 `chunk_size` 条回调一次（内存有界）。
///
/// 回调收到的 `&[ClipRecord]` 内 `tick_offset` 已还原为**绝对偏移**（origin 已加回）。
pub fn decode_clipboard_chunks(
    bytes: &[u8],
    chunk_size: usize,
    mut f: impl FnMut(&[ClipRecord]),
) -> Result<ClipMeta, String> {
    let (meta, _) = parse_header(bytes)?;
    // DEBT-02 #119：分块缓冲容量同样按载荷长度夹紧，杜绝超大 chunk_size 的预分配。
    let mut buf: Vec<ClipRecord> =
        Vec::with_capacity(record_capacity_hint(bytes.len(), chunk_size.max(1)));
    decode_clipboard_records(
        bytes,
        |tick_offset, length, key_offset, velocity, channel, track| {
            buf.push(ClipRecord::new(
                tick_offset,
                length,
                key_offset,
                velocity,
                channel,
                track,
            ));
            if buf.len() == chunk_size.max(1) {
                f(&buf);
                buf.clear();
            }
        },
    )?;
    if !buf.is_empty() {
        f(&buf);
    }
    Ok(meta)
}

/// 流式解码：不物化任何中间 `Vec<ClipRecord>`，每解出一条即回调。
///
/// 比 `decode_clipboard_chunks` 省去每块的 `Vec<ClipRecord>` 分配与拷贝（1M 音符约省 24MB），
/// 是粘贴热路径的速度杠杆；回调直接拿到已还原为绝对偏移的字段，粘贴端可就地构造
/// `NoteEvent` 累加到按音轨分组的 `Vec`，**免去 `ClipRecord` 中间结构体二次构造**。
///
/// 回调参数：`(tick_offset, length, key_offset, velocity, channel, track)`，
/// 其中 `tick_offset` 已加回 `origin_tick`（绝对偏移）。
pub fn decode_clipboard_records(
    bytes: &[u8],
    mut f: impl FnMut(u32, u32, u8, u8, u8, u16),
) -> Result<ClipMeta, String> {
    crate::profiling::tracy_span!("midi.clipboard.decode");
    let (meta, mut pos) = parse_header(bytes)?;
    if bytes.get(4) == Some(&CLIP_VERSION_V1) {
        let mut prev_abs: u32 = 0;
        for _ in 0..meta.count {
            let delta = read_varint(bytes, &mut pos)?;
            let abs = prev_abs.wrapping_add(delta);
            prev_abs = abs;
            let key_offset = rd_u8(bytes, &mut pos)?;
            let length = read_varint(bytes, &mut pos)?;
            let velocity = rd_u8(bytes, &mut pos)?;
            let channel = rd_u8(bytes, &mut pos)?;
            let track = rd_u16(bytes, &mut pos)?;
            f(abs, length, key_offset, velocity, channel, track);
        }
        return Ok(meta);
    }
    v2::decode_v2_records(bytes, meta.count, f)?;
    Ok(meta)
}

/// 全量解码（小数据 / 单测用；大数据请用 `decode_clipboard_chunks` 以免 O(N) 中间 `Vec`）。
pub fn decode_clipboard(bytes: &[u8]) -> Result<(ClipMeta, Vec<ClipRecord>), String> {
    let (meta, _) = parse_header(bytes)?;
    // DEBT-02 #119：count 为不可信字段，容量按载荷长度夹紧（防 68GB 预分配）
    let mut out = Vec::with_capacity(record_capacity_hint(bytes.len(), meta.count as usize));
    decode_clipboard_chunks(bytes, meta.count as usize, |chunk| {
        out.extend_from_slice(chunk)
    })?;
    Ok((meta, out))
}

/// 把一条 `ClipRecord` 还原为文档 `NoteEvent`（已加回 origin 与 PPQN 重采样 ratio）。
///
/// `ratio == 1.0`（同 PPQN，最常见）走**纯整数**快路径，不做任何 `f64` 转换与舍入，
/// 这是 10M 级粘贴的速度关键。
#[inline]
pub fn record_to_note_event(r: &ClipRecord, meta: &ClipMeta, ratio: f64) -> NoteEvent {
    let (start, end) = if ratio == 1.0 {
        let s = meta.origin_tick.saturating_add(r.tick_offset);
        let e = s.saturating_add(r.length);
        (s, e)
    } else {
        let tick_offset = (r.tick_offset as f64 * ratio).round();
        let length = (r.length as f64 * ratio).round();
        let s = (meta.origin_tick as f64 + tick_offset).max(0.0) as u32;
        let e = (s as f64 + length).max(s as f64) as u32;
        (s, e)
    };
    let key = (meta.origin_key as u32 + r.key_offset as u32).min(127) as u8;
    NoteEvent::new(start, end, key, r.velocity, r.channel)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sorted_records(n: u32) -> Vec<ClipRecord> {
        (0..n)
            .map(|i| {
                ClipRecord::new(
                    i,         // tick_offset 升序，delta=1
                    i % 4 + 1, // length 1..4（varint 1 字节）
                    (i % 100) as u8,
                    100,
                    0,
                    0,
                )
            })
            .collect()
    }

    #[test]
    fn test_roundtrip_preserves_records() {
        let recs = sorted_records(2000);
        let bytes = encode_clipboard(recs.iter().copied(), recs.len(), 480, 0, 0, 0);
        let (meta, out) = decode_clipboard(&bytes).expect("剪贴板解码应成功");
        assert_eq!(meta.division, 480);
        assert_eq!(meta.count as usize, recs.len());
        assert_eq!(out.len(), recs.len());
        for (a, b) in recs.iter().zip(out.iter()) {
            assert_eq!(a, b, "往返后记录应逐字节一致");
        }
    }

    #[test]
    fn test_payload_compactness_small() {
        let recs = sorted_records(2000);
        let bytes = encode_clipboard(recs.iter().copied(), recs.len(), 480, 0, 0, 0);
        assert!(bytes.len() < 2000 * 12, "二进制应远小于定长编码");
    }

    #[test]
    fn test_ppqn_resample_doubles_length() {
        let recs = vec![ClipRecord::new(100, 200, 5, 100, 0, 0)];
        let n = recs.len();
        let bytes = encode_clipboard(recs.into_iter(), n, 480, 50, 60, 0);
        let (meta, out) = decode_clipboard(&bytes).expect("剪贴板解码应成功");
        let ratio = 960.0 / 480.0;
        let n = record_to_note_event(&out[0], &meta, ratio);
        assert_eq!(n.start_tick, 250);
        assert_eq!(n.length(), 400);
        assert_eq!(n.key, 65);
        assert_eq!(n.velocity, 100);
        assert_eq!(n.channel, 0);
    }

    #[test]
    fn test_ppqn_no_resample_when_equal() {
        let recs = vec![ClipRecord::new(100, 50, 5, 100, 0, 0)];
        let n = recs.len();
        let bytes = encode_clipboard(recs.into_iter(), n, 480, 50, 60, 0);
        let (meta, out) = decode_clipboard(&bytes).expect("剪贴板解码应成功");
        let n = record_to_note_event(&out[0], &meta, 1.0);
        assert_eq!(n.start_tick, 150);
        assert_eq!(n.length(), 50);
    }

    #[test]
    fn test_decode_chunks_bounds_memory() {
        let recs = sorted_records(100_000);
        let bytes = encode_clipboard(recs.iter().copied(), recs.len(), 480, 0, 0, 0);
        let mut seen = 0usize;
        let mut max_chunk = 0usize;
        decode_clipboard_chunks(&bytes, 10_000, |chunk| {
            seen += chunk.len();
            max_chunk = max_chunk.max(chunk.len());
        })
        .expect("分块解码应成功");
        assert_eq!(seen, 100_000);
        assert!(max_chunk <= 10_000);
    }

    /// DEBT-02 #119：count=u32::MAX 的损坏载荷必须快速报错，不做 68GB 预分配。
    #[test]
    fn test_huge_count_does_not_preallocate() {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&CLIP_MAGIC);
        bytes.push(CLIP_VERSION);
        bytes.push(0);
        bytes.extend_from_slice(&480u16.to_le_bytes());
        bytes.extend_from_slice(&0u32.to_le_bytes());
        bytes.push(60);
        bytes.extend_from_slice(&0u16.to_le_bytes());
        bytes.extend_from_slice(&u32::MAX.to_le_bytes()); // 恶意 count
        assert!(decode_clipboard(&bytes).is_err(), "缺失记录体必须报错");
    }

    /// DEBT-02 #119：容量提示按载荷长度夹紧。
    #[test]
    fn test_record_capacity_hint_is_bounded() {
        assert_eq!(record_capacity_hint(0, usize::MAX), 1);
        assert_eq!(record_capacity_hint(700, 1000), 101);
        assert_eq!(record_capacity_hint(700, 10), 10);
    }

    fn push_v1_varint(out: &mut Vec<u8>, mut value: u32) {
        loop {
            let mut byte = (value & 0x7f) as u8;
            value >>= 7;
            if value != 0 {
                byte |= 0x80;
            }
            out.push(byte);
            if value == 0 {
                break;
            }
        }
    }

    fn encode_v1_for_test(records: &[ClipRecord], division: u16) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&CLIP_MAGIC);
        out.push(CLIP_VERSION_V1);
        out.push(0);
        out.extend_from_slice(&division.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.push(60);
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&(records.len() as u32).to_le_bytes());
        let mut prev = 0u32;
        for record in records {
            push_v1_varint(&mut out, record.tick_offset.wrapping_sub(prev));
            prev = record.tick_offset;
            out.push(record.key_offset);
            push_v1_varint(&mut out, record.length);
            out.push(record.velocity);
            out.push(record.channel);
            out.extend_from_slice(&record.track.to_le_bytes());
        }
        out
    }

    /// 旧 v1 单流载荷必须仍可解码（向后兼容）。
    #[test]
    fn test_v1_payload_decodes_legacy() {
        let records = vec![
            ClipRecord::new(0, 10, 0, 100, 0, 0),
            ClipRecord::new(5, 20, 3, 90, 1, 2),
        ];
        let bytes = encode_v1_for_test(&records, 480);
        let meta = parse_clipboard_header(&bytes).expect("v1 头应可解析");
        assert_eq!(meta.count, 2);
        let (_, decoded) = decode_clipboard(&bytes).expect("v1 应可解码");
        assert_eq!(decoded, records);
    }

    /// v2 分块编码 + 并行解码到 NoteEvent 分块：保持顺序、值、统计与键钳制。
    #[test]
    fn test_v2_note_chunks_roundtrip_and_clamp() {
        let chunk_a = vec![
            NoteEvent::new(100, 110, 60, 100, 0),
            NoteEvent::new(100, 120, 64, 90, 1),
        ];
        let chunk_b = vec![
            NoteEvent::new(130, 140, 70, 80, 2),
            NoteEvent::new(130, 150, 70, 70, 3),
        ];
        let bytes = encode_clipboard_note_chunks(&[chunk_a.as_slice(), chunk_b.as_slice()], 480, 3);
        let meta = parse_clipboard_header(&bytes).expect("v2 头应可解析");
        assert_eq!(meta.count, 4);
        assert_eq!(meta.origin_tick, 100);
        assert_eq!(meta.origin_key, 60);
        let decoded = decode_clipboard_note_chunks(&bytes, 1000.0, 127, 1.0).expect("v2 应可解码");
        assert!(decoded.sorted);
        assert_eq!(decoded.count, 4);
        assert_eq!(decoded.chunks.len(), 2);
        assert_eq!(decoded.chunks[0].len(), 2);
        assert_eq!(decoded.chunks[1].len(), 2);
        let all: Vec<NoteEvent> = decoded.chunks.iter().flatten().copied().collect();
        assert_eq!(all[0], NoteEvent::new(1000, 1010, 60, 100, 0));
        assert_eq!(all[3], NoteEvent::new(1030, 1050, 70, 70, 3));
        assert_eq!(decoded.min_start_tick, 1000);
        assert_eq!(decoded.max_end_tick, 1050);
        assert_eq!(decoded.min_key, 60);
        assert_eq!(decoded.max_key, 70);

        // 键上限钳制
        let clamped =
            decode_clipboard_note_chunks(&bytes, 0.0, 65, 1.0).expect("v2 钳制解码应成功");
        let keys: Vec<u8> = clamped.chunks.iter().flatten().map(|n| n.key).collect();
        assert_eq!(keys, vec![60, 64, 65, 65]);

        // PPQN 重采样：tick 偏移与长度按 ratio 缩放（与旧粘贴路径一致）
        let resampled =
            decode_clipboard_note_chunks(&bytes, 50.0, 127, 2.0).expect("v2 重采样解码应成功");
        let resampled_all: Vec<NoteEvent> = resampled.chunks.iter().flatten().copied().collect();
        assert_eq!(resampled_all[0], NoteEvent::new(50, 70, 60, 100, 0));
        assert_eq!(resampled_all[3], NoteEvent::new(110, 150, 70, 70, 3));
    }

    /// v2 块表损坏（偏移越界 / 块数不一致）必须在分配前拒绝。
    #[test]
    fn test_v2_corrupted_block_table_rejected() {
        let note = NoteEvent::new(0, 10, 60, 100, 0);
        let mut bytes = encode_clipboard_note_chunks(&[std::slice::from_ref(&note)], 480, 0);
        // 首个块偏移改为超过载荷长度
        let bad_offset = (bytes.len() as u64 + 1).to_le_bytes();
        bytes[23..31].copy_from_slice(&bad_offset);
        assert!(
            parse_clipboard_header(&bytes).is_err(),
            "越界块偏移应被拒绝"
        );

        let mut bad_count = encode_clipboard_note_chunks(&[std::slice::from_ref(&note)], 480, 0);
        let huge_blocks = 65_537u32.to_le_bytes();
        bad_count[19..23].copy_from_slice(&huge_blocks);
        assert!(
            parse_clipboard_header(&bad_count).is_err(),
            "超限块数应被拒绝"
        );
    }
}
