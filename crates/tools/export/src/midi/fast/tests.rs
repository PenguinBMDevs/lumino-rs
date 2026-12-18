//! 快速 MIDI 写出器与旧 `midly` 路径的字节级一致性测试。

use lumino_midi_model::NoteEvent;
use lumino_midi_model::chunked_list::ChunkedList;

use crate::midi::export::export_midi_to_bytes_midly;
use crate::midi::{
    MidiChannelAftertouchEvent, MidiControlChangeEvent, MidiExportData, MidiExportOptions,
    MidiKeySignatureEvent, MidiLyricEvent, MidiMarkerEvent, MidiPitchBendEvent,
    MidiPolyAftertouchEvent, MidiProgramChangeEvent, MidiSysExEvent, MidiTempoEvent,
    MidiTextMetaEvent, MidiTimeSignatureEvent, MidiTrackData, export_midi, export_midi_to_bytes,
};

fn note(start: u32, end: u32, key: u8, vel: u8, rel: u8, ch: u8) -> NoteEvent {
    NoteEvent::new_with_release(start, end, key, vel, rel, ch)
}

type RichChannelEvents = (
    Vec<MidiProgramChangeEvent>,
    Vec<MidiControlChangeEvent>,
    Vec<MidiPitchBendEvent>,
    Vec<MidiChannelAftertouchEvent>,
    Vec<MidiPolyAftertouchEvent>,
);

fn rich_channel_events() -> RichChannelEvents {
    let pc = vec![
        MidiProgramChangeEvent {
            tick: 100,
            channel: 0,
            program: 5,
        },
        MidiProgramChangeEvent {
            tick: 100,
            channel: 1,
            program: 200,
        },
    ];
    let cc = vec![
        MidiControlChangeEvent {
            tick: 100,
            channel: 0,
            controller: 7,
            value: 100,
        },
        MidiControlChangeEvent {
            tick: 0,
            channel: 15,
            controller: 250,
            value: 130,
        },
    ];
    let pb = vec![
        MidiPitchBendEvent {
            tick: 100,
            channel: 0,
            value: 0x2000,
        },
        MidiPitchBendEvent {
            tick: 0,
            channel: 3,
            value: 0xFFFF,
        },
    ];
    let chat = vec![MidiChannelAftertouchEvent {
        tick: 0,
        channel: 2,
        velocity: 140,
    }];
    let poly = vec![MidiPolyAftertouchEvent {
        tick: 100,
        channel: 4,
        key: 200,
        velocity: 99,
    }];
    (pc, cc, pb, chat, poly)
}

fn rich_meta_events() -> (
    Vec<MidiLyricEvent>,
    Vec<MidiMarkerEvent>,
    Vec<MidiTextMetaEvent>,
    Vec<MidiSysExEvent>,
) {
    let lyrics = vec![MidiLyricEvent {
        tick: 0,
        bytes: b"la".to_vec(),
    }];
    let markers = vec![MidiMarkerEvent {
        tick: 100,
        bytes: b"mark".to_vec(),
    }];
    let texts = vec![
        MidiTextMetaEvent {
            tick: 0,
            meta_type: 0x01,
            bytes: b"text".to_vec(),
        },
        MidiTextMetaEvent {
            tick: 100,
            meta_type: 0x08,
            bytes: b"prog".to_vec(),
        },
        MidiTextMetaEvent {
            tick: 0,
            meta_type: 0x7F,
            bytes: b"ignored".to_vec(),
        },
    ];
    let sysex = vec![MidiSysExEvent {
        tick: 0,
        bytes: vec![0x7E, 0x00, 0x09, 0x01],
    }];
    (lyrics, markers, texts, sysex)
}

