//! 大音轨快速无损格式（LMF2 单文件 / LMFP 文件夹分片）。
//!
//! 直接消费 `ChunkedList<NoteEvent>` 分块，避免展开 4000 万条 `CompactEvent`
//! 与单线程 zstd；规范字段按 36 位/音符（2 音符 9 字节）+ varint tick 分组编码，
//! 约 4.5 字节/音符。LMF2 用于单文件归档，LMFP 把分块切成最多 10 个分片文件
//! 并行落盘（不同文件句柄绕开单文件写入串行化），`.lmtrack` 保存清单与元数据。
//! 非规范值（超长/越界字段）返回 `None`，调用方回退旧版 LMTR v1 编码。

use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

use lumino_core::error::{CoreError, Result};
use lumino_midi_model::{ChunkedList, NoteEvent};
use serde::{Deserialize, Serialize};

use super::{LmtrackData, TrackMeta};

/// 单文件快速格式魔数。
pub(super) const FAST_SINGLE_MAGIC: &[u8; 4] = b"LMF2";
/// 文件夹多分片清单魔数。
pub(super) const FAST_FOLDER_MAGIC: &[u8; 4] = b"LMFP";
/// 快速格式版本。
const FAST_VERSION: u16 = 1;
/// 目标分片数（6 核 12 线程实测 10 分片编码+落盘最稳）。
const TARGET_PARTS: usize = 10;
/// 分片写缓冲。
const PART_BUF_BYTES: usize = 1 << 20;

/// 快速格式头部的元数据。
#[derive(Debug, Serialize, Deserialize)]
struct FastTrackMeta {
    meta: TrackMeta,
    event_count: u64,
    note_count: u64,
}

/// 音符 payload 字节数（36 位/音符，按 2 个音符 9 字节打包）。
#[inline(always)]
fn payload_len_for(note_count: usize) -> Option<usize> {
    (note_count / 2)
        .checked_mul(9)?
        .checked_add((note_count % 2) * 5)
}

/// 把一条规范 NoteEvent 压成 36 位整数；不可编码（超出范围）返回 None。
#[inline(always)]
fn pack_note(note: &NoteEvent) -> Option<u64> {
    let start = note.start_tick;
    let end = note.end_tick;
    if end < start
        || note.key > 127
        || note.velocity > 127
        || note.release_velocity > 127
        || note.channel > 15
    {
        return None;
    }
    let len = end - start;
    if len > 0x7FF {
        return None;
    }
    Some(
        (len as u64)
            | ((note.key as u64) << 11)
            | ((note.velocity as u64) << 18)
            | ((note.release_velocity as u64) << 25)
            | ((note.channel as u64) << 32),
    )
}

#[inline(always)]
fn put_varint(mut value: u32, out: &mut Vec<u8>) {
    while value >= 0x80 {
        out.push((value as u8) | 0x80);
        value >>= 7;
    }
    out.push(value as u8);
}

fn read_varint(data: &[u8], pos: &mut usize) -> Result<u32> {
    let mut value: u64 = 0;
    let mut shift = 0u32;
    loop {
        let Some(&byte) = data.get(*pos) else {
            return Err(CoreError::FileFormat("快速音轨：varint 截断".into()));
        };
        *pos += 1;
        value |= ((byte & 0x7F) as u64) << shift;
        if byte & 0x80 == 0 {
            if value > u32::MAX as u64 {
                return Err(CoreError::FileFormat("快速音轨：varint 溢出".into()));
            }
            return Ok(value as u32);
        }
        shift += 7;
        if shift > 28 {
            return Err(CoreError::FileFormat("快速音轨：varint 过长".into()));
        }
    }
}

