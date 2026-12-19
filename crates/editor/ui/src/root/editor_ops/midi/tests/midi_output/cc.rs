//! CC / PitchBend 事件到达 MIDI 输出的完整链路测试
//!
//! 搭文档 / 装 lane / 启动模拟输出抽成夹具，测试本体只保留场景与断言
//! （T-41：单测 ≤40 行）。

use crate::editor::note::Note;
use crate::message::Message;
use crate::root::Root;
use crate::root::editor_ops::midi::tests::common::{MockOutput, create_root, wait_until};
use crate::toolbar;
use lumino_note_core::automation::{
    AutomationEvent, AutomationLane, AutomationTarget, SegmentShape,
};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

/// 模拟输出里四个计数器（播放线程写入，测试线程读取）。
struct OutputCounters {
    cc: Arc<AtomicU32>,
    pb: Arc<AtomicU32>,
    note_on: Arc<AtomicU32>,
    note_off: Arc<AtomicU32>,
}

/// 装一个带全量计数器的模拟输出，起播后按 `ready` 条件有界等待。
fn play_and_collect(
    root: &mut Root,
    mut ready: impl FnMut(&OutputCounters) -> bool,
) -> OutputCounters {
    let counters = OutputCounters {
        cc: Arc::new(AtomicU32::new(0)),
        pb: Arc::new(AtomicU32::new(0)),
        note_on: Arc::new(AtomicU32::new(0)),
        note_off: Arc::new(AtomicU32::new(0)),
    };
    root.set_midi_output(Box::new(MockOutput::with_all_counters(
        Arc::clone(&counters.note_on),
        Arc::clone(&counters.note_off),
        Arc::clone(&counters.cc),
        Arc::clone(&counters.pb),
    )));
    assert!(root.playback.pending_midi_output.is_some());

    root.update(Message::Toolbar(toolbar::Event::Play));
    assert!(root.playback.manager.is_some());

    // 起播命令屏障：确认输出安装与 Play 已被引擎线程处理。
    assert!(
        root.playback
            .manager
            .as_mut()
            .is_some_and(|manager| manager.flush_commands()),
        "播放线程应在超时内处理完起播命令"
    );
    assert!(
        wait_until(Duration::from_secs(2), || {
            root.update_playback();
            ready(&counters)
        }),
        "输出计数器就绪条件应在 2 秒内满足（cc={}, pb={}, note_on={}）",
        counters.cc.load(Ordering::Relaxed),
        counters.pb.load(Ordering::Relaxed),
        counters.note_on.load(Ordering::Relaxed)
    );
    counters
}

/// 在 track 0 / channel 0 上追加一条 automation lane。
fn push_lane(root: &mut Root, target: AutomationTarget, event: AutomationEvent) {
    root.editor
        .editor_state
        .data
        .automation_lanes
        .push(Arc::new(AutomationLane {
            target,
            track: 0,
            channel: 0,
            events: vec![event],
        }));
}

/// 带 1 个音符的 Root（track 0 需要有音符才能被选中）。
fn prepare_root_with_note() -> Root {
    let mut root = create_root();
    crate::root::editor_ops::midi::tests::common::attach_test_document(&mut root);
    root.editor.editor_state.data.current_track = 0;
    root.editor
        .editor_state
        .data
        .insert_note(0, Note::new(0.0, 60, 480.0));
    root
}

/// CC7 = Volume @0 / CC10 = Pan @480 / PitchBend center @240。
fn insert_cc_and_pb_lanes(root: &mut Root) {
    push_lane(
        root,
        AutomationTarget::CC { controller: 7 },
        AutomationEvent::new(0, 100, SegmentShape::Step),
    );
    push_lane(
        root,
        AutomationTarget::CC { controller: 10 },
        AutomationEvent::new(480, 64, SegmentShape::Step),
    );
    push_lane(
        root,
        AutomationTarget::PitchBend,
        AutomationEvent::new(240, 8192, SegmentShape::Step),
    );
}

fn lane_total(root: &Root) -> usize {
    root.editor.editor_state.data.automation_lanes.len()
}

fn current_track_lane_count(root: &Root) -> usize {
    let current_track = root.editor.editor_state.data.current_track as u16;
    root.editor
        .editor_state
        .data
        .automation_lanes
        .iter()
        .filter(|lane| lane.track == current_track)
        .count()
}