/// 构造覆盖全事件类型、同 tick 多流、跨分区边界的导出数据。
fn rich_export_data(notes: Vec<NoteEvent>, format: u16) -> MidiExportData {
    let (pc, cc, pb, chat, poly) = rich_channel_events();
    let (lyrics, markers, text_events, sys_ex) = rich_meta_events();
    let setup = MidiTrackData {
        notes: Vec::new(),
        deferred_notes: Some(ChunkedList::from_sorted(notes)),
        tempos: vec![MidiTempoEvent {
            tick: 0,
            tempo: 500_000,
        }],
        time_signatures: vec![MidiTimeSignatureEvent {
            tick: 0,
            numerator: 4,
            denominator: 2,
            clocks_per_tick: 24,
            notated_32nd_notes_per_beat: 8,
        }],
        key_signatures: vec![MidiKeySignatureEvent {
            tick: 0,
            key: -3,
            is_major: false,
        }],
        program_changes: pc,
        control_changes: cc,
        pitch_bends: pb,
        channel_aftertouch: chat,
        poly_aftertouch: poly,
        lyrics,
        markers,
        text_events,
        sys_ex,
        midi_port: Some(3),
        name: Some("Setup".to_string()),
    };
    let conductor = MidiTrackData {
        tempos: vec![MidiTempoEvent {
            tick: 0,
            tempo: 600_000,
        }],
        time_signatures: vec![],
        name: Some("Conductor".to_string()),
        ..Default::default()
    };
    MidiExportData {
        options: MidiExportOptions { format, ppqn: 480 },
        tracks: vec![conductor, setup],
    }
}

fn assert_bytes_equal(fast: &[u8], legacy: &[u8], label: &str) {
    if fast == legacy {
        return;
    }
    let mismatch = fast
        .iter()
        .zip(legacy.iter())
        .position(|(a, b)| a != b)
        .unwrap_or(fast.len().min(legacy.len()));
    panic!(
        "{label}: 首个差异 offset={mismatch} fast_len={} legacy_len={}",
        fast.len(),
        legacy.len()
    );
}

#[test]
fn test_fast_matches_midly_small_all_event_types() {
    let mut notes = Vec::new();
    for i in 0..2000u32 {
        let tick = (i * 37) % 4000;
        let key = (i % 256) as u8;
        let end = if i % 11 == 0 { tick } else { tick + (i % 97) };
        notes.push(note(
            tick,
            end,
            key,
            (i * 7 % 200) as u8,
            (i * 13 % 200) as u8,
            (i % 16) as u8,
        ));
    }
    // 乱序输入不保证有序？ChunkedList 要求按 start_tick 有序；这里排序
    notes.sort_by_key(|n| n.start_tick);
    // 追加一条 end < start 的异常音符，验证 end 归一化与旧路径一致
    notes.push(note(3999, 10, 60, 100, 64, 0));
    notes.sort_by_key(|n| n.start_tick);

    let data = rich_export_data(notes, 1);
    let fast = export_midi_to_bytes(&data).expect("fast export");
    let legacy = export_midi_to_bytes_midly(&data).expect("legacy export");
    assert_bytes_equal(&fast, &legacy, "快速路径必须与旧 midly 字节完全一致");

    // format 2 同样逐字节一致
    let data2 = rich_export_data(
        data.tracks[1]
            .deferred_notes
            .as_ref()
            .expect("deferred notes")
            .to_vec(),
        2,
    );
    let fast2 = export_midi_to_bytes(&data2).expect("fast export fmt2");
    let legacy2 = export_midi_to_bytes_midly(&data2).expect("legacy export fmt2");
    assert_bytes_equal(&fast2, &legacy2, "format 2 快速路径字节一致");

    // 写盘路径与内存字节一致
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("out.mid");
    export_midi(&path, &data).expect("write fast midi");
    let written = std::fs::read(&path).expect("read midi");
    assert_eq!(written, legacy, "mmap 写盘字节必须与旧路径一致");
}

