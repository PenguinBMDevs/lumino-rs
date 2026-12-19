//! 播放器模块单元测试

use crate::playback::PlaybackState;
use crate::playback::core::Playback;
use crate::playback::tempo::{TempoChange, bpm_from_tempo, tempo_from_bpm};
use crate::playback::timeline::Timeline;

#[test]
fn test_tempo_conversion() {
    let bpm = 120.0;
    let tempo = tempo_from_bpm(bpm);
    assert_eq!(tempo, 500_000);
    assert_eq!(bpm_from_tempo(tempo), bpm);
}

#[test]
fn test_timeline_single_tempo() {
    let timeline = Timeline::new(480);
    // 默认120 BPM = 500000 微秒/拍
    // 480 ticks = 1拍 = 500000微秒
    let microseconds = timeline.tick_to_microseconds(480.0);
    assert_eq!(microseconds, 500_000);

    let tick = timeline.microseconds_to_tick(500_000);
    assert!((tick - 480.0).abs() < 0.1);
}

#[test]
fn test_timeline_tempo_changes() {
    let mut timeline = Timeline::new(480);
    timeline.set_tempo_changes(vec![
        TempoChange::from_bpm(0.0, 120.0),   // 0-480: 120 BPM
        TempoChange::from_bpm(480.0, 240.0), // 480+: 240 BPM
    ]);

    // 前480 ticks: 120 BPM = 500000微秒
    assert_eq!(timeline.tick_to_microseconds(480.0), 500_000);

    // 480-960: 240 BPM = 250000微秒
    // 总共: 500000 + 250000 = 750000
    assert_eq!(timeline.tick_to_microseconds(960.0), 750_000);
}

/// 验证多段 tempo 下 `tick_to_microseconds` / `microseconds_to_tick` 互逆，
/// 且 `microseconds_to_tick` 在大 target 下仍然精确——这是修复"播放越久越慢"的回归保护。
#[test]
fn test_timeline_multi_segment_round_trip() {
    let mut timeline = Timeline::new(480);
    timeline.set_tempo_changes(vec![
        TempoChange::from_bpm(0.0, 120.0),   // 段0: 0..480
        TempoChange::from_bpm(480.0, 240.0), // 段1: 480..960
        TempoChange::from_bpm(960.0, 60.0),  // 段2: 960..+∞
    ]);

    // 段边界：480→500000µs, 960→750000µs
    assert_eq!(timeline.tick_to_microseconds(480.0), 500_000);
    assert_eq!(timeline.tick_to_microseconds(960.0), 750_000);

    // 段内任意点互逆（段0中部 tick=240 → 250000µs）
    assert_eq!(timeline.tick_to_microseconds(240.0), 250_000);
    assert!((timeline.microseconds_to_tick(250_000) - 240.0).abs() < 0.1);

    // 段1中部 tick=720 → 500000 + 250000/2 = 625000µs
    assert_eq!(timeline.tick_to_microseconds(720.0), 625_000);
    assert!((timeline.microseconds_to_tick(625_000) - 720.0).abs() < 0.1);

    // 段2（60 BPM = 1000000µs/拍）：tick=1440 → 750000 + 480/480*1000000 = 1750000µs
    assert_eq!(timeline.tick_to_microseconds(1440.0), 1_750_000);
    assert!((timeline.microseconds_to_tick(1_750_000) - 1440.0).abs() < 0.1);

    // 大 target（模拟播放很久后的查询）—— O(log N) 应保持精确
    let big_tick = 1_000_000.0_f32;
    let big_micros = timeline.tick_to_microseconds(big_tick);
    let back = timeline.microseconds_to_tick(big_micros);
    assert!(
        (back - big_tick).abs() < 1.0,
        "大 target 往返不一致: tick={big_tick} → micros={big_micros} → back={back}"
    );
}

#[test]
fn test_playback_state() {
    let mut playback = Playback::new(480);
    assert_eq!(playback.state(), PlaybackState::Stopped);

    playback.play();
    assert_eq!(playback.state(), PlaybackState::Playing);

    playback.pause();
    assert_eq!(playback.state(), PlaybackState::Paused);

    playback.stop();
    assert_eq!(playback.state(), PlaybackState::Stopped);
}