/// 把连续音符块编码进调用方复用的缓冲；非规范值返回 None。
fn encode_block_into(notes: &[NoteEvent], payload: &mut [u8], meta: &mut Vec<u8>) -> Option<()> {
    let n = notes.len();
    if payload.len() != payload_len_for(n)? {
        return None;
    }
    meta.clear();
    meta.extend_from_slice(&[0u8; 8]);
    if n == 0 {
        return Some(());
    }

    let first_tick = notes[0].start_tick;
    let mut current_tick = first_tick;
    let mut group_notes = 0u32;
    let mut group_count = 0u32;
    let mut pair_index = 0usize;
    let mut pending: Option<u64> = None;
    let ptr = payload.as_mut_ptr();

    for note in notes {
        let start = note.start_tick;
        if start != current_tick {
            put_varint(group_notes, meta);
            group_count += 1;
            put_varint(start - current_tick, meta);
            current_tick = start;
            group_notes = 0;
        }
        let value = pack_note(note)?;
        if let Some(v0) = pending.take() {
            let off = pair_index * 9;
            let b0 = v0 as u32;
            let b4 = ((v0 >> 32) as u8) | (((value as u8) & 0x0F) << 4);
            let b1 = (value >> 4) as u32;
            // SAFETY: `off + 9 <= payload.len()` 由 payload_len_for 的成对计数保证。
            unsafe {
                std::ptr::copy_nonoverlapping(b0.to_le_bytes().as_ptr(), ptr.add(off), 4);
                *ptr.add(off + 4) = b4;
                std::ptr::copy_nonoverlapping(b1.to_le_bytes().as_ptr(), ptr.add(off + 5), 4);
            }
            pair_index += 1;
        } else {
            pending = Some(value);
        }
        group_notes += 1;
    }
    if let Some(value) = pending {
        let off = pair_index * 9;
        let bytes = value.to_le_bytes();
        // SAFETY: 奇数音符时 payload_len_for 额外保留 5 字节。
        unsafe {
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr.add(off), 5);
        }
    }
    put_varint(group_notes, meta);
    group_count += 1;
    meta[0..4].copy_from_slice(&first_tick.to_le_bytes());
    meta[4..8].copy_from_slice(&group_count.to_le_bytes());
    Some(())
}

/// 从打包位流读取第 `index` 个音符的 36 位值。
fn read_packed_note(payload: &[u8], note_count: usize, index: usize) -> Option<u64> {
    let pair = index / 2;
    let off = pair.checked_mul(9)?;
    if index.is_multiple_of(2) {
        if index + 1 < note_count {
            let end = off.checked_add(9)?;
            if end > payload.len() {
                return None;
            }
            let b0 = u32::from_le_bytes(payload[off..off + 4].try_into().ok()?);
            let b4 = payload[off + 4];
            Some((b0 as u64) | (((b4 & 0x0F) as u64) << 32))
        } else {
            let end = off.checked_add(5)?;
            if end > payload.len() {
                return None;
            }
            let b0 = u32::from_le_bytes(payload[off..off + 4].try_into().ok()?);
            let b4 = payload[off + 4];
            Some((b0 as u64) | ((b4 as u64) << 32))
        }
    } else {
        let end = off.checked_add(9)?;
        if end > payload.len() {
            return None;
        }
        let b4 = payload[off + 4];
        let b1 = u32::from_le_bytes(payload[off + 5..off + 9].try_into().ok()?);
        Some(((b1 as u64) << 4) | ((b4 >> 4) as u64))
    }
}

