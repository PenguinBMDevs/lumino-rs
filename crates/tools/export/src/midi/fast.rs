//! 大音轨快速 MIDI 写出器（20M 音符导出路径）。
//!
//! 旧路径把每个音符展开为 `NoteOn` + `NoteOff` 两个 `TrackEvent`，累计 4000 万个
//! 事件后做稳定比较排序，再由 `midly` 逐事件写字节；20M 音符实测约 8.2 秒。
//!
//! 本模块不改导出映射规则，只替换执行方式：
//! - 输入直接消费 `MidiTrackData::deferred_notes` 的分块快照，不展开 240 MiB
//!   `MidiNoteEvent`；
//! - 音符起点按 tick 分片并行；每片在局部窗口内对 `NoteOff` 做计数排序；
//! - 每片独立完成与旧 `(tick, priority, 稳定插入序)` 等价的合并、长度计算和字节
//!   编码，跨片边界用上一片末事件状态顺序传递；
//! - 内存/文件输出都直接并行写入目标切片，省掉 150 MiB 中间缓冲与二次拷贝。
//!
//! 仅当 `format != 0` 且存在延迟音符源时启用；其它形态继续走旧 `midly` 路径。

mod encode;
mod plan;
mod small;
mod stream;
#[cfg(test)]
mod tests;

use std::path::Path;

use super::types::MidiExportData;
use crate::error::{ExportError, ExportResult};

use plan::MidiFastTrackPlan;
use small::SmallEvents;

/// 每片至少承载的音符数（过小切片只增加线程开销）。
const MIN_NOTES_PER_PARTITION: usize = 500_000;
/// 并行分片上限，避免 20M 音符在超多核机器上无限切片。
const MAX_PARTITIONS: usize = 12;
/// 投机快速路径假设的最大音符长度（tick）。环形桶按 2048 槽准备；
/// 若扫描中发现更长音符则放弃本次结果，重算精确最大长度后重试。
const FAST_ASSUMED_MAX_NOTE_LEN: u32 = 2047;
/// 局部 NoteOff 计数排序/环形桶允许的最大音符长度（tick）；超长持续音回退旧路径。
const MAX_FAST_NOTE_LEN: u32 = 32_768;
/// 候选音符总数相对实际音符数的容忍倍数；超长音符导致重叠过大时回退旧路径。
const MAX_CANDIDATE_RATIO: usize = 3;

const VARLEN_MASK: u32 = 0x0FFF_FFFF;

/// 合并遍历输出的一条事件视图（Raw 持有 arena 切片，Midi 的 data 已内联）。
pub(super) enum FastEvent<'a> {
    /// 元事件或 SysEx 的完整事件体（含 FF/F0 与 varlen），无条件清 running status。
    Raw(&'a [u8]),
    /// MIDI channel 事件（状态字节可能因 running status 省略）。
    Midi { status: u8, data: [u8; 2], len: u8 },
}

/// 快速路径是否适用：格式 1/2，且至少一条轨道携带延迟音符源。
pub(super) fn can_use_fast(data: &MidiExportData) -> bool {
    data.options.format != 0
        && data.tracks.iter().any(|track| {
            track
                .deferred_notes
                .as_ref()
                .is_some_and(|notes| !notes.is_empty())
        })
}

/// 输出一份完整 SMF 文件的快速编码计划。
pub(super) struct FastSmfPlan {
    format_code: u16,
    ppqn: u16,
    slots: Vec<TrackSlot>,
}

enum TrackSlot {
    /// 小轨道/普通轨道：沿用 `midly` 编出的完整 `MTrk` 块（含 8 字节块头）。
    Encoded(Vec<u8>),
    /// 延迟音符大轨道：分片并行编码，块头在最终写出时拼装。
    Planned(MidiFastTrackPlan),
}

impl FastSmfPlan {
    /// 规划整份 SMF；无法快速处理单个轨道时该轨道自动降级为旧编码。
    pub(super) fn build(data: &MidiExportData) -> ExportResult<Option<Self>> {
        if !can_use_fast(data) {
            return Ok(None);
        }
        let format_code = match data.options.format {
            1 => 1u16,
            2 => 2u16,
            _ => 1u16,
        };
        if data.tracks.len() > u16::MAX as usize {
            return Err(ExportError::MidiWrite(
                "track count exceeds 16 bit range".to_string(),
            ));
        }

        let mut slots = Vec::with_capacity(data.tracks.len());
        let mut has_fast_track = false;
        for (track_index, track) in data.tracks.iter().enumerate() {
            let include_globals = track_index == 0;
            let prepared = if track.deferred_notes.is_some() {
                MidiFastTrackPlan::prepare(track, include_globals)?
            } else {
                None
            };
            match prepared {
                Some(plan) => {
                    has_fast_track = true;
                    slots.push(TrackSlot::Planned(plan));
                }
                None => {
                    let chunk = super::tracks::encode_track_chunk(track, include_globals)?;
                    slots.push(TrackSlot::Encoded(chunk));
                }
            }
        }
        if !has_fast_track {
            return Ok(None);
        }
        Ok(Some(Self {
            format_code,
            ppqn: data.options.ppqn,
            slots,
        }))
    }