// ─── 独奏/静音过滤的端到端测试（经默认 MIDI 输出链路） ───
//
// 这些测试验证 `SetTrackPlayStates` 命令在播放线程中真实过滤事件，
// 即"默认调用（xsynth 等）输出"只收到应发声音轨的音符。
// 使用一个计数型 `OutputConnection` 作为默认输出后端，统计到达的 NoteOn 数量。

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::OutputConnection;
use crate::playback::PlaybackManager;
use lumino_midi_loader::{MidiDocument, NoteEvent as DocNoteEvent, TrackManager};

/// 有界轮询：反复执行 `step`，直到返回 true 或超时。
///
/// 1ms 是轮询节拍，不是固定等待；调用方必须在 false 时用带上下文的断言失败。
fn wait_until(timeout: Duration, mut step: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        if step() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// 计数型 MIDI 输出：统计到达的 NoteOn / NoteOff 数量（用于验证过滤）。
struct CountingOutput {
    counts: Arc<Mutex<(u32, u32)>>,
}

impl OutputConnection for CountingOutput {
    fn send_raw(&mut self, data: [u8; 3]) -> Result<(), crate::Error> {
        match data[0] & 0xF0 {
            0x90 => self.counts.lock().expect("计数锁未中毒").0 += 1,
            0x80 => self.counts.lock().expect("计数锁未中毒").1 += 1,
            _ => {}
        }
        Ok(())
    }
    fn close(self: Box<Self>) {}
}

/// REND-002：显式加入播放能力扩展（测试用默认实现）。
impl crate::PlaybackOutput for CountingOutput {}

/// 构造两轨文档：track 0 为空（作为当前轨），track 1 含 3 个音符（tick 0/3/6）。
fn two_track_doc() -> Arc<MidiDocument> {
    Arc::new(MidiDocument {
        notes: vec![
            lumino_midi_loader::ChunkedList::new(),
            lumino_midi_loader::ChunkedList::from_sorted(vec![
                DocNoteEvent::new(0, 5, 60, 100, 0),
                DocNoteEvent::new(3, 8, 64, 100, 0),
                DocNoteEvent::new(6, 10, 67, 100, 0),
            ]),
        ],
        tempo_changes: vec![(0, 120.0)],
        time_signatures: vec![(0, 4, 4)],
        key_signatures: vec![(0, 0, false)],
        control_events: lumino_midi_loader::ChunkedList::new(),
        lyrics: vec![],
        markers: vec![],
        text_events: vec![],
        sys_ex: vec![],
        track_names: vec![None, None],
        total_ticks: 10,
        track_count: 2,
        tracks: TrackManager::new(2),
        division: 480,
        track_ports: vec![],
        track_max_end_ticks: vec![],
    })
}

#[test]
fn test_manager_solo_filters_default_output() {
    let counts = Arc::new(Mutex::new((0u32, 0u32)));
    let mut manager = PlaybackManager::new(480);
    manager.set_document(two_track_doc(), 0);
    // 独奏当前空轨（track 0）→ 其他轨（track 1）不应发声
    manager.set_track_play_states(vec![false, false], vec![true, false]);
    manager.set_midi_output(Box::new(CountingOutput {
        counts: Arc::clone(&counts),
    }));
    manager.play();
    // 负向断言必须先证明播放线程真的跑起来了，否则"没有音符"可能只是还没开始播。
    assert!(manager.flush_commands(), "播放命令应收到回执");
    assert!(
        wait_until(Duration::from_secs(2), || manager.current_tick() > 50.0),
        "播放线程应在 2 秒内把 current_tick 推进到 50 以上（实际 {}）",
        manager.current_tick()
    );
    let (note_on, _note_off) = *counts.lock().expect("计数锁未中毒");
    assert_eq!(note_on, 0, "独奏未包含的音轨不应经默认输出发声");
    manager.stop();
}

#[test]
fn test_manager_mute_filters_default_output() {
    let counts = Arc::new(Mutex::new((0u32, 0u32)));
    let mut manager = PlaybackManager::new(480);
    manager.set_document(two_track_doc(), 0);
    // 静音 track 1（无独奏）→ track 1 不应发声
    manager.set_track_play_states(vec![false, true], vec![false, false]);
    manager.set_midi_output(Box::new(CountingOutput {
        counts: Arc::clone(&counts),
    }));
    manager.play();
    // 负向断言必须先证明播放线程真的跑起来了，否则"没有音符"可能只是还没开始播。
    assert!(manager.flush_commands(), "播放命令应收到回执");
    assert!(
        wait_until(Duration::from_secs(2), || manager.current_tick() > 50.0),
        "播放线程应在 2 秒内把 current_tick 推进到 50 以上（实际 {}）",
        manager.current_tick()
    );
    let (note_on, _note_off) = *counts.lock().expect("计数锁未中毒");
    assert_eq!(note_on, 0, "被静音的音轨不应经默认输出发声");
    manager.stop();
}

#[test]
fn test_manager_no_filter_plays_default_output() {
    let counts = Arc::new(Mutex::new((0u32, 0u32)));
    let mut manager = PlaybackManager::new(480);
    manager.set_document(two_track_doc(), 0);
    // 无独奏、无静音 → track 1 应正常发声
    manager.set_track_play_states(vec![false, false], vec![false, false]);
    manager.set_midi_output(Box::new(CountingOutput {
        counts: Arc::clone(&counts),
    }));
    manager.play();
    // 等待引擎真正发出音符，而不是靠固定 sleep 赌播放线程已被调度。
    assert!(manager.flush_commands(), "播放命令应收到回执");
    assert!(
        wait_until(Duration::from_secs(2), || {
            counts.lock().expect("计数锁未中毒").0 > 0
        }),
        "2 秒内默认输出应收到 note_on（实际 {}）",
        counts.lock().expect("计数锁未中毒").0
    );
    let (note_on, _note_off) = *counts.lock().expect("计数锁未中毒");
    assert!(
        note_on > 0,
        "无独奏/静音时默认输出应收到其他轨音符，实际 note_on={}",
        note_on
    );
    manager.stop();
}

/// #127：`clear_midi_output_sync` 返回时，旧连接必须已被播放线程真正释放。
///
/// 用 Drop 探针验证：异步 `clear_midi_output` 只投递命令，无法保证返回时
/// 端口已释放；同步版本必须以回执确认 drop 完成（重开 WinMM 端口的前置条件）。
#[test]
fn test_manager_clear_midi_output_sync_waits_for_release() {
    use std::sync::atomic::{AtomicBool, Ordering};

    struct DropProbeOutput {
        dropped: Arc<AtomicBool>,
    }
    impl Drop for DropProbeOutput {
        fn drop(&mut self) {
            self.dropped.store(true, Ordering::SeqCst);
        }
    }
    impl OutputConnection for DropProbeOutput {
        fn send_raw(&mut self, _data: [u8; 3]) -> Result<(), crate::Error> {
            Ok(())
        }
        fn close(self: Box<Self>) {}
    }
    impl crate::PlaybackOutput for DropProbeOutput {}

    let dropped = Arc::new(AtomicBool::new(false));
    let mut manager = PlaybackManager::new(480);
    manager.set_midi_output(Box::new(DropProbeOutput {
        dropped: Arc::clone(&dropped),
    }));
    // set_midi_output 异步投递：用命令屏障确认播放线程已安装连接后再清除。
    assert!(manager.flush_commands(), "安装输出应收到回执");
    assert!(!dropped.load(Ordering::SeqCst), "清除前不应释放");

    assert!(manager.clear_midi_output_sync(), "同步清除应收到回执");
    assert!(
        dropped.load(Ordering::SeqCst),
        "clear_midi_output_sync 返回后旧连接必须已释放"
    );
}

/// 播放会话清零时机：停止态起播清零一次；暂停→恢复不清零；停止后再起播再清。
///
/// 语义 = 「一个播放会话从停止态按下播放开始，直到停止」；计数（欠载/丢弃）
/// 由状态栏展示，下一次起播时归零重新计数。
#[test]
fn test_manager_resets_stats_on_fresh_play_only() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct ResetRecordingOutput {
        resets: Arc<AtomicUsize>,
    }
    impl OutputConnection for ResetRecordingOutput {
        fn send_raw(&mut self, _data: [u8; 3]) -> Result<(), crate::Error> {
            Ok(())
        }
        fn close(self: Box<Self>) {}
    }
    impl crate::PlaybackOutput for ResetRecordingOutput {
        fn reset_playback_stats(&mut self) -> Result<(), crate::Error> {
            self.resets.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
    }

    // 长文档：测试期间不会自然播完（默认两轨文档 10 tick ≈10ms 会立刻自动停止）。
    let mut doc = (*two_track_doc()).clone();
    doc.total_ticks = 480 * 600;

    let resets = Arc::new(AtomicUsize::new(0));
    let mut manager = PlaybackManager::new(480);
    manager.set_document(Arc::new(doc), 0);
    manager.set_midi_output(Box::new(ResetRecordingOutput {
        resets: Arc::clone(&resets),
    }));
    // set_midi_output 异步投递：用命令屏障确认播放线程已安装连接。
    assert!(manager.flush_commands(), "安装输出应收到回执");

    manager.play();
    // reset_playback_stats 由播放线程在起播处理时执行，屏障返回即代表已执行。
    assert!(manager.flush_commands(), "停止态起播应收到回执");
    assert_eq!(resets.load(Ordering::SeqCst), 1, "停止态起播应清零一次");

    manager.pause();
    assert!(manager.flush_commands(), "暂停应收到回执");
    manager.play();
    assert!(manager.flush_commands(), "暂停恢复起播应收到回执");
    assert_eq!(resets.load(Ordering::SeqCst), 1, "暂停恢复不应清零");

    manager.stop();
    assert!(manager.flush_commands(), "停止应收到回执");
    manager.play();
    assert!(manager.flush_commands(), "停止后起播应收到回执");
    assert_eq!(resets.load(Ordering::SeqCst), 2, "停止后再次起播应再清零");
    manager.stop();
}

/// 回归：命令处理被输出阻塞时，`flush_commands` 必须等到 Stop 真正生效才回执。
///
/// 背景：`Stop` 只是投递到命令队列，真正写入播放状态的是播放线程。旧测试用
/// 「轮询 50 次 × 1ms」等它生效，等于给播放线程一个 50ms 的墙钟预算——播放线程
/// 只要被输出调用拖住（阻塞式设备写入），预算就被击穿，误报「停止后仍为 Playing」。
///
/// 本用例用一次性阻塞输出稳定复现该延迟（确定性排序：先确认进入阻塞调用，
/// 再投递 Stop），要求屏障给出确定结果，而不是猜时长。
#[test]
fn test_manager_flush_commands_waits_out_blocked_output() {
    use std::sync::mpsc;
    use std::time::Instant;

    /// 首次 `send_raw` 通知测试并阻塞 200ms（仅一次），模拟设备写入卡顿。
    struct BlockingOutput {
        /// 进入阻塞调用时通知测试线程，保证「阻塞发生在 Stop 之前」的确定性排序。
        entered: Option<mpsc::Sender<()>>,
        blocked_once: bool,
    }
    impl OutputConnection for BlockingOutput {
        fn send_raw(&mut self, _data: [u8; 3]) -> Result<(), crate::Error> {
            if !self.blocked_once {
                self.blocked_once = true;
                if let Some(tx) = self.entered.take() {
                    let _ = tx.send(());
                }
                std::thread::sleep(Duration::from_millis(200));
            }
            Ok(())
        }
        fn close(self: Box<Self>) {}
    }
    impl crate::PlaybackOutput for BlockingOutput {}

    // 长文档：避免播到轨尾自动停止干扰断言。
    let mut doc = (*two_track_doc()).clone();
    doc.total_ticks = 480 * 600;

    let (entered_tx, entered_rx) = mpsc::channel();
    let mut manager = PlaybackManager::new(480);
    manager.set_document(Arc::new(doc), 0);
    manager.set_midi_output(Box::new(BlockingOutput {
        entered: Some(entered_tx),
        blocked_once: false,
    }));
    // 输出安装是异步命令：先冲刷，确保后续阻塞确实来自本连接。
    assert!(manager.flush_commands(), "安装输出应收到回执");

    manager.play();
    // 关键排序：确认播放线程已进入阻塞的 `send_raw`，此时再投递 Stop。
    entered_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("播放线程应进入输出的阻塞调用");

    let started = Instant::now();
    manager.stop();
    assert!(manager.flush_commands(), "屏障应在超时内收到回执");
    let waited = started.elapsed();
    assert_eq!(
        manager.state(),
        PlaybackState::Stopped,
        "屏障回执后引擎必须已停止"
    );
    assert!(
        waited >= Duration::from_millis(100),
        "屏障应等完剩余的阻塞时间（实际 {waited:?}）；过短说明阻塞场景未复现"
    );
}
