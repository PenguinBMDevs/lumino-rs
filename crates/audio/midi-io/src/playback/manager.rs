//! 播放管理器
//!
//! 负责协调播放引擎和MIDI输出

mod commands;
mod sync;

use crate::playback::engine::{MidiTrackEvent, PlaybackEngine};
use crate::playback::{Playback, PlaybackAccessor, PlaybackState, TempoChange};
use commands::Command;
use crossbeam_channel::{Receiver, Sender, bounded};
use parking_lot::Mutex;
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::Duration;

/// 播放回调帧：播放线程每帧通过无锁 channel 推送给 UI 的实时播放快照。
///
/// 设计要点（无阻塞音频实时播放回调）：
/// - 由播放线程在 `update()` 后构造，通过 `try_send` 非阻塞投递，**绝不阻塞播放线程**。
/// - UI 线程每帧 `try_recv()` 非阻塞拉取最新帧，**彻底不再 `lock(playback)`**，
///   消除 UI 帧渲染与播放线程对 `Playback` 锁的争用（原 `current_tick()` 每帧抢锁导致卡顿）。
/// - channel 容量有限（环形缓冲），满则丢弃最旧帧，保证 UI 始终拿到最新进度。
#[derive(Debug, Clone, Copy)]
pub struct PlaybackFrame {
    /// 当前播放位置（tick）
    pub tick: f32,
    /// 当前播放状态
    pub state: PlaybackState,
    /// 当前 BPM（随 tempo 变化实时更新）
    pub bpm: f64,
    /// 各 MIDI 通道实时响度峰值（振幅 0..≈1），索引 = 通道号 0..16。
    /// 由播放线程每帧从输出连接读取，供混音台电平表渲染真实演奏响度。
    pub channel_levels: [f32; 16],
    /// 主输出实时响度峰值（振幅 0..≈1）。
    pub master_level: f32,
}

/// 播放回调类型：在播放线程中调用，参数为实时播放帧快照。
///
/// 回调体在播放线程执行，必须**轻量且非阻塞**（仅做数据拷贝/发 channel），
/// 严禁执行 UI 渲染、文件 I/O 或任何可能长时间运行的操作。
pub type PlaybackCallback = Box<dyn FnMut(PlaybackFrame) + Send>;

/// 播放管理器
pub struct PlaybackManager {
    /// 命令发送者
    sender: mpsc::Sender<Command>,
    /// 播放器引用（共享）
    playback: Arc<Mutex<Playback>>,
    /// 播放回调帧接收端（UI 线程持有，非阻塞 try_recv）
    frame_rx: Receiver<PlaybackFrame>,
    /// 最新播放帧缓存（播放线程每帧写，UI 非阻塞读，零消费冲突）
    last_frame: Arc<Mutex<Option<PlaybackFrame>>>,
    /// 用户注册的播放回调（在播放线程中调用，必须轻量非阻塞）
    callback: Arc<Mutex<Option<PlaybackCallback>>>,
    /// 线程句柄
    thread_handle: Option<thread::JoinHandle<()>>,
}

impl PlaybackManager {
    /// 创建新的播放管理器
    pub fn new(division: u16) -> Self {
        let playback = Arc::new(Mutex::new(Playback::new(division)));
        let engine = PlaybackEngine::new(Arc::clone(&playback));

        let (sender, receiver) = mpsc::channel::<Command>();

        // 播放回调帧 channel：容量 8 的环形缓冲，满则丢最旧帧。
        // 播放线程 try_send 非阻塞投递，UI 线程 try_recv 非阻塞拉取。
        let (frame_tx, frame_rx) = bounded::<PlaybackFrame>(8);
        let last_frame = Arc::new(Mutex::new(None::<PlaybackFrame>));
        let callback = Arc::new(Mutex::new(None::<PlaybackCallback>));

        #[cfg(feature = "tracy")]
        {
            // 提前启动 Tracy 客户端，保证播放线程 zone 不依赖合成器初始化时序。
            let _ = tracy_client::Client::start();
        }

        let thread_handle = thread::spawn({
            let frame_tx = frame_tx;
            let last_frame = Arc::clone(&last_frame);
            let callback = Arc::clone(&callback);
            move || run_playback_thread(receiver, engine, frame_tx, last_frame, callback)
        });

        Self {
            sender,
            playback,
            frame_rx,
            last_frame,
            callback,
            thread_handle: Some(thread_handle),
        }
    }
}

