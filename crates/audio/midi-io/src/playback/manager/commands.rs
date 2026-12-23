//! 播放管理器命令处理
//!
//! 播放线程的命令枚举、命令分发与 MIDI 消息发送。
//!
//! 2026-08 拆分自 `manager.rs`：命令循环与 MIDI 输出逻辑独立成模块，
//! `manager.rs` 仅保留结构定义、线程生命周期与对外公共 API。

use std::sync::Arc;

use crate::PlaybackOutput;
use crate::playback::engine::{MidiMessage, MidiTrackEvent, PlaybackEngine};
use crate::playback::state::PlaybackState;
use crate::playback::{PlaybackAccessor, TempoChange};
use crossbeam_channel::Sender;
use parking_lot::Mutex;

use super::PlaybackFrame;

/// 播放线程命令
pub(crate) enum Command {
    SetMidiOutput(Box<dyn PlaybackOutput>),
    ClearMidiOutput,
    /// 同步清除：置空输出连接并回执（#127 重开 WinMM 端口前确认旧连接已释放）。
    ///
    /// 回执在 `midi_output` 被 drop 之后发送，发送失败（调用方已放弃等待）
    /// 不视为错误。
    ClearMidiOutputAck(std::sync::mpsc::Sender<()>),
    /// 命令队列屏障：不做任何状态变更，仅在所有先前命令执行后回执。
    ///
    /// 供 [`super::PlaybackManager::flush_commands`] 使用：FIFO 通道保序，回执即证明
    /// 此前投递的 Play/Pause/Stop/Seek 已生效，调用方可以安全读取状态。
    Barrier(std::sync::mpsc::Sender<()>),
    RebuildCurrentTrackQueue,
    SetDocument(Arc<lumino_midi_loader::MidiDocument>, u16),
    /// REND-002 修复：清零打击乐模态跟踪（仅「文档真正切换」发；编辑快照不发）
    ResetPercussionTracking,
    SetMidiEvents(Vec<MidiTrackEvent>),
    SetTempoChanges(Vec<TempoChange>),
    SetVelocityFilterThreshold(u8),
    /// 设置音轨静音/独奏状态（用于播放过滤：被静音或未被独奏的音轨不出声）
    SetTrackPlayStates(Vec<bool>, Vec<bool>),
    /// 设置某 MIDI 通道的音频域增益（线性，1.0 = 0 dB）
    SetChannelGain(u8, f32),
    /// 设置某 MIDI 通道的音频域声像（-1..1，0 = 居中）
    SetChannelPan(u8, f32),
    // 旧 SetCache/SetSkipTracksInCache 已移除（disk_cache future support）
    Play,
    Pause,
    Stop,
    Seek(f32),
    SetLooping(bool),
    SetLoopRange(f32, f32),
    ClearLoopRange,
    Quit,
}

