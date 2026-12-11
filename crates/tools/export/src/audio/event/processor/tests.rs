//! MidiEventProcessor 单测（从 processor.rs 拆出）

use super::*;

/// 单端口：恒等映射，且**忽略**传入端口（门控关闭，零行为变化）。
#[test]
fn single_port_is_identity_and_ignores_port() {
    let config = AudioRenderConfig::default();
    for ch in 0u8..16 {
        assert_eq!(global_event_channel(&config, 0, ch), u32::from(ch));
    }
    assert_eq!(
        global_event_channel(&config, 7, 5),
        5u32,
        "单端口下端口必须被忽略（门控关闭）"
    );
}

/// 多端口：`port*16+ch`，端口 0 恒等，端口间互不重叠。
#[test]
fn multi_port_maps_to_port_blocks() {
    let config = AudioRenderConfig {
        midi_max_port: 6,
        ..Default::default()
    };
    assert_eq!(global_event_channel(&config, 0, 5), 5);
    assert_eq!(global_event_channel(&config, 1, 5), 21, "端口 1 ch5 → 21");
    assert_eq!(global_event_channel(&config, 1, 9), 25, "端口 1 ch9 → 25");
    assert_eq!(global_event_channel(&config, 6, 15), 111, "7 端口边界");
}

/// 超产品上限端口折叠到端口 15 块（B1），不丢事件。
#[test]
fn over_limit_port_folds_to_last_block() {
    let config = AudioRenderConfig {
        midi_max_port: 127,
        ..Default::default()
    };
    assert_eq!(
        global_event_channel(&config, 127, 3),
        15 * 16 + 3,
        "超上限端口应折叠到端口 15 块"
    );
    assert_eq!(global_event_channel(&config, 16, 9), 15 * 16 + 9);
}

// ── #102 ①：事件级端口映射 e2e（记录型合成桩）──────────────────

use crate::audio::stream::VecSampleSink;
use crate::audio::tick_conv::TickToTime;
use midly::num::{u4, u7};
use xsynth_core::{AudioStreamParams, ChannelCount};

/// 记录型合成桩：收集派发事件，渲染输出静音。
struct RecordingSink {
    events: Vec<SynthEvent>,
    params: AudioStreamParams,
}

impl RecordingSink {
    fn new(sample_rate: u32) -> Self {
        Self {
            events: Vec::new(),
            params: AudioStreamParams::new(sample_rate, ChannelCount::Stereo),
        }
    }

    /// 仅 `SynthEvent::Channel` 的全局通道序列（事件级映射断言用）。
    fn event_channels(&self) -> Vec<u32> {
        self.events
            .iter()
            .filter_map(|event| match event {
                SynthEvent::Channel(ch, _) => Some(*ch),
                SynthEvent::AllChannels(_) => None,
            })
            .collect()
    }
}

impl SynthBackend for RecordingSink {
    fn stream_params(&self) -> &AudioStreamParams {
        &self.params
    }

    fn send_event(&mut self, event: SynthEvent) {
        self.events.push(event);
    }

    fn read_samples_unchecked(&mut self, buffer: &mut [f32]) {
        buffer.fill(0.0);
    }
}

/// 构造指定 MIDI 通道的 NoteOn（力度 100）。
fn note_on(channel: u8, key: u8) -> TrackEventKind<'static> {
    TrackEventKind::Midi {
        channel: u4::from(channel),
        message: MidiMessage::NoteOn {
            key,
            vel: u7::from(100),
        },
    }
}

