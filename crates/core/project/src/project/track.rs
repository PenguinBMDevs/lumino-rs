//! 音轨数据文件格式定义与编解码
//!
//! `.lmtrack` 文件存储单个音轨的解析后事件数据，采用 bincode + zstd 压缩。

use lumino_midi_model::compact::CompactEvent;
use lumino_midi_model::{ChunkedList, NoteEvent};

use lumino_core::error::{CoreError, Result};

mod fast;

/// 音轨可见性（序列化版本）
#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
#[repr(u8)]
pub enum TrackVisibilitySer {
    /// 可见
    Visible = 0,
    /// 静音
    Muted = 1,
    /// 隐藏
    Hidden = 2,
}

/// 音轨元数据
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct TrackMeta {
    /// 音轨编号
    pub track_id: u16,
    /// 音轨名称
    pub name: String,
    /// MIDI 通道 (0-15)
    pub channel: u8,
    /// 端口 (0-15)
    pub port: u8,
    /// 可见性
    pub visibility: TrackVisibilitySer,
    /// Solo 状态
    pub solo: bool,
    /// 是否为鼓音轨
    pub is_drum: bool,
    /// 总 tick 范围（此音轨最后一个事件的 tick）
    pub max_tick: u32,
}

/// 音轨数据文件头（8 bytes）
#[derive(Debug, Clone, Copy)]
pub struct LmtrackHeader {
    /// 魔数: b"LMTR" (4 bytes)
    pub magic: [u8; 4],
    /// 音轨数据格式版本: u16
    pub version: u16,
    /// 音轨编号: u16
    pub track_id: u16,
}

impl LmtrackHeader {
    /// 文件头大小
    pub const SIZE: usize = 8;

    /// 编码为字节数组
    pub fn to_bytes(&self) -> [u8; Self::SIZE] {
        let mut buf = [0u8; Self::SIZE];
        buf[0..4].copy_from_slice(&self.magic);
        buf[4..6].copy_from_slice(&self.version.to_le_bytes());
        buf[6..8].copy_from_slice(&self.track_id.to_le_bytes());
        buf
    }

    /// 从字节数组解码
    pub fn from_bytes(bytes: &[u8]) -> Result<Self> {
        if bytes.len() < Self::SIZE {
            return Err(CoreError::FileFormat("lmtrack header: too short".into()));
        }
        let mut magic = [0u8; 4];
        magic.copy_from_slice(&bytes[0..4]);
        let version = u16::from_le_bytes([bytes[4], bytes[5]]);
        let track_id = u16::from_le_bytes([bytes[6], bytes[7]]);
        Ok(Self {
            magic,
            version,
            track_id,
        })
    }
}

/// 音轨事件存储结构（序列化主体）
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct LmtrackData {
    /// 音轨元数据
    pub meta: TrackMeta,
    /// 事件数据（CompactEvent 数组的原始字节）
    /// 注意：事件已按 tick 排序，直接写入无需再处理
    pub events: Vec<u8>,
    /// 事件数量（用于解码时验证）
    pub event_count: u64,
    /// 此音轨的音符数量（NoteOn 事件数）
    pub note_count: u64,
    /// 延迟展开的分块音符（快速导出路径持有 `ChunkedList` 块级 COW 共享）。
    ///
    /// `serde(skip)` 保持旧版 bincode 字节布局不变；该字段仅存在于内存态，
    /// 不参与 LMTR v1 序列化。
    #[serde(skip)]
    pub(crate) deferred_notes: Option<ChunkedList<NoteEvent>>,
}

impl LmtrackData {
    /// 从 CompactEvent 切片创建
    pub fn from_compact_events(meta: TrackMeta, events: &[CompactEvent]) -> Self {
        let note_count = events
            .iter()
            .filter(|e| matches!(e.kind(), lumino_midi_model::compact::EventKind::NoteOn))
            .count() as u64;

        // CompactEvent 扁平化为字节数组
        let mut event_bytes = Vec::with_capacity(events.len() * 12);
        for ev in events {
            event_bytes.extend_from_slice(ev.as_bytes());
        }

        Self {
            meta,
            events: event_bytes,
            event_count: events.len() as u64,
            note_count,
            deferred_notes: None,
        }
    }

    /// 从文档分块音符构建延迟展开音轨（不复制逐音符事件）。
    pub(crate) fn from_deferred(
        meta: TrackMeta,
        notes: ChunkedList<NoteEvent>,
        event_count: u64,
        note_count: u64,
    ) -> Self {
        Self {
            meta,
            events: Vec::new(),
            event_count,
            note_count,
            deferred_notes: Some(notes),
        }
    }

    /// 返回延迟音符视图（快速路径 / 编译格式适配用）。
    pub fn note_events(&self) -> Option<&ChunkedList<NoteEvent>> {
        self.deferred_notes.as_ref()
    }