/// 处理单个播放控制命令。
///
/// 从 `manager::PlaybackManager::new()` 的线程闭包中调用，按命令更新引擎状态和 MIDI 输出连接。
/// `frame_tx` / `last_frame` 用于在状态切换（Play/Pause/Stop）后主动推送一帧，
/// 保证 UI 能立即感知状态变化（无需等待下一播放循环迭代）。
pub(crate) fn handle_command(
    cmd: Command,
    engine: &mut PlaybackEngine,
    midi_output: &mut Option<Box<dyn PlaybackOutput>>,
    frame_tx: &Sender<PlaybackFrame>,
    last_frame: &Arc<Mutex<Option<PlaybackFrame>>>,
) {
    match cmd {
        Command::SetMidiOutput(output) => {
            // 从无输出模式挂回输出：引擎游标在无输出期间未推进，先重定位到
            // 当前 tick 并下发控制状态追齐消息，避免积压区间被一次性补发。
            let was_none = midi_output.is_none();
            *midi_output = Some(output);
            if was_none && engine.state() != PlaybackState::Stopped {
                engine.resync_output();
                let chase = engine.take_pending_chase();
                if !chase.is_empty() {
                    flush_midi_messages(&chase, midi_output);
                }
            }
        }
        Command::ClearMidiOutput => *midi_output = None,
        Command::ClearMidiOutputAck(ack) => {
            // 先 drop 旧连接，再回执——调用方（重初始化前释放）据此确认端口已可重开。
            *midi_output = None;
            let _ = ack.send(());
        }
        Command::Barrier(ack) => {
            // 屏障只回执，不触碰任何状态：FIFO 通道保证此前命令已全部执行完毕。
            let _ = ack.send(());
        }
        Command::RebuildCurrentTrackQueue => engine.rebuild_current_track_queue(),
        Command::SetDocument(doc, track) => engine.set_document(doc, track),
        Command::ResetPercussionTracking => engine.reset_percussion_tracking(),
        Command::SetMidiEvents(events) => engine.set_midi_events(events),
        Command::SetTempoChanges(changes) => {
            let mut playback_guard = engine.playback().lock();
            playback_guard.set_tempo_changes(changes);
        }
        Command::SetVelocityFilterThreshold(threshold) => {
            engine.set_velocity_filter_threshold(threshold);
        }
        Command::SetTrackPlayStates(muted, soloed) => {
            apply_track_play_states(engine, midi_output, muted, soloed);
        }
        Command::SetChannelGain(ch, gain) => {
            if let Some(out) = midi_output {
                let _ = out.set_channel_gain(ch, gain);
            }
        }
        Command::SetChannelPan(ch, pan) => {
            if let Some(out) = midi_output {
                let _ = out.set_channel_pan(ch, pan);
            }
        }
        Command::Play => sync_play(engine, midi_output, frame_tx, last_frame),
        Command::Pause => sync_pause(engine, midi_output, frame_tx, last_frame),
        Command::Stop => sync_stop(engine, midi_output, frame_tx, last_frame),
        Command::Seek(tick) => sync_seek(tick, engine, midi_output, frame_tx, last_frame),
        Command::SetLooping(looping) => engine.set_looping(looping),
        Command::SetLoopRange(start, end) => engine.set_loop_range(start, end),
        Command::ClearLoopRange => engine.clear_loop_range(),
        Command::Quit => {}
    }
}

/// 应用音轨静音/独奏状态，并在当前轨由发声转为静音时清理悬挂音符。
fn apply_track_play_states(
    engine: &mut PlaybackEngine,
    midi_output: &mut Option<Box<dyn PlaybackOutput>>,
    muted: Vec<bool>,
    soloed: Vec<bool>,
) {
    // PREF-006 A1：当前轨流式读取，静音/独奏在 `process_streaming_tracks`
    // 每次 update 实时过滤，无需重建队列。
    let was_current_playable = engine.track_should_play(engine.current_track as usize);
    engine.set_track_play_states(muted, soloed);
    let is_current_playable = engine.track_should_play(engine.current_track as usize);
    if was_current_playable && !is_current_playable {
        // 当前轨由"发声"转为"静音"：立即静音清理，避免悬挂音符。
        if engine.is_playing()
            && let Some(out) = midi_output
        {
            let _ = out.all_notes_off();
        }
    }
}

/// 开始播放：新的播放会话清零累计统计后推进引擎，并补推状态帧。
fn sync_play(
    engine: &mut PlaybackEngine,
    midi_output: &mut Option<Box<dyn PlaybackOutput>>,
    frame_tx: &Sender<PlaybackFrame>,
    last_frame: &Arc<Mutex<Option<PlaybackFrame>>>,
) {
    // 新的播放会话（从停止态开始）：清零累计统计（欠载/丢弃），
    // 使状态栏反映"本次播放"；暂停→恢复属同一会话，不清零。
    if engine.state() == PlaybackState::Stopped
        && let Some(out) = midi_output
    {
        let _ = out.reset_playback_stats();
    }
    engine.play();
    if let Some(out) = midi_output {
        // AUD-013：进入播放态（含暂停恢复）→ 渲染线程开始计欠载。
        let _ = out.set_playing(true);
    }
    push_state_frame(engine, frame_tx, last_frame, midi_output.as_deref());
}

/// 暂停播放：释放全部延音/音符后补推状态帧。
fn sync_pause(
    engine: &mut PlaybackEngine,
    midi_output: &mut Option<Box<dyn PlaybackOutput>>,
    frame_tx: &Sender<PlaybackFrame>,
    last_frame: &Arc<Mutex<Option<PlaybackFrame>>>,
) {
    engine.pause();
    if let Some(out) = midi_output {
        // REND-002：释放全部全局通道的延音（XSynth AllChannels），
        // 避免多端口下端口 >0 的踏板持音在暂停后残留。
        let _ = out.release_all_dampers();
        let _ = out.all_notes_off();
        // AUD-013：暂停期间空回调不计欠载（AUD-012 语义）。
        let _ = out.set_playing(false);
    }
    push_state_frame(engine, frame_tx, last_frame, midi_output.as_deref());
}