/// 从字节游标解析一个音符块。
fn decode_block_at(data: &[u8], pos: &mut usize) -> Result<Vec<NoteEvent>> {
    let header_end = pos
        .checked_add(8)
        .ok_or_else(|| CoreError::FileFormat("快速音轨：块头偏移溢出".into()))?;
    if header_end > data.len() {
        return Err(CoreError::FileFormat("快速音轨：块头截断".into()));
    }
    let note_count = u32::from_le_bytes(
        data[*pos..*pos + 4]
            .try_into()
            .map_err(|_| CoreError::FileFormat("快速音轨：note_count 解析失败".into()))?,
    ) as usize;
    let meta_len = u32::from_le_bytes(
        data[*pos + 4..*pos + 8]
            .try_into()
            .map_err(|_| CoreError::FileFormat("快速音轨：meta_len 解析失败".into()))?,
    ) as usize;
    *pos += 8;
    let payload_len = payload_len_for(note_count)
        .ok_or_else(|| CoreError::FileFormat("快速音轨：payload 长度溢出".into()))?;
    let payload_end = pos
        .checked_add(payload_len)
        .ok_or_else(|| CoreError::FileFormat("快速音轨：payload 偏移溢出".into()))?;
    if payload_end > data.len() {
        return Err(CoreError::FileFormat("快速音轨：payload 截断".into()));
    }
    let payload = &data[*pos..payload_end];
    *pos = payload_end;
    let meta_end = pos
        .checked_add(meta_len)
        .ok_or_else(|| CoreError::FileFormat("快速音轨：元数据偏移溢出".into()))?;
    if meta_end > data.len() {
        return Err(CoreError::FileFormat("快速音轨：元数据截断".into()));
    }
    let meta = &data[*pos..meta_end];
    *pos = meta_end;
    if meta.len() < 8 {
        return Err(CoreError::FileFormat("快速音轨：元数据头截断".into()));
    }
    let first_tick = u32::from_le_bytes(
        meta[0..4]
            .try_into()
            .map_err(|_| CoreError::FileFormat("快速音轨：first_tick 解析失败".into()))?,
    );
    let group_count = u32::from_le_bytes(
        meta[4..8]
            .try_into()
            .map_err(|_| CoreError::FileFormat("快速音轨：group_count 解析失败".into()))?,
    ) as usize;
    let mut meta_pos = 8usize;
    let mut tick = first_tick;
    let mut note_index = 0usize;
    let mut notes = Vec::with_capacity(note_count);
    for group in 0..group_count {
        if group > 0 {
            let delta = read_varint(meta, &mut meta_pos)?;
            tick = tick
                .checked_add(delta)
                .ok_or_else(|| CoreError::FileFormat("快速音轨：tick 溢出".into()))?;
        }
        let count = read_varint(meta, &mut meta_pos)? as usize;
        if count == 0 || count > note_count.saturating_sub(note_index) {
            return Err(CoreError::FileFormat("快速音轨：分组音符数非法".into()));
        }
        for _ in 0..count {
            let value = read_packed_note(payload, note_count, note_index)
                .ok_or_else(|| CoreError::FileFormat("快速音轨：位流截断".into()))?;
            let len = (value & 0x7FF) as u32;
            let key = ((value >> 11) & 0x7F) as u8;
            let velocity = ((value >> 18) & 0x7F) as u8;
            let release_velocity = ((value >> 25) & 0x7F) as u8;
            let channel = ((value >> 32) & 0x0F) as u8;
            let end_tick = tick
                .checked_add(len)
                .ok_or_else(|| CoreError::FileFormat("快速音轨：end_tick 溢出".into()))?;
            notes.push(NoteEvent::new_with_release(
                tick,
                end_tick,
                key,
                velocity,
                release_velocity,
                channel,
            ));
            note_index += 1;
        }
    }
    if meta_pos != meta.len() || note_index != note_count {
        return Err(CoreError::FileFormat(
            "快速音轨：块内容长度与音符数不一致".into(),
        ));
    }
    Ok(notes)
}

fn encode_fast_meta(data: &LmtrackData) -> Result<Vec<u8>> {
    bincode::serialize(&FastTrackMeta {
        meta: data.meta.clone(),
        event_count: data.event_count,
        note_count: data.note_count,
    })
    .map_err(CoreError::from)
}

fn decode_fast_meta(bytes: &[u8]) -> Result<FastTrackMeta> {
    bincode::deserialize(bytes).map_err(CoreError::from)
}

