//! REND-007 S3：SysEx 指令时间线、派生消息与同 tick 顺序测试。

use super::*;
use lumino_midi_loader::TrackManager;

/// GS Reset 字节样本（Roland 校验和 41）。
const GS_RESET: &[u8] = &[
    0xF0, 0x41, 0x10, 0x42, 0x12, 0x40, 0x00, 0x7F, 0x00, 0x41, 0xF7,
];
/// GS Use for Rhythm Part，part 1（→ 通道 0），数据 01 = 鼓。
const GS_RHYTHM_CH0: &[u8] = &[
    0xF0, 0x41, 0x10, 0x42, 0x12, 0x40, 0x11, 0x15, 0x01, 0x19, 0xF7,
];
/// XG Drum Setup（整体不支持，应被忽略）。
const XG_DRUM_SETUP: &[u8] = &[0xF0, 0x43, 0x10, 0x4C, 0x30, 0x0A, 0x00, 0x40, 0xF7];

/// 构造带 SysEx 的单轨空文档。
fn doc_with_sys_ex(sys_ex: Vec<(u32, u16, Vec<u8>)>) -> Arc<MidiDocument> {
    Arc::new(MidiDocument {
        notes: vec![lumino_midi_loader::ChunkedList::new()],
        tempo_changes: vec![(0, 120.0)],
        time_signatures: vec![(0, 4, 4)],
        key_signatures: vec![(0, 0, false)],
        control_events: lumino_midi_loader::ChunkedList::new(),
        lyrics: vec![],
        markers: vec![],
        text_events: vec![],
        sys_ex,
        track_names: vec![None],
        total_ticks: 0,
        track_count: 1,
        tracks: TrackManager::new(1),
        division: 480,
        track_ports: vec![],
        track_max_end_ticks: lumino_midi_loader::MidiDocument::new_track_max_ticks(1),
    })
}

/// 带文档的播放引擎。
fn engine_with_doc(doc: Arc<MidiDocument>) -> PlaybackEngine {
    let mut engine = PlaybackEngine::new(Arc::new(Mutex::new(Playback::new(480))));
    engine.set_document(doc, 0);
    engine
}

/// 取出复位消息的全局通道序列。
fn reset_channels(messages: &[MidiMessage]) -> Vec<u16> {
    messages
        .iter()
        .filter_map(|message| match message {
            MidiMessage::ChannelReset { channel } => Some(*channel),
            _ => None,
        })
        .collect()
}

/// 取出模态消息的 `(通道, 值)` 序列。
fn percussion_modes(messages: &[MidiMessage]) -> Vec<(u16, bool)> {
    messages
        .iter()
        .filter_map(|message| match message {
            MidiMessage::PercussionMode { channel, on } => Some((*channel, *on)),
            _ => None,
        })
        .collect()
}

#[test]
fn reset_emits_channel_reset_and_default_modality() {
    let mut engine = engine_with_doc(doc_with_sys_ex(vec![(0, 0, GS_RESET.to_vec())]));
    let mut messages = Vec::new();

    engine.process_sysex(0.0, &mut messages);

    let expected_resets: Vec<u16> = (0..16).collect();
    let expected_modes: Vec<(u16, bool)> = (0..16).map(|ch| (ch, ch == 9)).collect();
    assert_eq!(
        reset_channels(&messages),
        expected_resets,
        "端口块应逐通道派生复位消息"
    );
    assert_eq!(
        percussion_modes(&messages),
        expected_modes,
        "复位后必须显式重发默认模态（ch9 为鼓）"
    );
}

#[test]
fn rhythm_part_emits_single_percussion_mode() {
    let mut engine = engine_with_doc(doc_with_sys_ex(vec![(0, 0, GS_RHYTHM_CH0.to_vec())]));
    let mut messages = Vec::new();

    engine.process_sysex(0.0, &mut messages);

    assert_eq!(
        percussion_modes(&messages),
        vec![(0, true)],
        "只应派生目标通道的模态切换"
    );
    assert!(
        reset_channels(&messages).is_empty(),
        "鼓通道重指派不是复位，不得派生复位消息"
    );
}