    /// 文件夹导出快速路径：写 `.lmtrack` 分片清单与分片文件。
    pub(crate) fn write_fast_folder(&self, manifest_path: &std::path::Path) -> Result<bool> {
        fast::write_folder_track(self, manifest_path)
    }

    /// 文件夹加载：解析 LMFP 分片清单并读取同目录分片文件。
    pub(crate) fn decode_folder_manifest(
        bytes: &[u8],
        manifest_path: &std::path::Path,
    ) -> Result<Self> {
        fast::decode_folder_manifest(bytes, manifest_path)
    }

    /// 获取 CompactEvent 迭代器（零拷贝视图）。
    ///
    /// 延迟音轨（未展开为 v1 事件字节）会现场构造等价有序事件流，保证旧调用方可用。
    pub fn compact_events(&self) -> Result<CompactEventIter<'_>> {
        if let Some(notes) = &self.deferred_notes {
            let events = compact_events_from_notes(notes, self.meta.track_id);
            return Ok(CompactEventIter::Owned(events.into_iter()));
        }
        let (chunks, remainder) = self.events.as_chunks::<12>();
        if remainder.is_empty() {
            Ok(CompactEventIter::Bytes(chunks.iter()))
        } else {
            Err(CoreError::FileFormat(
                "lmtrack: event bytes length is not a multiple of 12".into(),
            ))
        }
    }

    /// 编码为字节（文件头 + bincode + zstd）
    pub fn encode(&self) -> Result<Vec<u8>> {
        crate::profiling::tracy_span!("project.lmtrack.encode");
        if self.deferred_notes.is_some() {
            if let Some(bytes) = fast::encode_single(self)? {
                return Ok(bytes);
            }
            return self.encode_legacy_v1_from_deferred();
        }
        self.encode_v1()
    }

    /// 旧版 LMTR v1 编码（保持历史字节行为）。
    fn encode_v1(&self) -> Result<Vec<u8>> {
        let mut result = Vec::new();

        // 写入文件头
        let header = LmtrackHeader {
            magic: *b"LMTR",
            version: 1,
            track_id: self.meta.track_id,
        };
        result.extend_from_slice(&header.to_bytes());

        // bincode 序列化主体
        let serialized = crate::profiling::tracy_zone!("project.lmtrack.bincode", {
            bincode::serialize(self).map_err(CoreError::from)?
        });

        // zstd 压缩
        let compressed = crate::profiling::tracy_zone!("project.lmtrack.zstd", {
            zstd::stream::encode_all(std::io::Cursor::new(serialized), 3)
                .map_err(|e| CoreError::Compression(format!("lmtrack zstd: {e}")))?
        });

        result.extend_from_slice(&compressed);
        Ok(result)
    }

    /// 延迟音轨回退到 v1 编码（超长音符 / 非规范字段时使用）。
    pub(crate) fn encode_legacy_v1_from_deferred(&self) -> Result<Vec<u8>> {
        let Some(notes) = &self.deferred_notes else {
            return Err(CoreError::FileFormat("lmtrack: 无延迟音符可展开".into()));
        };
        let events = compact_events_from_notes(notes, self.meta.track_id);
        let mut event_bytes = Vec::with_capacity(events.len() * 12);
        for event in &events {
            event_bytes.extend_from_slice(event.as_bytes());
        }
        let legacy = LmtrackData {
            meta: self.meta.clone(),
            events: event_bytes,
            event_count: events.len() as u64,
            note_count: self.note_count,
            deferred_notes: None,
        };
        legacy.encode_v1()
    }

    /// 从字节解码
    pub fn decode(bytes: &[u8]) -> Result<Self> {
        if bytes.len() < LmtrackHeader::SIZE {
            return Err(CoreError::FileFormat("lmtrack: too short".into()));
        }

        if &bytes[0..4] == fast::FAST_SINGLE_MAGIC {
            return fast::decode_single(bytes);
        }
        if &bytes[0..4] == fast::FAST_FOLDER_MAGIC {
            return Err(CoreError::FileFormat(
                "lmtrack: 分片清单必须从文件夹加载".into(),
            ));
        }

        // 验证魔数
        let header = LmtrackHeader::from_bytes(bytes)?;
        if &header.magic != b"LMTR" {
            return Err(CoreError::FileFormat("lmtrack: invalid magic".into()));
        }
        if header.version != 1 {
            return Err(CoreError::FileFormat(format!(
                "lmtrack: unsupported version {}",
                header.version
            )));
        }

        // zstd 解压
        let decompressed =
            zstd::stream::decode_all(std::io::Cursor::new(&bytes[LmtrackHeader::SIZE..]))
                .map_err(|e| CoreError::Compression(format!("lmtrack decompression: {e}")))?;

        // bincode 反序列化
        bincode::deserialize(&decompressed).map_err(CoreError::from)
    }
}