/// #102 ①：多端口事件级映射——`dispatch_event` 全链路把 (port, ch) 落到
/// `port*16+ch` 全局通道；超上限端口折叠到 15 块（B1 决策）。
#[test]
fn dispatch_event_maps_multi_port_to_global_channels() {
    let config = AudioRenderConfig {
        midi_max_port: 1, // 32 全局通道
        ..Default::default()
    };
    let mut recorder = RecordingSink::new(config.sample_rate);
    let mut conv = TickToTime::new(vec![(0, 120.0)], 480);
    let mut sink = VecSampleSink::new();
    {
        let mut processor = MidiEventProcessor::new(&config, &mut recorder, &mut conv, &mut sink);
        processor
            .dispatch_event(&note_on(0, 60), 0)
            .expect("端口 0 note on");
        processor
            .dispatch_event(&note_on(5, 61), 1)
            .expect("端口 1 note on");
        processor
            .dispatch_event(&note_on(9, 36), 7)
            .expect("上限内端口按自身块映射");
        processor
            .dispatch_event(&note_on(3, 62), 20)
            .expect("超上限端口折叠");
    }
    assert_eq!(
        recorder.event_channels(),
        vec![0, 16 + 5, 7 * 16 + 9, 15 * 16 + 3],
        "(port,ch) 必须映射为 port*16+ch；port>=16 折叠到 15 块"
    );
}

/// #102 ①：单端口恒等映射（端口被忽略，零行为变化基线）。
#[test]
fn dispatch_event_single_port_is_identity() {
    let config = AudioRenderConfig::default(); // midi_max_port == 0
    let mut recorder = RecordingSink::new(config.sample_rate);
    let mut conv = TickToTime::new(vec![(0, 120.0)], 480);
    let mut sink = VecSampleSink::new();
    {
        let mut processor = MidiEventProcessor::new(&config, &mut recorder, &mut conv, &mut sink);
        processor
            .dispatch_event(&note_on(5, 60), 7)
            .expect("单端口忽略端口");
    }
    assert_eq!(recorder.event_channels(), vec![5], "单端口映射必须恒等");
}

/// #102 ①：Bank Select 模态切换先于触发 CC（方案 B 顺序契约，经全链路）。
#[test]
fn dispatch_event_percussion_switch_precedes_trigger_cc() {
    let config = AudioRenderConfig {
        midi_max_port: 1,
        ..Default::default()
    };
    let mut recorder = RecordingSink::new(config.sample_rate);
    let mut conv = TickToTime::new(vec![(0, 120.0)], 480);
    let mut sink = VecSampleSink::new();
    {
        let mut processor = MidiEventProcessor::new(&config, &mut recorder, &mut conv, &mut sink);
        let cc = TrackEventKind::Midi {
            channel: u4::from(2),
            message: MidiMessage::Controller {
                controller: u7::from(0),
                value: u7::from(120), // GS Rhythm → 鼓
            },
        };
        processor
            .dispatch_event(&cc, 1)
            .expect("端口 1 ch2 CC0=120");
    }
    let global = 16 + 2;
    assert_eq!(recorder.events.len(), 2, "模态切换 + 转发 CC 恰两条");
    assert!(
        matches!(
            recorder.events.first(),
            Some(SynthEvent::Channel(ch, ChannelEvent::Config(
                ChannelConfigEvent::SetPercussionMode(true)
            ))) if *ch == global
        ),
        "必须先对全局通道 {global} 下发 SetPercussionMode(true)"
    );
    assert!(
        matches!(
            recorder.events.get(1),
            Some(SynthEvent::Channel(ch, ChannelEvent::Audio(
                ChannelAudioEvent::Control(ControlEvent::Raw(0, 120))
            ))) if *ch == global
        ),
        "随后才转发原始 CC"
    );
}

// ── REND-002 尾部收尾：NaN 旁路回归 ─────────────────────────────

