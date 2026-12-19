//! 大音轨快速路径的非音符事件（元事件 / SysEx / CC / PC / 弯音 / 触后）。
//!
//! 这些事件在绝大多数工程中数量很小，统一预编码到连续 arena，再按旧路径的
//! `(tick, priority)` 稳定排序；音符事件不进入此结构，由分片并行路径处理。

use super::{FastEvent, VARLEN_MASK};
use crate::error::{ExportError, ExportResult};
use crate::midi::MidiTrackData;

/// 一条非音符事件：`status == 0` 表示 Raw（完整事件体，含 FF/F0），
/// 否则为 MIDI channel 状态字节，`arena` 中存对应数据字节。
pub(super) struct SmallEvent {
    pub(super) tick: u32,
    pub(super) priority: u8,
    pub(super) status: u8,
    pub(super) body_off: usize,
    pub(super) body_len: usize,
}

/// 非音符事件集合 + 预编码事件体 arena。
pub(super) struct SmallEvents {
    events: Vec<SmallEvent>,
    arena: Vec<u8>,
}

impl SmallEvents {
    pub(super) fn events(&self) -> &[SmallEvent] {
        &self.events
    }

    /// 取第 `idx` 条事件、tick 与编码视图。
    pub(super) fn to_fast(&self, idx: usize) -> FastEvent<'_> {
        let event = &self.events[idx];
        if event.status == 0 {
            FastEvent::Raw(&self.arena[event.body_off..event.body_off + event.body_len])
        } else {
            let data_off = event.body_off;
            let len = event.body_len.min(2) as u8;
            let first = self.arena[data_off];
            let second = if event.body_len >= 2 {
                self.arena[data_off + 1]
            } else {
                0
            };
            FastEvent::Midi {
                status: event.status,
                data: [first, second],
                len,
            }
        }
    }

    /// 按旧 `collect_track_events` 的插入顺序收集非音符事件并稳定排序。
    pub(super) fn build(track: &MidiTrackData, include_globals: bool) -> ExportResult<Self> {
        let mut builder = Self {
            events: Vec::new(),
            arena: Vec::new(),
        };
        builder.push_identity(track)?;
        if include_globals {
            builder.push_tempo_events(track)?;
        }
        builder.push_channel_events(track);
        if include_globals {
            builder.push_global_meta(track)?;
        }
        builder.push_text_meta(track)?;
        builder.push_sysex_events(track)?;
        builder
            .events
            .sort_by_key(|event| (event.tick, event.priority));
        Ok(builder)
    }

    /// 1-2. 轨道名与 MIDI 端口元事件。
    fn push_identity(&mut self, track: &MidiTrackData) -> ExportResult<()> {
        if let Some(name) = track.name.as_deref() {
            self.push_raw_meta(0, 0x03, name.as_bytes())?;
        }
        if let Some(port) = track.midi_port {
            self.push_raw_meta(0, 0x21, &[port & 0x7F])?;
        }
        Ok(())
    }

    /// 3. 速度事件（全局事件，仅首轨）。
    fn push_tempo_events(&mut self, track: &MidiTrackData) -> ExportResult<()> {
        for tempo in &track.tempos {
            let value = midly::num::u24::try_from(tempo.tempo).ok_or_else(|| {
                ExportError::InvalidData(format!(
                    "tempo {} exceeds u24 range (0~16777215 µs/beat)",
                    tempo.tempo
                ))
            })?;
            let bytes = value.as_int().to_be_bytes();
            self.push_raw_meta(tempo.tick, 0x51, &[bytes[1], bytes[2], bytes[3]])?;
        }
        Ok(())
    }

    /// 4-8. 通道消息：PC → CC → 弯音 → 通道触后 → 复音触后。
    fn push_channel_events(&mut self, track: &MidiTrackData) {
        for pc in &track.program_changes {
            self.push_midi(pc.tick, 0xC0 | (pc.channel & 0x0F), &[pc.program & 0x7F]);
        }
        for cc in &track.control_changes {
            self.push_midi(
                cc.tick,
                0xB0 | (cc.channel & 0x0F),
                &[cc.controller & 0x7F, cc.value & 0x7F],
            );
        }
        for pb in &track.pitch_bends {
            let raw = pb.value & 0x3FFF;
            self.push_midi(
                pb.tick,
                0xE0 | (pb.channel & 0x0F),
                &[(raw & 0x7F) as u8, (raw >> 7) as u8],
            );
        }
        for at in &track.channel_aftertouch {
            self.push_midi(at.tick, 0xD0 | (at.channel & 0x0F), &[at.velocity & 0x7F]);
        }
        for at in &track.poly_aftertouch {
            self.push_midi(
                at.tick,
                0xA0 | (at.channel & 0x0F),
                &[at.key & 0x7F, at.velocity & 0x7F],
            );
        }
    }

    /// 9-10. 拍号与调号（全局事件，仅首轨）。
    fn push_global_meta(&mut self, track: &MidiTrackData) -> ExportResult<()> {
        for ts in &track.time_signatures {
            self.push_raw_meta(
                ts.tick,
                0x58,
                &[
                    ts.numerator,
                    ts.denominator,
                    ts.clocks_per_tick,
                    ts.notated_32nd_notes_per_beat,
                ],
            )?;
        }
        for ks in &track.key_signatures {
            let minor = u8::from(!ks.is_major);
            self.push_raw_meta(ks.tick, 0x59, &[ks.key as u8, minor])?;
        }
        Ok(())
    }

    /// 11-13. 歌词 / 标记 / 文本类元事件。
    fn push_text_meta(&mut self, track: &MidiTrackData) -> ExportResult<()> {
        for lyric in &track.lyrics {
            self.push_raw_meta(lyric.tick, 0x05, &lyric.bytes)?;
        }
        for marker in &track.markers {
            self.push_raw_meta(marker.tick, 0x06, &marker.bytes)?;
        }
        for text in &track.text_events {
            match text.meta_type {
                0x01 | 0x02 | 0x04 | 0x07 | 0x08 | 0x09 => {
                    self.push_raw_meta(text.tick, text.meta_type, &text.bytes)?;
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// 14. SysEx（0xF0 + varlen 长度 + payload）。
    fn push_sysex_events(&mut self, track: &MidiTrackData) -> ExportResult<()> {
        for sysex in &track.sys_ex {
            let data = &sysex.bytes;
            validate_varlen_len(data.len())?;
            let off = self.arena.len();
            self.arena.push(0xF0);
            push_varlen_to_vec(&mut self.arena, data.len() as u32);
            self.arena.extend_from_slice(data);
            let len = self.arena.len() - off;
            self.events.push(SmallEvent {
                tick: sysex.tick,
                priority: 0,
                status: 0,
                body_off: off,
                body_len: len,
            });
        }
        Ok(())
    }

    fn push_midi(&mut self, tick: u32, status: u8, data: &[u8]) {
        let off = self.arena.len();
        self.arena.extend_from_slice(data);
        let priority = match status >> 4 {
            0x8 => 1,
            0x9 => 5,
            0xB => 2,
            0xC => 3,
            _ => 4,
        };
        self.events.push(SmallEvent {
            tick,
            priority,
            status,
            body_off: off,
            body_len: data.len(),
        });
    }

    fn push_raw_meta(&mut self, tick: u32, meta_type: u8, data: &[u8]) -> ExportResult<()> {
        validate_varlen_len(data.len())?;
        let off = self.arena.len();
        self.arena.push(0xFF);
        self.arena.push(meta_type);
        push_varlen_to_vec(&mut self.arena, data.len() as u32);
        self.arena.extend_from_slice(data);
        let len = self.arena.len() - off;
        self.events.push(SmallEvent {
            tick,
            priority: 0,
            status: 0,
            body_off: off,
            body_len: len,
        });
        Ok(())
    }
}

fn validate_varlen_len(len: usize) -> ExportResult<()> {
    if len > VARLEN_MASK as usize {
        return Err(ExportError::MidiWrite(
            "varlen slice exceeds 28 bits".to_string(),
        ));
    }
    Ok(())
}

/// 与 `midly` 一致的可变长整数编码（跳过前导零组，至少写 1 字节）。
pub(super) fn push_varlen_to_vec(out: &mut Vec<u8>, value: u32) {
    let masked = value & VARLEN_MASK;
    if masked >= (1 << 21) {
        out.push(((masked >> 21) & 0x7F) as u8 | 0x80);
    }
    if masked >= (1 << 14) {
        out.push(((masked >> 14) & 0x7F) as u8 | 0x80);
    }
    if masked >= (1 << 7) {
        out.push(((masked >> 7) & 0x7F) as u8 | 0x80);
    }
    out.push((masked & 0x7F) as u8);
}