/// `CompactEvent` 迭代器：v1 字节零拷贝视图或延迟音轨现场展开。
pub enum CompactEventIter<'a> {
    /// v1 事件字节视图（12 字节/事件）。
    Bytes(std::slice::Iter<'a, [u8; 12]>),
    /// 延迟音轨现场展开的有序事件。
    Owned(std::vec::IntoIter<CompactEvent>),
}

impl Iterator for CompactEventIter<'_> {
    type Item = CompactEvent;

    fn next(&mut self) -> Option<Self::Item> {
        match self {
            Self::Bytes(chunks) => chunks.next().map(CompactEvent::from_bytes),
            Self::Owned(events) => events.next(),
        }
    }
}

/// 从分块音符构造与旧版 `track_slot_from_document` 逐字节一致的有序事件流
/// （绝对 tick 排序 → 相对 delta_tick）。
fn compact_events_from_notes(notes: &ChunkedList<NoteEvent>, track_id: u16) -> Vec<CompactEvent> {
    let mut events: Vec<CompactEvent> = Vec::with_capacity(notes.len() * 2);
    for note in notes {
        let [on, off] = note.to_compact_events(track_id);
        events.push(on);
        events.push(off);
    }
    events.sort_by_key(|event| event.delta_tick());
    let mut last_tick = 0u32;
    for event in &mut events {
        let absolute = event.delta_tick();
        event.set_delta_tick(absolute.saturating_sub(last_tick));
        last_tick = absolute;
    }
    events
}

#[cfg(test)]
mod tests {
    use super::*;

    fn create_test_meta(track_id: u16) -> TrackMeta {
        TrackMeta {
            track_id,
            name: format!("Track {}", track_id),
            channel: 0,
            port: 0,
            visibility: TrackVisibilitySer::Visible,
            solo: false,
            is_drum: false,
            max_tick: 1000,
        }
    }

    #[test]
    fn test_lmtrack_header_roundtrip() {
        let header = LmtrackHeader {
            magic: *b"LMTR",
            version: 1,
            track_id: 42,
        };
        let bytes = header.to_bytes();
        let decoded = LmtrackHeader::from_bytes(&bytes).expect("解码LmtrackHeader失败");
        assert_eq!(&decoded.magic, b"LMTR");
        assert_eq!(decoded.version, 1);
        assert_eq!(decoded.track_id, 42);
    }

    #[test]
    fn test_lmtrack_encode_decode() {
        let meta = create_test_meta(0);
        let events = vec![
            CompactEvent::new(
                0,
                0,
                lumino_midi_model::compact::EventKind::NoteOn,
                0,
                60,
                100,
            ),
            CompactEvent::new(
                480,
                0,
                lumino_midi_model::compact::EventKind::NoteOff,
                0,
                60,
                0,
            ),
        ];
        let data = LmtrackData::from_compact_events(meta, &events);

        assert_eq!(data.event_count, 2);
        assert_eq!(data.note_count, 1);

        let encoded = data.encode().expect("编码LmtrackData失败");
        let decoded = LmtrackData::decode(&encoded).expect("解码LmtrackData失败");

        assert_eq!(decoded.meta.track_id, 0);
        assert_eq!(decoded.event_count, 2);
        assert_eq!(decoded.note_count, 1);
    }

    #[test]
    fn test_lmtrack_invalid_magic() {
        let mut bytes = vec![0u8; 20];
        bytes[0..4].copy_from_slice(b"XXXX");
        let result = LmtrackData::decode(&bytes);
        assert!(result.is_err());
    }

    /// DRAW-040 / D4：lmtrack 版本与行为保持 1，版本 2 必须被拒绝
    #[test]
    fn test_lmtrack_rejects_version_2() {
        let data = LmtrackData::from_compact_events(create_test_meta(0), &[]);
        let mut encoded = data.encode().expect("编码LmtrackData失败");
        encoded[4..6].copy_from_slice(&2u16.to_le_bytes());
        assert!(
            LmtrackData::decode(&encoded).is_err(),
            "lmtrack 版本 2 必须被拒绝（D4：只改 lmshapes）"
        );
    }

    #[test]
    fn test_compact_events_iterator() {
        let meta = create_test_meta(1);
        let events = vec![
            CompactEvent::new(
                100,
                1,
                lumino_midi_model::compact::EventKind::NoteOn,
                2,
                64,
                80,
            ),
            CompactEvent::new(
                200,
                1,
                lumino_midi_model::compact::EventKind::NoteOff,
                2,
                64,
                0,
            ),
        ];
        let data = LmtrackData::from_compact_events(meta, &events);

        let collected: Vec<_> = data.compact_events().expect("构建迭代器失败").collect();
        assert_eq!(collected.len(), 2);
        assert_eq!(collected[0].delta_tick(), 100);
        assert_eq!(collected[1].delta_tick(), 200);
    }
}