/// 尾部批次必须净化非有限样本并计数。
///
/// 用**限幅器关闭**构造：限幅器开启时它自己也会净化输入，会掩盖尾部缺失
/// 净化的缺陷——那正是本回归要锁的场景（NaN 直写 WAV）。
#[test]
fn tail_batch_purifies_non_finite_without_limiter() {
    use crate::audio::stream::VecSampleSink;
    use crate::audio::tick_conv::TickToTime;
    use xsynth_core::channel_group::ChannelGroup;

    let config = AudioRenderConfig {
        apply_limiter: false,
        ..Default::default()
    };
    let mut group = ChannelGroup::new(config.build_group_config());
    let mut conv = TickToTime::new(vec![(0, 120.0)], 480);
    let mut sink = VecSampleSink::new();
    {
        let mut processor = MidiEventProcessor::new(&config, &mut group, &mut conv, &mut sink);
        let mut buffer = vec![f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 0.25];
        let silent = processor
            .write_tail_batch(&mut buffer)
            .expect("尾部批次应成功");

        assert!(
            buffer.iter().all(|s| s.is_finite()),
            "尾部批次必须净化非有限样本: {buffer:?}"
        );
        assert_eq!(buffer[..3], [0.0, 0.0, 0.0], "非有限样本应归零");
        assert!(
            (buffer[3] - 0.25).abs() < f32::EPSILON,
            "有限样本不得被改动"
        );
        assert_eq!(processor.non_finite_total(), 3, "计数必须覆盖尾部净化");
        assert!(!silent, "仍含 0.25 有效样本，不得判静音");
    }

    let samples = sink.into_samples();
    assert!(
        samples.iter().all(|s| s.is_finite()),
        "写入 sink 的样本必须全部有限（限幅器关闭时旧实现直写 NaN）"
    );
}

/// 全非有限批次净化后必须判静音。
///
/// 回归：`is_silent` 判据 `abs() < eps` 对 NaN 恒为 false，污染尾部会让
/// 收尾循环跑满 120 批（每批 1 秒）→ 120 秒垃圾。
#[test]
fn tail_batch_all_non_finite_becomes_silent() {
    use crate::audio::stream::VecSampleSink;
    use crate::audio::tick_conv::TickToTime;
    use xsynth_core::channel_group::ChannelGroup;

    let config = AudioRenderConfig {
        apply_limiter: false,
        ..Default::default()
    };
    let mut group = ChannelGroup::new(config.build_group_config());
    let mut conv = TickToTime::new(vec![(0, 120.0)], 480);
    let mut sink = VecSampleSink::new();
    {
        let mut processor = MidiEventProcessor::new(&config, &mut group, &mut conv, &mut sink);
        let mut buffer = vec![f32::NAN; 8];
        let silent = processor
            .write_tail_batch(&mut buffer)
            .expect("尾部批次应成功");

        assert!(silent, "全非有限样本净化后应为静音（收尾必须能提前退出）");
        assert_eq!(processor.non_finite_total(), 8);
        assert!(buffer.iter().all(|&s| s == 0.0), "净化后应全为零");
    }
    let _ = sink.into_samples();
}

// ── REND-007 S2：SysEx 指令派发 ───────────────────────────────────

use lumino_midi_model::sysex::{ModalityCommand, SysExEntry};

/// 构造一条 SysEx 条目（端口 0）；`command` 为 `None` 表示被解释器忽略。
fn sysex_entry(command: Option<ModalityCommand>) -> SysExEntry {
    SysExEntry {
        tick: 0,
        port: 0,
        command,
        ignore: None,
        raw: vec![0xF0, 0xF7],
    }
}

/// 取出事件序列中逐通道 `SystemReset` 的全局通道号。
fn system_reset_channels(events: &[SynthEvent]) -> Vec<u32> {
    events
        .iter()
        .filter_map(|event| match event {
            SynthEvent::Channel(ch, ChannelEvent::Audio(ChannelAudioEvent::SystemReset)) => {
                Some(*ch)
            }
            _ => None,
        })
        .collect()
}

/// 取出事件序列中的 `(全局通道, 模态值)`。
fn percussion_modes(events: &[SynthEvent]) -> Vec<(u32, bool)> {
    events
        .iter()
        .filter_map(|event| match event {
            SynthEvent::Channel(
                ch,
                ChannelEvent::Config(ChannelConfigEvent::SetPercussionMode(on)),
            ) => Some((*ch, *on)),
            _ => None,
        })
        .collect()
}