#[test]
fn ignored_sysex_emits_no_modality_command_but_passes_through() {
    let mut engine = engine_with_doc(doc_with_sys_ex(vec![(0, 0, XG_DRUM_SETUP.to_vec())]));
    let mut messages = Vec::new();

    engine.process_sysex(0.0, &mut messages);

    assert!(
        percussion_modes(&messages).is_empty() && reset_channels(&messages).is_empty(),
        "被内置解释器忽略的 SysEx 不得派生任何模态/复位指令"
    );
    // S4 语义：被忽略的条目仍原样透传——外部设备可能原生支持（如 XG Drum Setup）。
    assert_eq!(
        passthrough_messages(&messages),
        vec![(0, XG_DRUM_SETUP.to_vec())],
        "被忽略的 SysEx 必须原样透传给外部设备"
    );
}

#[test]
fn sysex_cursor_advances_and_does_not_replay() {
    let mut engine = engine_with_doc(doc_with_sys_ex(vec![
        (0, 0, GS_RHYTHM_CH0.to_vec()),
        (480, 0, GS_RHYTHM_CH0.to_vec()),
    ]));
    let mut first = Vec::new();
    engine.process_sysex(0.0, &mut first);
    let mut second = Vec::new();
    engine.process_sysex(480.0, &mut second);
    let mut third = Vec::new();
    engine.process_sysex(960.0, &mut third);

    assert_eq!(percussion_modes(&first), vec![(0, true)], "tick 0 的指令");
    assert_eq!(
        percussion_modes(&second),
        vec![(0, true)],
        "tick 480 的指令"
    );
    assert!(third.is_empty(), "游标已推进，不得重复派发");
}

#[test]
fn sysex_precedes_same_tick_note_on() {
    let mut doc = doc_with_sys_ex(vec![(0, 0, GS_RESET.to_vec())]);
    Arc::make_mut(&mut doc).notes = vec![lumino_midi_loader::ChunkedList::from_sorted(vec![
        DocNoteEvent::new(0, 480, 60, 100, 0),
    ])];
    let mut engine = engine_with_doc(doc);

    engine.play();
    let messages = engine.update().clone();

    let first_reset = messages
        .iter()
        .position(|m| matches!(m, MidiMessage::ChannelReset { .. }))
        .expect("应派生复位消息");
    let first_note = messages
        .iter()
        .position(|m| matches!(m, MidiMessage::NoteOn { .. }))
        .expect("应派生 NoteOn");
    assert!(
        first_reset < first_note,
        "同 tick 的模态/复位指令必须先于 NoteOn（统一排序规则）"
    );
}

#[test]
fn reset_syncs_tracker_for_later_bank_select() {
    let mut engine = engine_with_doc(doc_with_sys_ex(vec![(0, 0, GS_RESET.to_vec())]));
    let mut messages = Vec::new();
    engine.process_sysex(0.0, &mut messages);

    // 复位后 tracker 回到默认：ch9 为鼓且无 Bank Select 证据，
    // 随后的 CC0=120 对 ch9 不应再触发切换（已是鼓）。
    assert_eq!(
        engine.percussion.observe_cc(9, 0, 120),
        None,
        "复位后 ch9 已是鼓，Bank Select 不应重复触发切换"
    );
    assert_eq!(
        engine.percussion.observe_cc(0, 0, 120),
        Some(true),
        "复位后 ch0 为旋律，Bank Select 应触发切换"
    );
}

// ── REND-007 S4：外部设备透传派生 ────────────────────────────────

/// 取出透传消息的 `(端口, 字节)` 序列。
fn passthrough_messages(messages: &[MidiMessage]) -> Vec<(u8, Vec<u8>)> {
    messages
        .iter()
        .filter_map(|message| match message {
            MidiMessage::SysEx { port, bytes } => Some((*port, bytes.clone())),
            _ => None,
        })
        .collect()
}