/// 停止播放：清理音符与控制器状态后补推状态帧。
fn sync_stop(
    engine: &mut PlaybackEngine,
    midi_output: &mut Option<Box<dyn PlaybackOutput>>,
    frame_tx: &Sender<PlaybackFrame>,
    last_frame: &Arc<Mutex<Option<PlaybackFrame>>>,
) {
    engine.stop();
    if let Some(out) = midi_output {
        let _ = out.all_notes_off();
        let _ = out.reset_control();
        // AUD-013：停止后不再计欠载。
        let _ = out.set_playing(false);
    }
    push_state_frame(engine, frame_tx, last_frame, midi_output.as_deref());
}

/// 跳转到指定 tick：按播放状态清理悬挂音符、追齐模态状态并补推状态帧。
fn sync_seek(
    tick: f32,
    engine: &mut PlaybackEngine,
    midi_output: &mut Option<Box<dyn PlaybackOutput>>,
    frame_tx: &Sender<PlaybackFrame>,
    last_frame: &Arc<Mutex<Option<PlaybackFrame>>>,
) {
    // 仅播放中的 seek 可能存在「已 NoteOn 未收到 NoteOff」的悬挂音符，
    // 需要静音清理；停止/暂停状态本就无声（Stop/Pause 路径已清理过），
    // 无条件发送会在拖拽 scrub 等高频 seek 场景向输出设备灌冗余消息。
    if engine.state() == PlaybackState::Playing
        && let Some(out) = midi_output
    {
        let _ = out.all_notes_off();
        let _ = out.reset_control();
    }
    engine.seek(tick);
    // seek 后模态状态追齐：把 seek 点之前的最后 CC/PC/PB/RPN 状态
    // 发给输出（含暂停中 seek），避免保留跳转前的旧值。
    let chase = engine.take_pending_chase();
    if !chase.is_empty() {
        flush_midi_messages(&chase, midi_output);
    }
    // 必须补推状态帧：暂停状态下 seek 后播放线程进入空闲分支不再周期推帧，
    // 若不主动推送，last_frame 停留旧 tick，UI 播放头不跳转。
    push_state_frame(engine, frame_tx, last_frame, midi_output.as_deref());
}

/// 主动推送一帧状态快照（用于 Play/Pause/Stop 等状态切换后）。
///
/// 状态切换后播放线程可能进入空闲分支（不再每 1ms 推帧），
/// 主动 try_send 一帧保证 UI 立即感知状态变化，绝不阻塞。
fn push_state_frame(
    engine: &PlaybackEngine,
    frame_tx: &Sender<PlaybackFrame>,
    last_frame: &Arc<Mutex<Option<PlaybackFrame>>>,
    midi_output: Option<&dyn PlaybackOutput>,
) {
    let bpm = engine.lock_playback().map_or(120.0, |p| p.current_bpm());
    let (channel_levels, master_level) = midi_output
        .map(|out| (out.get_channel_levels(), out.get_master_level()))
        .unwrap_or(([0.0; 16], 0.0));
    let frame = PlaybackFrame {
        tick: engine.current_tick(),
        state: engine.state(),
        bpm,
        channel_levels,
        master_level,
    };
    let _ = frame_tx.try_send(frame);
    *last_frame.lock() = Some(frame);
}