#[test]
fn test_fast_multi_partition_matches_midly() {
    // 1,000,005 音符 → 2 个分片，覆盖跨分片 delta/running-status 传播
    let mut notes = Vec::with_capacity(1_000_005);
    let mut state = 0x1234_5678u64;
    for _ in 0..1_000_000u32 {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        let start = ((state >> 33) % 2_000_000) as u32;
        let len = 1 + (((state >> 11) % 5000) as u32);
        notes.push(note(
            start,
            start + len,
            (state & 0x7F) as u8,
            ((state >> 8) & 0x7F) as u8,
            ((state >> 16) & 0x7F) as u8,
            ((state >> 24) & 0x0F) as u8,
        ));
    }
    notes.push(note(1_999_999, 2_000_010, 255, 127, 127, 15));
    notes.sort_by_key(|n| n.start_tick);

    let data = rich_export_data(notes, 1);
    let fast = export_midi_to_bytes(&data).expect("fast export");
    let legacy = export_midi_to_bytes_midly(&data).expect("legacy export");
    assert_bytes_equal(&fast, &legacy, "多分片快速路径必须逐字节一致");

    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("multi.mid");
    export_midi(&path, &data).expect("write multi-partition midi");
    let written = std::fs::read(&path).expect("read midi");
    assert_bytes_equal(&written, &legacy, "多分片 mmap 写盘字节一致");
}

#[test]
fn test_overlong_note_falls_back_to_midly() {
    let mut notes = vec![
        note(0, 100, 60, 100, 10, 0),
        note(50, 50 + 40_000, 64, 90, 20, 3),
        note(70, 180, 67, 80, 30, 5),
    ];
    notes.sort_by_key(|event| event.start_tick);
    let data = rich_export_data(notes, 1);
    let fast = export_midi_to_bytes(&data).expect("fallback export");
    let legacy = export_midi_to_bytes_midly(&data).expect("legacy export");
    assert_bytes_equal(&fast, &legacy, "超长音符回退旧路径字节一致");
}

#[test]
fn test_format0_deferred_matches_vec_notes() {
    let notes_v: Vec<NoteEvent> = (0..500u32)
        .map(|i| {
            let tick = (i * 13) % 1000;
            note(
                tick,
                tick + (i % 50),
                (i % 128) as u8,
                90,
                40,
                (i % 16) as u8,
            )
        })
        .collect();
    let mut sorted = notes_v.clone();
    sorted.sort_by_key(|n| n.start_tick);

    let data_deferred = rich_export_data(sorted.clone(), 0);
    let mut vec_track = MidiTrackData {
        notes: Vec::new(),
        ..Default::default()
    };
    for n in &sorted {
        vec_track.notes.push(crate::midi::MidiNoteEvent {
            tick: n.start_tick,
            channel: n.channel,
            key: n.key,
            velocity: n.velocity,
            release_velocity: n.release_velocity,
            duration: n.length(),
        });
    }
    let mut data_vec = data_deferred.clone();
    data_vec.tracks[1] = MidiTrackData {
        notes: vec_track.notes,
        tempos: data_deferred.tracks[1].tempos.clone(),
        time_signatures: data_deferred.tracks[1].time_signatures.clone(),
        key_signatures: data_deferred.tracks[1].key_signatures.clone(),
        program_changes: data_deferred.tracks[1].program_changes.clone(),
        control_changes: data_deferred.tracks[1].control_changes.clone(),
        pitch_bends: data_deferred.tracks[1].pitch_bends.clone(),
        channel_aftertouch: data_deferred.tracks[1].channel_aftertouch.clone(),
        poly_aftertouch: data_deferred.tracks[1].poly_aftertouch.clone(),
        lyrics: data_deferred.tracks[1].lyrics.clone(),
        markers: data_deferred.tracks[1].markers.clone(),
        text_events: data_deferred.tracks[1].text_events.clone(),
        sys_ex: data_deferred.tracks[1].sys_ex.clone(),
        midi_port: data_deferred.tracks[1].midi_port,
        name: data_deferred.tracks[1].name.clone(),
        ..Default::default()
    };
    let a = export_midi_to_bytes(&data_deferred).expect("deferred fmt0");
    let b = export_midi_to_bytes(&data_vec).expect("vec fmt0");
    assert_eq!(a, b, "format 0 延迟音符旧路径与 Vec 等价");
}
