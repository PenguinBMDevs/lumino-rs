//! MIDI 写出器测试的共享夹具。
//!
//! 1. 这里只服务 MIDI **写出器**测试：加载文档 → 构造 `MidiExportData` → 写字节 →
//!    逐字段往返比对，验证"保存 = 无损往返"。
//! 2. 本模块刻意**不**复用 `synth_config::build_export_data`：后者是 GPU 临时 MIDI
//!    链路的构建函数，会丢弃 aftertouch / lyrics / markers / text / sysex，并把音符
//!    `duration` 钳到 ≥1；写出器若要无损往返，必须逐字段透传这些事件，两者口径不同。
//! 3. 若将来要让两条链路合流，属于"导出映射规则"变更，需先做产品决策再单独排期；
//!    不要图省事让本夹具直接调用 GPU 的生产构建函数，否则无损往返断言会失效。

#![allow(dead_code)]
// 说明：Cargo 会把本文件当作独立 test target 编译，未使用的 helper 在该 target 下会
// 触发 dead_code，在 `-D warnings` 门禁里报错，故整体放行。

use lumino_export::midi::{
    MidiExportData, MidiExportOptions, MidiNoteEvent, MidiTempoEvent, MidiTimeSignatureEvent,
    MidiTrackData, extract_passthrough_events, extract_pc_cc_events,
};
use lumino_midi_loader::{MidiDocument, bpm_to_tempo};

/// 从加载后的 `MidiDocument` 构造导出数据（走生产级提取函数，
/// 与 `editor_midi` 保存路径同一数据源，保证测试测的是真链路）。
pub fn build_export_data_from_doc(doc: &MidiDocument) -> MidiExportData {
    let (pc_by_track, cc_by_track) = extract_pc_cc_events(doc);
    let pass = extract_passthrough_events(doc);

    let tracks: Vec<MidiTrackData> = (0..doc.track_count())
        .map(|i| {
            let track_id = i as u16;
            let notes: Vec<MidiNoteEvent> = doc.notes[i]
                .iter()
                .map(|n| MidiNoteEvent {
                    tick: n.start_tick,
                    channel: n.channel,
                    key: n.key,
                    velocity: n.velocity,
                    release_velocity: n.release_velocity,
                    // tick=0 与零长度音符按原样写出（与编辑器保存路径一致，不钳制）
                    duration: n.length(),
                })
                .collect();
            MidiTrackData {
                notes,
                tempos: if i == 0 {
                    doc.tempo_changes
                        .iter()
                        .map(|&(tick, bpm)| MidiTempoEvent {
                            tick,
                            tempo: bpm_to_tempo(bpm as f64),
                        })
                        .collect()
                } else {
                    Vec::new()
                },
                time_signatures: if i == 0 {
                    doc.time_signatures
                        .iter()
                        .map(|&(tick, num, den)| MidiTimeSignatureEvent {
                            tick,
                            numerator: num,
                            denominator: human_denom_to_pow2(den),
                            clocks_per_tick: 24,
                            notated_32nd_notes_per_beat: 8,
                        })
                        .collect()
                } else {
                    Vec::new()
                },
                key_signatures: if i == 0 {
                    pass.key_signatures.clone()
                } else {
                    Vec::new()
                },
                program_changes: pc_by_track.get(&track_id).cloned().unwrap_or_default(),
                control_changes: cc_by_track.get(&track_id).cloned().unwrap_or_default(),
                pitch_bends: pass.pitch_bends.get(&track_id).cloned().unwrap_or_default(),
                channel_aftertouch: pass
                    .channel_aftertouch
                    .get(&track_id)
                    .cloned()
                    .unwrap_or_default(),
                poly_aftertouch: pass
                    .poly_aftertouch
                    .get(&track_id)
                    .cloned()
                    .unwrap_or_default(),
                lyrics: pass.lyrics.get(&track_id).cloned().unwrap_or_default(),
                markers: pass.markers.get(&track_id).cloned().unwrap_or_default(),
                text_events: pass.text_events.get(&track_id).cloned().unwrap_or_default(),
                sys_ex: pass.sys_ex.get(&track_id).cloned().unwrap_or_default(),
                midi_port: pass.midi_ports.get(&track_id).copied(),
                name: doc.track_name(i).map(|s| s.to_string()),
            }
        })
        .collect();

    MidiExportData {
        options: MidiExportOptions {
            format: 1,
            ppqn: doc.division,
        },
        tracks,
    }
}

/// SMF 拍号分母（人类可读值）→ 2 的幂次（`midly` 写盘口径）。
pub fn human_denom_to_pow2(d: u8) -> u8 {
    match d {
        1 => 0,
        2 => 1,
        4 => 2,
        8 => 3,
        16 => 4,
        32 => 5,
        64 => 6,
        _ => 2,
    }
}