/// 播放线程主循环：处理命令、驱动引擎更新并向 UI 推送播放帧。
///
/// 由 [`PlaybackManager::new`] 在独立线程中调用，生命周期与播放线程一致。
fn run_playback_thread(
    receiver: mpsc::Receiver<Command>,
    engine: PlaybackEngine,
    frame_tx: Sender<PlaybackFrame>,
    last_frame: Arc<Mutex<Option<PlaybackFrame>>>,
    callback: Arc<Mutex<Option<PlaybackCallback>>>,
) {
    let mut engine = engine;
    let mut midi_output: Option<Box<dyn crate::PlaybackOutput>> = None;

    loop {
        // 处理所有挂起的命令
        crate::profiling::tracy_zone!("playback_cmds", {
            while let Ok(cmd) = receiver.try_recv() {
                if matches!(cmd, Command::Quit) {
                    return;
                }
                commands::handle_command(
                    cmd,
                    &mut engine,
                    &mut midi_output,
                    &frame_tx,
                    &last_frame,
                );
            }
        });

        // 仅在播放/暂停（仍需要定时推进）时启用高精度 1ms 定时循环；
        // 空闲时阻塞等待命令，避免空转烧满一个核。
        if engine.is_playing() {
            let output_disabled = midi_output.is_none();
            if output_disabled {
                // 无输出模式（None / 输出尚未就绪）：不生成 MIDI 消息，只推进时钟、
                // 循环回绕与自动停止；避免为不可达的输出构建数十万条消息。
                crate::profiling::tracy_zone!("playback_clock_only", {
                    engine.update_clock_only();
                });
            } else {
                // 更新引擎并发送 MIDI 消息
                let messages =
                    crate::profiling::tracy_zone!("playback_update", { engine.update() });
                crate::profiling::tracy_zone!("playback_flush", {
                    commands::flush_midi_messages(messages, &mut midi_output);
                });
            }

            // 无阻塞播放回调：构造帧快照并 try_send 到 UI channel，
            // 同时触发用户注册的回调（轻量非阻塞）。
            // 满则丢最旧帧，保证 UI 始终拿到最新进度，绝不阻塞播放线程。
            crate::profiling::tracy_zone!("playback_frame", {
                let bpm = engine.lock_playback().map_or(120.0, |p| p.current_bpm());
                // 实时响度峰值：从输出连接读取（XSynth 实现为真实演奏响度）；
                // 非合成类输出返回全零。无输出连接时同样为零。
                let (channel_levels, master_level) = midi_output
                    .as_ref()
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
                if let Some(cb) = callback.lock().as_mut() {
                    cb(frame);
                }
            });

            if output_disabled {
                // 无输出模式不需要 1ms 调度精度：普通短睡即可，避免无谓自旋 CPU。
                thread::sleep(Duration::from_millis(4));
            } else {
                // 高精度定时等待：sleep 大部分时间，最后自旋等待精确唤醒。
                // Windows 默认定时器分辨率为 15.6ms，纯 sleep(1ms) 实际睡 15.6ms，
                // 导致事件突发（15ms 的音符被一次性发送）。
                // 混合策略：sleep(700μs) + spin(300μs) 实现接近 1ms 的精度。
                let target = std::time::Instant::now() + Duration::from_millis(1);
                thread::sleep(Duration::from_micros(700));
                while std::time::Instant::now() < target {
                    std::hint::spin_loop();
                }
            }
        } else {
            // 空闲分支：阻塞等待命令（50ms 超时兜底，处理 Seek/Pause 后残留引擎状态）
            match receiver.recv_timeout(Duration::from_millis(50)) {
                Ok(cmd) => {
                    if matches!(cmd, Command::Quit) {
                        return;
                    }
                    commands::handle_command(
                        cmd,
                        &mut engine,
                        &mut midi_output,
                        &frame_tx,
                        &last_frame,
                    );
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    // 空闲心跳：清空可能残留的 MIDI 状态（如暂停后的 all_notes_off 已在命令中处理）
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
            }
        }
    }
}

impl Drop for PlaybackManager {
    fn drop(&mut self) {
        let _ = self.sender.send(Command::Quit);
        if let Some(handle) = self.thread_handle.take() {
            let _ = handle.join();
        }
    }
}

impl PlaybackAccessor for PlaybackManager {
    fn playback(&self) -> &Arc<Mutex<Playback>> {
        &self.playback
    }
}

impl PlaybackManager {
    /// 设置 MIDI 输出连接（含播放能力扩展）
    pub fn set_midi_output(&mut self, output: Box<dyn crate::PlaybackOutput>) {
        let _ = self.sender.send(Command::SetMidiOutput(output));
    }

    /// 移除MIDI输出
    pub fn clear_midi_output(&mut self) {
        let _ = self.sender.send(Command::ClearMidiOutput);
    }

    /// 同步清除 MIDI 输出：等待播放线程处理完命令（旧连接已真正释放）后才返回。
    ///
    /// #127：WinMM 在同一进程内不允许对同一端口建立第二个连接，重新初始化
    /// 主输出前必须确认播放引擎持有的旧连接已 drop；异步 [`clear_midi_output`]
    /// 只投递命令，存在「命令尚未处理就重开端口」的竞争窗口。
    /// 返回 `false` 表示播放线程已停止或超时未确认（无法保证已释放）。
    ///
    /// [`clear_midi_output`]: Self::clear_midi_output
    pub fn clear_midi_output_sync(&mut self) -> bool {
        let (ack_tx, ack_rx) = mpsc::channel();
        if self
            .sender
            .send(Command::ClearMidiOutputAck(ack_tx))
            .is_err()
        {
            return false;
        }
        ack_rx.recv_timeout(Duration::from_millis(500)).is_ok()
    }

    /// 从当前 MIDI 文档重建当前音轨播放队列（当前轨与其他轨一致从 document 流式读取，
    /// 不再经 Vec<`NoteEvent`> 中转，避免每次编辑后全量克隆当前轨音符的 CPU 阻塞）
    pub fn rebuild_current_track_queue(&mut self) {
        let _ = self.sender.send(Command::RebuildCurrentTrackQueue);
    }

    /// 设置 MIDI 文档引用（其他音轨从此流式读取）
    pub fn set_document(&mut self, doc: Arc<lumino_midi_loader::MidiDocument>, current_track: u16) {
        let _ = self.sender.send(Command::SetDocument(doc, current_track));
    }

    /// REND-002 修复：清零打击乐模态跟踪。
    ///
    /// 只在**文档真正切换**时调用（与 `set_document` 分离）：`set_document` 同时
    /// 服务编辑快照更新，那条路径必须保留运行时模态状态，否则每次编辑都会把
    /// 运行时 Bank Select 推导出的打击乐模态清掉。
    pub fn reset_percussion_tracking(&mut self) {
        let _ = self.sender.send(Command::ResetPercussionTracking);
    }

    // 旧 set_cache/set_skip_tracks_in_cache 已移除（disk_cache future support）

    /// 设置非音符MIDI事件列表
    pub fn set_midi_events(&mut self, events: Vec<MidiTrackEvent>) {
        let _ = self.sender.send(Command::SetMidiEvents(events));
    }

    /// 设置速度变化
    pub fn set_tempo_changes(&mut self, changes: Vec<TempoChange>) {
        let _ = self.sender.send(Command::SetTempoChanges(changes));
    }

    /// 设置力度过滤阈值（语义过滤，非性能节流）
    pub fn set_velocity_filter_threshold(&mut self, threshold: u8) {
        let _ = self
            .sender
            .send(Command::SetVelocityFilterThreshold(threshold));
    }

    /// 设置音轨静音/独奏状态（用于播放过滤）
    ///
    /// `muted` / `soloed` 按 document 音轨索引对齐：索引 `i` 为 `true`
    /// 表示该音轨被静音 / 被独奏。引擎据此在播放时过滤事件——
    /// 任一音轨独奏时仅独奏音轨发声，否则所有未静音音轨发声。
    pub fn set_track_play_states(&mut self, muted: Vec<bool>, soloed: Vec<bool>) {
        let _ = self.sender.send(Command::SetTrackPlayStates(muted, soloed));
    }

    /// 设置某 MIDI 通道的音频域增益（线性，1.0 = 0 dB；负数按 0 处理）。
    ///
    /// 经播放线程命令投递到输出连接（XSynth 实现为合成管线末端增益），
    /// 与 MIDI CC7 解耦。非 xsynth 输出（纯 MIDI 设备）默认无操作。
    pub fn set_channel_gain(&mut self, channel: u8, gain: f32) {
        let _ = self.sender.send(Command::SetChannelGain(channel, gain));
    }

    /// 设置某 MIDI 通道的音频域声像（-1..1，0 = 居中）。
    pub fn set_channel_pan(&mut self, channel: u8, pan: f32) {
        let _ = self.sender.send(Command::SetChannelPan(channel, pan));
    }

    /// 更新速度变化（别名方法）
    pub fn update_tempo_changes(&mut self, changes: Vec<TempoChange>) {
        self.set_tempo_changes(changes);
    }

    /// 播放
    pub fn play(&mut self) {
        let _ = self.sender.send(Command::Play);
    }

    /// 暂停
    pub fn pause(&mut self) {
        let _ = self.sender.send(Command::Pause);
    }

    /// 停止
    pub fn stop(&mut self) {
        let _ = self.sender.send(Command::Stop);
    }

    /// 跳转
    pub fn seek(&mut self, tick: f32) {
        let _ = self.sender.send(Command::Seek(tick));
    }

    /// 获取播放状态
    pub fn state(&self) -> PlaybackState {
        self.lock_playback()
            .map_or(PlaybackState::Stopped, |playback| playback.state())
    }

    /// 获取当前tick
    pub fn current_tick(&self) -> f32 {
        self.lock_playback()
            .map_or(0.0, |playback| playback.current_tick())
    }

    /// 获取当前BPM
    pub fn current_bpm(&self) -> f64 {
        self.lock_playback()
            .map_or(120.0, |playback| playback.current_bpm())
    }

    /// 注册播放回调（无阻塞音频实时播放回调）
    ///
    /// 回调在播放线程中调用，参数为实时播放帧快照（`PlaybackFrame`）。
    /// 回调体必须**轻量且非阻塞**（仅做数据拷贝/发 channel），
    /// 严禁执行 UI 渲染、文件 I/O 或任何可能长时间运行的操作。
    ///
    /// 重复调用会替换之前的回调。传入 `None` 清除回调。
    pub fn set_playback_callback(&mut self, callback: Option<PlaybackCallback>) {
        *self.callback.lock() = callback;
    }

    /// 非阻塞拉取最新播放帧（UI 线程调用）
    ///
    /// 通过无锁 channel `try_recv` 获取播放线程推送的最新 `PlaybackFrame`，
    /// **绝不阻塞 UI 线程**。channel 为环形缓冲，返回的是最近一次推送的帧
    /// （丢弃中间帧），保证 UI 始终拿到最新进度。
    ///
    /// 返回 `None` 表示当前无新帧（播放线程未运行或尚未产生帧）。
    pub fn try_recv_frame(&self) -> Option<PlaybackFrame> {
        self.frame_rx.try_recv().ok()
    }

    /// 非阻塞读取最新播放帧快照（UI 线程调用，不消费）
    ///
    /// 从 `last_frame` 缓存读取，与 `try_recv_frame` 互不干扰（后者消费 channel，
    /// 前者只读缓存）。用于 `is_playing()` 等需要反复查询状态、不希望吞掉帧的场景。
    /// **绝不阻塞 UI 线程**，零锁争用（parking_lot 读锁极轻）。
    pub fn last_frame(&self) -> Option<PlaybackFrame> {
        *self.last_frame.lock()
    }

    /// 设置循环
    pub fn set_looping(&mut self, looping: bool) {
        let _ = self.sender.send(Command::SetLooping(looping));
    }

    /// 设置循环范围
    pub fn set_loop_range(&mut self, start: f32, end: f32) {
        let _ = self.sender.send(Command::SetLoopRange(start, end));
    }

    /// 清除循环范围
    pub fn clear_loop_range(&mut self) {
        let _ = self.sender.send(Command::ClearLoopRange);
    }
}