/// 端口 0 上指定通道的 `CC0=120`（GS Rhythm → 鼓）。
fn gs_rhythm_cc(channel: u8) -> TrackEventKind<'static> {
    TrackEventKind::Midi {
        channel: u4::from(channel),
        message: MidiMessage::Controller {
            controller: u7::from(0),
            value: u7::from(120),
        },
    }
}

#[test]
fn dispatch_sysex_reset_emits_system_reset_and_default_modality() {
    let config = AudioRenderConfig::default();
    let mut recorder = RecordingSink::new(config.sample_rate);
    let mut conv = TickToTime::new(vec![(0, 120.0)], 480);
    let mut sink = VecSampleSink::new();
    {
        let mut processor = MidiEventProcessor::new(&config, &mut recorder, &mut conv, &mut sink);
        processor
            .dispatch_sysex(&sysex_entry(Some(ModalityCommand::Reset { port: 0 })))
            .expect("复位派发");
    }
    let expected_resets: Vec<u32> = (0..16).collect();
    let expected_modes: Vec<(u32, bool)> = (0..16).map(|ch| (ch, ch == 9)).collect();

    assert_eq!(
        system_reset_channels(&recorder.events),
        expected_resets,
        "端口块应逐通道下发 SystemReset"
    );
    assert_eq!(
        percussion_modes(&recorder.events),
        expected_modes,
        "复位后必须显式重发默认模态（ch9 为鼓），不赌 fork 内部行为"
    );
}

#[test]
fn dispatch_sysex_set_percussion_emits_single_mode_event() {
    let config = AudioRenderConfig::default();
    let mut recorder = RecordingSink::new(config.sample_rate);
    let mut conv = TickToTime::new(vec![(0, 120.0)], 480);
    let mut sink = VecSampleSink::new();
    {
        let mut processor = MidiEventProcessor::new(&config, &mut recorder, &mut conv, &mut sink);
        let entry = sysex_entry(Some(ModalityCommand::SetPercussion {
            port: 0,
            channel: 3,
            on: true,
        }));
        processor.dispatch_sysex(&entry).expect("鼓通道重指派派发");
    }
    assert_eq!(
        percussion_modes(&recorder.events),
        vec![(3, true)],
        "只应下发一条目标通道的模态切换"
    );
}

#[test]
fn dispatch_sysex_ignored_entry_emits_nothing() {
    let config = AudioRenderConfig::default();
    let mut recorder = RecordingSink::new(config.sample_rate);
    let mut conv = TickToTime::new(vec![(0, 120.0)], 480);
    let mut sink = VecSampleSink::new();
    {
        let mut processor = MidiEventProcessor::new(&config, &mut recorder, &mut conv, &mut sink);
        processor
            .dispatch_sysex(&sysex_entry(None))
            .expect("被忽略的条目不应报错");
    }
    assert!(
        recorder.events.is_empty(),
        "被忽略的 SysEx 不得产生任何合成事件"
    );
}

#[test]
fn dispatch_sysex_reset_syncs_tracker_for_later_bank_select() {
    let config = AudioRenderConfig::default();
    let mut recorder = RecordingSink::new(config.sample_rate);
    let mut conv = TickToTime::new(vec![(0, 120.0)], 480);
    let mut sink = VecSampleSink::new();
    {
        let mut processor = MidiEventProcessor::new(&config, &mut recorder, &mut conv, &mut sink);
        processor
            .dispatch_event(&gs_rhythm_cc(0), 0)
            .expect("首次切鼓");
        processor
            .dispatch_sysex(&sysex_entry(Some(ModalityCommand::Reset { port: 0 })))
            .expect("复位");
        processor
            .dispatch_event(&gs_rhythm_cc(0), 0)
            .expect("复位后再次切鼓");
    }
    let ch0_modes: Vec<bool> = percussion_modes(&recorder.events)
        .into_iter()
        .filter(|(ch, _)| *ch == 0)
        .map(|(_, on)| on)
        .collect();

    assert_eq!(
        ch0_modes,
        vec![true, false, true],
        "复位必须同步 tracker：否则复位后的 Bank Select 会因旧状态漏切换"
    );
}