/// 单文件快速格式（LMF2）编码；不可编码时返回 None。
pub(super) fn encode_single(data: &LmtrackData) -> Result<Option<Vec<u8>>> {
    let Some(notes) = data.note_events() else {
        return Ok(None);
    };
    let chunks: Vec<&[NoteEvent]> = notes.chunk_slices().collect();
    let meta_bytes = encode_fast_meta(data)?;
    let mut out = Vec::with_capacity(64 + chunks.len() * 1024);
    out.extend_from_slice(FAST_SINGLE_MAGIC);
    out.extend_from_slice(&FAST_VERSION.to_le_bytes());
    out.extend_from_slice(&data.meta.track_id.to_le_bytes());
    out.extend_from_slice(&(chunks.len() as u32).to_le_bytes());
    out.extend_from_slice(&(meta_bytes.len() as u32).to_le_bytes());
    out.extend_from_slice(&meta_bytes);
    for chunk in chunks {
        let Some(payload_len) = payload_len_for(chunk.len()) else {
            return Ok(None);
        };
        let mut payload = vec![0u8; payload_len];
        let mut meta = Vec::new();
        if encode_block_into(chunk, &mut payload, &mut meta).is_none() {
            return Ok(None);
        }
        out.extend_from_slice(&(chunk.len() as u32).to_le_bytes());
        out.extend_from_slice(&(meta.len() as u32).to_le_bytes());
        out.extend_from_slice(&payload);
        out.extend_from_slice(&meta);
    }
    Ok(Some(out))
}

fn build_track(
    meta: FastTrackMeta,
    chunks: Vec<Vec<NoteEvent>>,
    total_notes: u64,
) -> Result<LmtrackData> {
    if total_notes != meta.note_count {
        return Err(CoreError::FileFormat(format!(
            "快速音轨：音符总数不一致（期望 {}，实际 {total_notes}）",
            meta.note_count
        )));
    }
    let notes = ChunkedList::from_sorted_chunks(chunks);
    if notes.len() as u64 != meta.note_count {
        return Err(CoreError::FileFormat(
            "快速音轨：重建后的音符总数不一致".into(),
        ));
    }
    Ok(LmtrackData::from_deferred(
        meta.meta,
        notes,
        meta.event_count,
        meta.note_count,
    ))
}

/// 解码单文件快速格式（LMF2）。
pub(super) fn decode_single(bytes: &[u8]) -> Result<LmtrackData> {
    if bytes.len() < 16 || &bytes[0..4] != FAST_SINGLE_MAGIC {
        return Err(CoreError::FileFormat("快速音轨：单文件头无效".into()));
    }
    let version = u16::from_le_bytes([bytes[4], bytes[5]]);
    if version != FAST_VERSION {
        return Err(CoreError::FileFormat(format!(
            "快速音轨：不支持的版本 {version}"
        )));
    }
    let track_id = u16::from_le_bytes([bytes[6], bytes[7]]);
    let block_count = u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]);
    let meta_len = u32::from_le_bytes([bytes[12], bytes[13], bytes[14], bytes[15]]) as usize;
    let meta_end = 16usize
        .checked_add(meta_len)
        .ok_or_else(|| CoreError::FileFormat("快速音轨：元数据偏移溢出".into()))?;
    if meta_end > bytes.len() {
        return Err(CoreError::FileFormat("快速音轨：元数据截断".into()));
    }
    let meta = decode_fast_meta(&bytes[16..meta_end])?;
    if meta.meta.track_id != track_id {
        return Err(CoreError::FileFormat(
            "快速音轨：头部 track_id 与元数据不一致".into(),
        ));
    }
    let mut pos = meta_end;
    let mut chunks = Vec::with_capacity(block_count as usize);
    let mut total_notes = 0u64;
    for _ in 0..block_count {
        let block = decode_block_at(bytes, &mut pos)?;
        total_notes += block.len() as u64;
        chunks.push(block);
    }
    if pos != bytes.len() {
        return Err(CoreError::FileFormat(
            "快速音轨：文件尾部存在多余字节".into(),
        ));
    }
    build_track(meta, chunks, total_notes)
}