/// 双轨各 1 音符（不同通道）+ 3 条 CC 控制事件 + 总 tick。
fn document_with_cc_events() -> lumino_midi_loader::MidiDocument {
    use midly::loader::PackedControlEvent;

    let control_events = lumino_midi_loader::ChunkedList::from_sorted(vec![
        // track 0, ch 0, CC 7 (Volume), val=100, at tick 0
        PackedControlEvent::control_change(0, 0, 0, 7, 100),
        // track 0, ch 0, CC 10 (Pan), val=64, at tick 480
        PackedControlEvent::control_change(480, 0, 0, 10, 64),
        // track 1, ch 1, CC 7, val=80, at tick 0
        PackedControlEvent::control_change(0, 1, 1, 7, 80),
    ]);

    let mut doc = crate::test_helpers::make_test_document();
    doc.notes = vec![
        lumino_midi_loader::ChunkedList::from_sorted(vec![lumino_midi_loader::NoteEvent {
            start_tick: 0,
            end_tick: 960,
            key: 60,
            velocity: 100,
            release_velocity: 0,
            channel: 0,
        }]),
        lumino_midi_loader::ChunkedList::from_sorted(vec![lumino_midi_loader::NoteEvent {
            start_tick: 0,
            end_tick: 960,
            key: 64,
            velocity: 100,
            release_velocity: 0,
            channel: 1,
        }]),
    ];
    doc.key_signatures = vec![(0, 0, false)];
    doc.control_events = control_events;
    doc.total_ticks = 960;
    doc
}

/// 测试 CC 事件从 automation_lanes → update_playback_notes → 引擎 → MIDI 输出的完整链路
#[test]
fn test_cc_events_reach_midi_output() {
    let mut root = prepare_root_with_note();
    insert_cc_and_pb_lanes(&mut root);
    // 就绪条件与最终断言一致：CC 与 PitchBend 都至少到达一次。
    let counters = play_and_collect(&mut root, |counters| {
        counters.cc.load(Ordering::Relaxed) >= 1 && counters.pb.load(Ordering::Relaxed) >= 1
    });

    let actual_cc = counters.cc.load(Ordering::Relaxed);
    let actual_pb = counters.pb.load(Ordering::Relaxed);
    tracing::info!(
        "CC播放测试: CC={}, PB={}, NoteOn={}, NoteOff={}",
        actual_cc,
        actual_pb,
        counters.note_on.load(Ordering::Relaxed),
        counters.note_off.load(Ordering::Relaxed),
    );
    assert!(
        actual_cc >= 1,
        "CC 事件应该至少发送 1 次 (实际 {}) —— update_playback_notes 可能未将 CC 注入引擎、\
         或引擎未处理 midi_events、或消息未到达输出",
        actual_cc,
    );
    assert!(
        actual_pb >= 1,
        "PitchBend 事件应该至少发送 1 次 (实际 {})",
        actual_pb,
    );
    root.update(Message::Toolbar(toolbar::Event::Stop));
}

/// 加载含 CC 的文档并断言 lane 建好、当前轨就位（测试 2 的前半段）。
fn load_document_and_assert_lanes(root: &mut Root) {
    let document = document_with_cc_events();
    let track0_notes = document.get_track_notes(0);
    root.set_midi_document(document);

    let total = lane_total(root);
    tracing::info!("set_midi_document 后 automation_lanes 数量: {}", total);
    assert_eq!(
        total, 3,
        "应创建 3 个 automation lane (CC7/t0 + CC10/t0 + CC7/t1)"
    );

    root.load_track_notes(0, &track0_notes);
    assert_eq!(
        root.editor.editor_state.data.current_track, 0,
        "当前音轨应为 track 0"
    );
    let lanes = current_track_lane_count(root);
    tracing::info!("当前音轨的 automation lanes: {}", lanes);
    assert!(lanes > 0, "当前音轨应有 automation lanes");
}

/// 测试通过 set_midi_document 加载控制事件后，CC 能否正确播放
#[test]
fn test_cc_via_set_midi_document() {
    let mut root = create_root();
    load_document_and_assert_lanes(&mut root);

    // 就绪条件与最终断言一致：音符与 CC 都至少到达一次。
    let counters = play_and_collect(&mut root, |counters| {
        counters.note_on.load(Ordering::Relaxed) >= 1 && counters.cc.load(Ordering::Relaxed) >= 1
    });
    let actual_cc = counters.cc.load(Ordering::Relaxed);
    let actual_note_on = counters.note_on.load(Ordering::Relaxed);
    tracing::info!(
        "set_midi_document CC测试: CC={}, NoteOn={}",
        actual_cc,
        actual_note_on
    );
    assert!(
        actual_note_on >= 1,
        "音符应该播放 (实际 NoteOn={})",
        actual_note_on,
    );
    assert!(
        actual_cc >= 1,
        "通过 set_midi_document 加载的 CC 事件应该至少发送 1 次 (实际 {})\
         —— 检查 set_midi_document 是否正确填充了 automation_lanes，\
         以及 update_playback_notes() 是否从中提取了 CC 事件",
        actual_cc,
    );
    root.update(Message::Toolbar(toolbar::Event::Stop));
}