// ── REND-007 B3：导出链与实时链共享基准对拍 ──────────────────────

/// 端口 0 块复位的归一化期望：`(类型, 通道, 模态值)`，类型 0=模态、1=复位。
///
/// **与 midi-io 侧同名测试使用同一份期望**——两条链各自锚定同一基准，
/// 间接保证导出与实时的 SysEx 语义一致（跨 crate 对拍）。
fn expected_port_reset() -> Vec<(u8, u32, bool)> {
    (0_u32..16)
        .flat_map(|ch| [(1, ch, false), (0, ch, ch == 9)])
        .collect()
}

/// 归一化 SysEx 派发事件（滤掉非模态 / 复位事件）。
fn normalized_sysex_events(events: &[SynthEvent]) -> Vec<(u8, u32, bool)> {
    events
        .iter()
        .filter_map(|event| match event {
            SynthEvent::Channel(
                ch,
                ChannelEvent::Config(ChannelConfigEvent::SetPercussionMode(on)),
            ) => Some((0, *ch, *on)),
            SynthEvent::Channel(ch, ChannelEvent::Audio(ChannelAudioEvent::SystemReset)) => {
                Some((1, *ch, false))
            }
            _ => None,
        })
        .collect()
}

/// B3 导出侧：Reset@0 → 鼓通道 ch0@480 → Reset@960 的序列必须等于共享基准。
#[test]
fn sysex_chain_matches_shared_baseline() {
    let config = AudioRenderConfig::default();
    let mut recorder = RecordingSink::new(config.sample_rate);
    let mut conv = TickToTime::new(vec![(0, 120.0)], 480);
    let mut sink = VecSampleSink::new();
    {
        let mut processor = MidiEventProcessor::new(&config, &mut recorder, &mut conv, &mut sink);
        processor
            .dispatch_sysex(&sysex_entry(Some(ModalityCommand::Reset { port: 0 })))
            .expect("复位@0");
        processor
            .dispatch_sysex(&sysex_entry(Some(ModalityCommand::SetPercussion {
                port: 0,
                channel: 0,
                on: true,
            })))
            .expect("鼓通道@480");
        processor
            .dispatch_sysex(&sysex_entry(Some(ModalityCommand::Reset { port: 0 })))
            .expect("复位@960");
    }
    let mut expected = expected_port_reset();
    expected.push((0, 0, true));
    expected.extend(expected_port_reset());

    assert_eq!(
        normalized_sysex_events(&recorder.events),
        expected,
        "导出链 SysEx 序列必须与共享基准一致（与实时链同素材同期望）"
    );
}

/// `finalize` 收尾有界、输出全有限（限幅器开/关双例）。
///
/// 静音合成器首批即判静音：写出量应恰好 1 批。旧实现下若尾部受污染，
/// 会一路写到批次上限（120 批）。
#[test]
fn finalize_tail_is_bounded_and_finite() {
    use crate::audio::stream::VecSampleSink;
    use crate::audio::tick_conv::TickToTime;
    use xsynth_core::channel_group::ChannelGroup;

    for apply_limiter in [true, false] {
        let config = AudioRenderConfig {
            apply_limiter,
            ..Default::default()
        };
        let batch = config.sample_rate as usize * usize::from(config.channels.channel_count());
        let mut group = ChannelGroup::new(config.build_group_config());
        let mut conv = TickToTime::new(vec![(0, 120.0)], 480);
        let mut sink = VecSampleSink::new();
        {
            let mut processor = MidiEventProcessor::new(&config, &mut group, &mut conv, &mut sink);
            processor.finalize().expect("收尾应成功");
        }

        let samples = sink.into_samples();
        assert_eq!(
            samples.len(),
            batch,
            "静音尾部应只写 1 批（apply_limiter={apply_limiter}）"
        );
        assert!(
            samples.iter().all(|s| s.is_finite()),
            "收尾输出必须全有限（apply_limiter={apply_limiter}）"
        );
    }
}