/// 文件夹分片路径（与清单同目录，文件名 `*.pNN`）。
pub(super) fn part_path(manifest_path: &Path, part_index: usize) -> PathBuf {
    let name = manifest_path
        .file_name()
        .map(|value| value.to_string_lossy().into_owned())
        .unwrap_or_else(|| "track.lmtrack".to_string());
    manifest_path.with_file_name(format!("{name}.p{part_index:02}"))
}

fn split_chunk_ranges(chunk_count: usize, part_count: usize) -> Vec<(usize, usize)> {
    let base = chunk_count / part_count;
    let remainder = chunk_count % part_count;
    let mut ranges = Vec::with_capacity(part_count);
    let mut start = 0usize;
    for index in 0..part_count {
        let len = base + usize::from(index < remainder);
        ranges.push((start, start + len));
        start += len;
    }
    ranges
}

/// 编码并写入一个连续分片文件；存在非规范音符返回 `Ok(false)`。
fn write_part_file(
    chunks: &[&[NoteEvent]],
    start: usize,
    end: usize,
    path: &Path,
) -> std::result::Result<bool, std::io::Error> {
    let file = std::fs::File::create(path)?;
    let mut writer = BufWriter::with_capacity(PART_BUF_BYTES, file);
    let max_notes = chunks[start..end]
        .iter()
        .map(|chunk| chunk.len())
        .max()
        .unwrap_or(0);
    let Some(max_payload_len) = payload_len_for(max_notes) else {
        return Ok(false);
    };
    // 每个分片工作线程复用同一份 payload/meta 缓冲，避免逐块重新分配与缺页。
    let mut payload = vec![0u8; max_payload_len];
    let mut meta = Vec::with_capacity(max_notes / 4 + 64);
    for &chunk in &chunks[start..end] {
        let Some(payload_len) = payload_len_for(chunk.len()) else {
            return Ok(false);
        };
        if encode_block_into(chunk, &mut payload[..payload_len], &mut meta).is_none() {
            return Ok(false);
        }
        writer.write_all(&(chunk.len() as u32).to_le_bytes())?;
        writer.write_all(&(meta.len() as u32).to_le_bytes())?;
        writer.write_all(&payload[..payload_len])?;
        writer.write_all(&meta)?;
    }
    writer.flush()?;
    Ok(true)
}