/// 将引擎输出的 MIDI 消息发送到 MIDI 输出设备。
pub(crate) fn flush_midi_messages(
    messages: &[MidiMessage],
    midi_output: &mut Option<Box<dyn PlaybackOutput>>,
) {
    let Some(out) = midi_output else { return };
    let msg_count = messages.len();

    for msg in messages {
        // REND-002：通道为合成层全局通道（u16），直接透传。
        match msg {
            MidiMessage::NoteOn {
                channel,
                key,
                velocity,
            } => {
                let _ = out.note_on(*channel, *key, *velocity);
            }
            MidiMessage::NoteOff { channel, key } => {
                let _ = out.note_off(*channel, *key, 0);
            }
            MidiMessage::ControlChange {
                channel,
                controller,
                value,
            } => {
                tracing::debug!(
                    "PlaybackManager: 发送 CC ch={} cc={} val={}",
                    channel,
                    controller,
                    value,
                );
                let _ = out.control_change(*channel, *controller, *value);
            }
            MidiMessage::ProgramChange { channel, program } => {
                let _ = out.program_change(*channel, *program);
            }
            MidiMessage::PitchBend { channel, value } => {
                let _ = out.pitch_bend(*channel, *value);
            }
            MidiMessage::ChannelPressure { channel, pressure } => {
                let _ = out.channel_pressure(*channel, *pressure);
            }
            MidiMessage::PolyPressure {
                channel,
                key,
                pressure,
            } => {
                let _ = out.poly_pressure(*channel, *key, *pressure);
            }
            MidiMessage::PercussionMode { channel, on } => {
                let _ = out.set_percussion_mode(*channel, *on);
            }
            MidiMessage::ChannelReset { channel } => {
                let _ = out.reset_channel(*channel);
            }
            MidiMessage::SysEx { port, bytes } => {
                let _ = out.send_sysex(*port, bytes);
            }
        }
    }
    if msg_count > 0 {
        tracing::trace!("PlaybackManager: sent {} MIDI events", msg_count);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::OutputConnection;
    use crate::playback::Playback;
    use crossbeam_channel::unbounded;

    /// 记录 `set_playing` 调用序列的 fake 输出（AUD-013 测试）。
    struct PlayingRecorder {
        calls: Arc<Mutex<Vec<bool>>>,
    }

    impl OutputConnection for PlayingRecorder {
        fn send_raw(&mut self, _data: [u8; 3]) -> Result<(), crate::Error> {
            Ok(())
        }

        fn close(self: Box<Self>) {}
    }

    impl PlaybackOutput for PlayingRecorder {
        fn set_playing(&mut self, playing: bool) -> Result<(), crate::Error> {
            self.calls.lock().push(playing);
            Ok(())
        }
    }

    /// 构造引擎 + fake 输出 + 状态帧通道的测试夹具。
    type Harness = (
        PlaybackEngine,
        Option<Box<dyn PlaybackOutput>>,
        Sender<PlaybackFrame>,
        Arc<Mutex<Option<PlaybackFrame>>>,
        Arc<Mutex<Vec<bool>>>,
    );

    fn harness() -> Harness {
        let engine = PlaybackEngine::new(Arc::new(Mutex::new(Playback::new(480))));
        let calls = Arc::new(Mutex::new(Vec::new()));
        let output: Option<Box<dyn PlaybackOutput>> = Some(Box::new(PlayingRecorder {
            calls: Arc::clone(&calls),
        }));
        let (frame_tx, _frame_rx) = unbounded();
        let last_frame = Arc::new(Mutex::new(None));
        (engine, output, frame_tx, last_frame, calls)
    }

    /// AUD-013：Play（含暂停恢复）→ 渲染线程进入播放态。
    #[test]
    fn sync_play_sets_playing_true() {
        let (mut engine, mut output, frame_tx, last_frame, calls) = harness();

        sync_play(&mut engine, &mut output, &frame_tx, &last_frame);

        assert_eq!(*calls.lock(), vec![true], "Play 必须下发 set_playing(true)");
    }

    /// AUD-013：Pause → 暂停期间空回调不计欠载（AUD-012 语义）。
    #[test]
    fn sync_pause_sets_playing_false() {
        let (mut engine, mut output, frame_tx, last_frame, calls) = harness();

        sync_pause(&mut engine, &mut output, &frame_tx, &last_frame);

        assert_eq!(
            *calls.lock(),
            vec![false],
            "Pause 必须下发 set_playing(false)"
        );
    }

    /// AUD-013：Stop → 停止后不再计欠载。
    #[test]
    fn sync_stop_sets_playing_false() {
        let (mut engine, mut output, frame_tx, last_frame, calls) = harness();

        sync_stop(&mut engine, &mut output, &frame_tx, &last_frame);

        assert_eq!(
            *calls.lock(),
            vec![false],
            "Stop 必须下发 set_playing(false)"
        );
    }

    /// AUD-013 验收：Seek（播放中 / 暂停中）不得误改 playing。
    #[test]
    fn sync_seek_does_not_touch_playing() {
        let (mut engine, mut output, frame_tx, last_frame, calls) = harness();

        sync_seek(480.0, &mut engine, &mut output, &frame_tx, &last_frame);

        assert!(
            calls.lock().is_empty(),
            "Seek 不得调用 set_playing（播放中 / 暂停中 Seek 都不得误改状态）"
        );
    }
}