    /// 计算最终文件字节数（14 字节 SMF 头 + 所有音轨块）。
    pub(super) fn total_len(&self) -> ExportResult<usize> {
        let mut total = 14usize;
        for slot in &self.slots {
            let len = match slot {
                TrackSlot::Encoded(chunk) => chunk.len(),
                TrackSlot::Planned(plan) => plan.chunk_len()?,
            };
            total = total.checked_add(len).ok_or_else(|| {
                ExportError::MidiWrite("midi file size exceeds usize range".into())
            })?;
        }
        Ok(total)
    }

    /// 把整份 SMF 写入目标内存（调用方保证 `out.len() == total_len()`）。
    pub(super) fn encode_into(&self, out: &mut [u8]) -> ExportResult<()> {
        let total = self.total_len()?;
        if out.len() != total {
            return Err(ExportError::Encoding(format!(
                "MIDI 输出缓冲长度不匹配：期望 {total}，实际 {}",
                out.len()
            )));
        }
        let header = build_header(self.format_code, self.slots.len(), self.ppqn)?;
        out[..14].copy_from_slice(&header);
        let mut pos = 14usize;
        for slot in &self.slots {
            match slot {
                TrackSlot::Encoded(chunk) => {
                    let end = pos + chunk.len();
                    out[pos..end].copy_from_slice(chunk);
                    pos = end;
                }
                TrackSlot::Planned(plan) => {
                    pos += plan.encode_chunk_into(&mut out[pos..])?;
                }
            }
        }
        debug_assert_eq!(pos, total);
        Ok(())
    }

    /// 按轨道并行丢弃内部缓冲（见 `MidiFastTrackPlan::drop_parts_parallel`）。
    pub(super) fn drop_parallel(self) {
        let Self { slots, .. } = self;
        for slot in slots {
            match slot {
                TrackSlot::Encoded(bytes) => drop(bytes),
                TrackSlot::Planned(plan) => plan.drop_parts_parallel(),
            }
        }
    }

    /// 写入磁盘：预分配最终长度后映射写入，各分片在拷贝线程内拷贝并释放。
    pub(super) fn write_file(self, path: &Path) -> ExportResult<()> {
        let total = self.total_len()?;
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(true)
            .open(path)?;
        file.set_len(total as u64)?;
        // SAFETY: 映射只在本函数内写入；各分片写入区间互不重叠，且总长度等于映射长度。
        let mut mmap = unsafe { memmap2::MmapOptions::new().len(total).map_mut(&file) }
            .map_err(|err| ExportError::Io(std::io::Error::other(err.to_string())))?;
        let Self {
            format_code,
            ppqn,
            slots,
        } = self;
        let header = build_header(format_code, slots.len(), ppqn)?;
        mmap[..14].copy_from_slice(&header);
        let mut pos = 14usize;
        for slot in slots {
            match slot {
                TrackSlot::Encoded(chunk) => {
                    let end = pos + chunk.len();
                    mmap[pos..end].copy_from_slice(&chunk);
                    pos = end;
                }
                TrackSlot::Planned(plan) => {
                    pos += plan.encode_chunk_consuming(&mut mmap[pos..])?;
                }
            }
        }
        debug_assert_eq!(pos, total);
        // 不调用 flush：与 `std::fs::write` 相同，数据已进入 OS 页缓存，进程内立即可见。
        Ok(())
    }
}

/// 构造 14 字节 SMF 头（与 `midly::Header` 编码字节一致）。
fn build_header(format_code: u16, track_count: usize, ppqn: u16) -> ExportResult<[u8; 14]> {
    let track_count = u16::try_from(track_count)
        .map_err(|_| ExportError::MidiWrite("track count exceeds 16 bit range".into()))?;
    let mut header = [0u8; 14];
    header[0..4].copy_from_slice(b"MThd");
    header[4..8].copy_from_slice(&6u32.to_be_bytes());
    header[8..10].copy_from_slice(&format_code.to_be_bytes());
    header[10..12].copy_from_slice(&track_count.to_be_bytes());
    // `midly::Timing::Metrical` 使用 u15，高 bit 被掩掉
    header[12..14].copy_from_slice(&(ppqn & 0x7FFF).to_be_bytes());
    Ok(header)
}

/// 延迟音符轨道的不可变上下文（分片共享读取）。
pub(super) struct FastTrackContext<'a> {
    chunks: Vec<&'a [lumino_midi_model::NoteEvent]>,
    chunk_offsets: Vec<usize>,
    note_count: usize,
    small: SmallEvents,
}

impl<'a> FastTrackContext<'a> {
    fn chunks(&self) -> &[&'a [lumino_midi_model::NoteEvent]] {
        &self.chunks
    }
    fn chunk_offsets(&self) -> &[usize] {
        &self.chunk_offsets
    }
    fn note_count(&self) -> usize {
        self.note_count
    }
    fn small(&self) -> &SmallEvents {
        &self.small
    }
}