#[test]
fn every_sysex_entry_derives_passthrough_message() {
    let mut engine = engine_with_doc(doc_with_sys_ex(vec![
        (0, 0, GS_RESET.to_vec()),
        (0, 0, XG_DRUM_SETUP.to_vec()),
    ]));
    let mut messages = Vec::new();

    engine.process_sysex(0.0, &mut messages);

    assert_eq!(
        passthrough_messages(&messages),
        vec![(0, GS_RESET.to_vec()), (0, XG_DRUM_SETUP.to_vec()),],
        "所有条目都应派生透传——被内置解释器忽略的（Drum Setup）外部设备可能支持"
    );
}

#[test]
fn passthrough_bytes_are_verbatim_with_source_port() {
    let mut doc = doc_with_sys_ex(vec![(0, 0, XG_DRUM_SETUP.to_vec())]);
    Arc::make_mut(&mut doc).track_ports = vec![2];
    let mut engine = engine_with_doc(doc);
    let mut messages = Vec::new();

    engine.process_sysex(0.0, &mut messages);

    assert_eq!(
        passthrough_messages(&messages),
        vec![(2, XG_DRUM_SETUP.to_vec())],
        "透传字节必须原样（不解释不重写），并携带来源端口"
    );
}

#[test]
fn passthrough_does_not_replay_after_cursor_advances() {
    let mut engine = engine_with_doc(doc_with_sys_ex(vec![(0, 0, GS_RESET.to_vec())]));
    let mut first = Vec::new();
    engine.process_sysex(0.0, &mut first);
    let mut second = Vec::new();
    engine.process_sysex(480.0, &mut second);

    assert_eq!(
        passthrough_messages(&first),
        vec![(0, GS_RESET.to_vec())],
        "首次应派生透传"
    );
    assert!(
        passthrough_messages(&second).is_empty(),
        "游标推进后不得重复透传"
    );
}

// ── REND-007 B3：实时链与导出链共享基准对拍 ──────────────────────

/// 端口 0 块复位的归一化期望：`(类型, 通道, 模态值)`，类型 0=模态、1=复位。
///
/// **与 export 侧同名测试使用同一份期望**——两条链各自锚定同一基准，
/// 间接保证导出与实时的 SysEx 语义一致（跨 crate 对拍）。
fn expected_port_reset() -> Vec<(u8, u32, bool)> {
    (0_u32..16)
        .flat_map(|ch| [(1, ch, false), (0, ch, ch == 9)])
        .collect()
}

/// 归一化 SysEx 派生事件（滤掉透传与其它消息）。
fn normalized_sysex_events(messages: &[MidiMessage]) -> Vec<(u8, u32, bool)> {
    messages
        .iter()
        .filter_map(|message| match message {
            MidiMessage::PercussionMode { channel, on } => Some((0, u32::from(*channel), *on)),
            MidiMessage::ChannelReset { channel } => Some((1, u32::from(*channel), false)),
            _ => None,
        })
        .collect()
}

/// B3 实时侧：Reset@0 → 鼓通道 ch0@480 → Reset@960 的序列必须等于共享基准。
#[test]
fn sysex_chain_matches_shared_baseline() {
    let mut engine = engine_with_doc(doc_with_sys_ex(vec![
        (0, 0, GS_RESET.to_vec()),
        (480, 0, GS_RHYTHM_CH0.to_vec()),
        (960, 0, GS_RESET.to_vec()),
    ]));
    let mut messages = Vec::new();

    engine.process_sysex(0.0, &mut messages);
    engine.process_sysex(480.0, &mut messages);
    engine.process_sysex(960.0, &mut messages);

    let mut expected = expected_port_reset();
    expected.push((0, 0, true));
    expected.extend(expected_port_reset());

    assert_eq!(
        normalized_sysex_events(&messages),
        expected,
        "实时链 SysEx 序列必须与共享基准一致（与导出链同素材同期望）"
    );
}