/// 文件夹形态写入：`.lmtrack` 清单 + 最多 10 个分片文件。
///
/// 返回 `Ok(true)` 表示已写入；`Ok(false)` 表示存在非规范值（如超长音符），
/// 调用方应回退旧版 LMTR v1 编码。
pub(super) fn write_folder_track(data: &LmtrackData, manifest_path: &Path) -> Result<bool> {
    let Some(notes) = data.note_events() else {
        return Ok(false);
    };
    let chunks: Vec<&[NoteEvent]> = notes.chunk_slices().collect();
    let block_count = chunks.len() as u32;
    let part_count = if chunks.is_empty() {
        0usize
    } else {
        TARGET_PARTS.min(chunks.len())
    };
    let ranges = if part_count == 0 {
        Vec::new()
    } else {
        split_chunk_ranges(chunks.len(), part_count)
    };

    if part_count > 0 {
        type PartResult = std::result::Result<bool, std::io::Error>;
        let results: Vec<PartResult> = std::thread::scope(|scope| {
            let mut handles = Vec::with_capacity(ranges.len());
            for (part_index, &(start, end)) in ranges.iter().enumerate() {
                let chunks = &chunks;
                handles.push(scope.spawn(move || -> PartResult {
                    let path = part_path(manifest_path, part_index);
                    write_part_file(chunks, start, end, &path)
                }));
            }
            handles
                .into_iter()
                .map(|handle| match handle.join() {
                    Ok(result) => result,
                    Err(_) => Err(std::io::Error::other("快速音轨分片线程异常")),
                })
                .collect()
        });
        let mut any_error = None;
        let mut fallback = false;
        for result in results {
            match result {
                Ok(true) => {}
                Ok(false) => fallback = true,
                Err(error) => {
                    if any_error.is_none() {
                        any_error = Some(error);
                    }
                }
            }
        }
        if let Some(error) = any_error {
            for part_index in 0..part_count {
                let _ = std::fs::remove_file(part_path(manifest_path, part_index));
            }
            return Err(CoreError::Io(error));
        }
        if fallback {
            for part_index in 0..part_count {
                let _ = std::fs::remove_file(part_path(manifest_path, part_index));
            }
            return Ok(false);
        }
    }

    let meta_bytes = encode_fast_meta(data)?;
    let mut out = Vec::with_capacity(24 + meta_bytes.len());
    out.extend_from_slice(FAST_FOLDER_MAGIC);
    out.extend_from_slice(&FAST_VERSION.to_le_bytes());
    out.extend_from_slice(&data.meta.track_id.to_le_bytes());
    out.extend_from_slice(&block_count.to_le_bytes());
    out.extend_from_slice(&(part_count as u16).to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&(meta_bytes.len() as u32).to_le_bytes());
    out.extend_from_slice(&meta_bytes);
    std::fs::write(manifest_path, out)?;
    Ok(true)
}

/// 解码文件夹分片清单（LMFP）并读取同目录分片文件。
pub(super) fn decode_folder_manifest(bytes: &[u8], manifest_path: &Path) -> Result<LmtrackData> {
    if bytes.len() < 20 || &bytes[0..4] != FAST_FOLDER_MAGIC {
        return Err(CoreError::FileFormat("快速音轨：分片清单头无效".into()));
    }
    let version = u16::from_le_bytes([bytes[4], bytes[5]]);
    if version != FAST_VERSION {
        return Err(CoreError::FileFormat(format!(
            "快速音轨：不支持的版本 {version}"
        )));
    }
    let track_id = u16::from_le_bytes([bytes[6], bytes[7]]);
    let block_count = u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]);
    let part_count = u16::from_le_bytes([bytes[12], bytes[13]]) as usize;
    let meta_len = u32::from_le_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]) as usize;
    let meta_end = 20usize
        .checked_add(meta_len)
        .ok_or_else(|| CoreError::FileFormat("快速音轨：元数据偏移溢出".into()))?;
    if meta_end != bytes.len() {
        return Err(CoreError::FileFormat(
            "快速音轨：分片清单长度与元数据不一致".into(),
        ));
    }
    let meta = decode_fast_meta(&bytes[20..meta_end])?;
    if meta.meta.track_id != track_id {
        return Err(CoreError::FileFormat(
            "快速音轨：头部 track_id 与元数据不一致".into(),
        ));
    }
    let mut chunks = Vec::with_capacity(block_count as usize);
    let mut total_notes = 0u64;
    let mut seen_blocks = 0u32;
    for part_index in 0..part_count {
        let path = part_path(manifest_path, part_index);
        let part_bytes = std::fs::read(&path).map_err(|error| {
            CoreError::FileFormat(format!(
                "快速音轨：分片读取失败 {}: {error}",
                path.display()
            ))
        })?;
        let mut pos = 0usize;
        while pos < part_bytes.len() {
            let block = decode_block_at(&part_bytes, &mut pos)?;
            total_notes += block.len() as u64;
            chunks.push(block);
            seen_blocks += 1;
        }
    }
    if seen_blocks != block_count {
        return Err(CoreError::FileFormat(format!(
            "快速音轨：分块数不一致（期望 {block_count}，实际 {seen_blocks}）"
        )));
    }
    build_track(meta, chunks, total_notes)
}

#[cfg(test)]
mod tests;
