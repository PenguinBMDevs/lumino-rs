//! Realtime playback of a [`crate::GpuSynth`] through `cpal`.
//!
//! # Architecture
//!
//! The engine is owned by a background **render thread** that renders
//! continuously, paced by the block's realtime budget (90% of wall-clock
//! duration). MIDI events are sent through a channel and drained before
//! each block. Rendered blocks are pushed to the audio callback through a
//! bounded queue; when the render thread is ahead of the consumer by more
//! than 10% it sleeps, otherwise it keeps rendering — it **never drops a
//! block**. The audio callback runs on the OS audio thread and must never
//! block: it copies queued samples, recycles old buffers through the render
//! thread, and counts underruns. The stream-owner thread throttles their logs.
//!
//! # Sample-rate negotiation
//!
//! The engine renders at its configured sample rate (e.g. 64 kHz). Most
//! output devices do not run at 64 kHz, so the playback layer picks the
//! device's default configuration first and falls back to any supported
//! config whose sample rate matches the engine; if none matches, it
//! resamples the engine output to the device rate with a small linear
//! interpolator. Use [`AudioPlayback::device_sample_rates`] to list what
//! a device supports before constructing the engine.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::sync::mpsc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

/// 带墙钟时间戳的实时 MIDI 事件（发送端记录入队时刻）。
///
/// REND-016 #139 积压治理：渲染线程按「入队时刻」计算事件年龄，
/// `age > deadline` 的 **NoteOn** 会被丢弃（时间已追不回）；NoteOff /
/// 状态类事件永不丢（防挂音 / 上下文错乱）。
pub type StampedEvent = (u8, MidiEvent, Instant);

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

use super::resample::SincResampler;
use crate::GpuSynth;
use crate::SynthError;
use crate::midi::MidiEvent;

mod admission;
mod api;
mod config;
mod drain;
mod start;
mod stats;

pub(crate) use admission::AdmissionState;
pub use admission::EventSender;

/// Read-only view of the realtime playback statistics.
///
/// Mirrors the stats exposed by XSynth's `BufferedRenderer` so a status
/// line like "Voice Count / Buffer / Render time" can be printed while
/// playing.
///
/// All counters are lock-free (atomics + a fixed ring of `AtomicU64` slots):
/// the render thread must never block on a lock, so stats are published
/// with relaxed stores and readers take a best-effort snapshot.
#[derive(Clone)]
pub struct PlaybackStatsReader {
    samples: Arc<AtomicI64>,
    last_request_samples: Arc<AtomicI64>,
    last_samples_after_read: Arc<AtomicI64>,
    /// Ring of recent render-load percentages (0..n), stored as f64 bits in
    /// `AtomicU64`. `render_time_head` is the next slot to write.
    render_time: Arc<[AtomicU64; STATS_RING]>,
    render_time_head: Arc<AtomicU64>,
    render_size: Arc<AtomicU64>,
    /// 队列样本计数的换算基准（交错样本/秒 = 计数速率 × 声道数；
    /// 重采样时按设备率计数）。供 UI 把 `samples` 换算成时间（秒）。
    samples_per_second: u64,
    voice_count: Arc<AtomicU64>,
    underruns: Arc<AtomicU64>,
    /// 是否处于「播放中」：只有播放中的空回调才算欠载，空闲静音不计。
    ///
    /// DEBT/AUD-012：启动即开音频流（无需工程或播放），若把每次空回调都记成
    /// 欠载，日志会被每 500ms 一条假告警刷满，`underruns` 计数器也失去诊断价值。
    playing: Arc<AtomicBool>,
    /// REND-016 #139：因积压过期被丢弃的 NoteOn 数（正常素材应恒为 0）。
    dropped_note_ons: Arc<AtomicU64>,
    /// REND-016 #139：当前治理级别（0=Normal / 1=High / 2=Overload / 3=Emergency）。
    governor_level: Arc<AtomicU64>,
    /// REF-LGS-013：采样数据占用的 GPU 显存字节（`samples_chunks` 实际分配）。
    sample_gpu_bytes: Arc<AtomicU64>,
    /// REF-LGS-013：采样数据占用的 CPU 内存字节（原生样本 + 重采样缓存）。
    sample_cpu_bytes: Arc<AtomicU64>,
    /// REF-DATA-001：其中重采样缓存占用的字节（不含与原生共享 Arc 的同率条目）。
    sample_resample_bytes: Arc<AtomicU64>,
}

/// Number of recent render-load samples kept for the moving average.
///
/// 由 128 扩容到 1024——状态栏「短窗平均」按 3 秒换算样本数
/// （默认 512@64k → 375 样本；256@64k → 750），128 环只能覆盖约 1 秒。
/// 1024 环 = 8KB/实例，对单一 AudioPlayback 可忽略。
const STATS_RING: usize = 1024;

/// LGS 播放/渲染缓冲状态快照（无锁原子读取，供 UI 低频展示）。
///
/// 所有字段取自 [`PlaybackStatsReader`] 的一次 best-effort 采样；
/// 该结构只做展示，不参与任何控制决策。
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct GpuBufferStats {
    /// 队列中已渲染未消费的样本数（交错样本；可为负 = 渲染落后于消费）
    pub queue_samples: i64,
    /// 队列深度（毫秒；按 `samples_per_second` 换算，负值钳到 0）
    pub queue_ms: f64,
    /// 最近一块的渲染负载（0..≈1+；>1 表示该块超出了 90% 实时预算）
    pub render_load: f64,
    /// 短窗平均渲染负载（最近 k 块，k 由调用方按秒数换算；抑制块级抖动）
    pub average_render_load: f64,
    /// 活跃声部数
    pub voice_count: u64,
    /// 累计欠载次数（音频回调取不到样本写静音的次数；健康状态恒为 0 增长）
    pub underruns: u64,
    /// 当前防爆治理级别（0=Normal / 1=High / 2=Overload / 3=Emergency）
    pub governor_level: u64,
    /// 累计被丢弃的过期 NoteOn 数（正常素材应恒为 0）
    pub dropped_note_ons: u64,
    /// REF-LGS-013：采样数据占用的 GPU 显存字节（`samples_chunks` 实际分配）。
    pub sample_gpu_bytes: u64,
    /// REF-LGS-013：采样数据占用的 CPU 内存字节（原生样本 + 重采样缓存）。
    pub sample_cpu_bytes: u64,
    /// REF-DATA-001：其中重采样缓存占用的字节（同率别名不计）。
    pub sample_resample_bytes: u64,
}

/// 实时播放控制命令（REND-002 实时多端口）：不重开音频流的轻量操作。
#[derive(Debug, Clone, Copy)]
pub enum PlaybackControl {
    /// 清空合成状态（文档切换且端口布局未变）。
    ResetState,
    /// 释放全部通道的延音踏板（暂停清理）。
    ReleaseAllDampers,
    /// 清零累计统计（欠载 / 丢弃 NoteOn）。
    ///
    /// 每次从停止态开始播放时下发：状态栏显示"本次播放"的累计值，
    /// 而不是进程生命周期的累计值；暂停恢复属同一播放会话，不清零。
    ResetStats,
    /// 设置「播放中」状态（AUD-013）：欠载只在播放中统计。
    ///
    /// 实时 LGS 路径的 Play / Pause / Stop 经控制通道送达；渲染线程收到后写
    /// `PlaybackStatsReader::playing`（音频回调只读，无锁）。暂停 / 停止为空回调
    /// 不计欠载（AUD-012 语义）；Seek 不下发本命令。
    SetPlaying(bool),
}

/// A running realtime playback session.
///
/// # Example
///
/// ```no_run
/// use lumino_gpu_synth::{GpuSynth, SynthConfig};
/// use lumino_gpu_synth::audio::playback::AudioPlayback;
///
/// let mut synth = GpuSynth::new(SynthConfig::default())?;
/// synth.load_soundfont("assets/test.sf2", 0, 0)?;
/// let mut playback = AudioPlayback::start(synth, None, true)?;
/// playback.note_on(0, 60, 100);
/// std::thread::sleep(std::time::Duration::from_millis(500));
/// playback.note_off(0, 60);
/// playback.stop();
/// # Ok::<(), lumino_gpu_synth::SynthError>(())
/// ```
pub struct AudioPlayback {
    stop_flag: Arc<AtomicBool>,
    stop_tx: Option<mpsc::Sender<()>>,
    event_tx: Option<mpsc::Sender<StampedEvent>>,
    /// REND-016 #139：发送端 NoteOn 准入限速状态（Governor 级别由渲染线程发布）。
    admission: Arc<AdmissionState>,
    stream_tx: Option<mpsc::Sender<Vec<crate::midi::TimedEvent>>>,
    /// 轻量控制命令发送器（REND-002 实时多端口：复位/踏板清理，不重开流）。
    ctrl_tx: Option<mpsc::Sender<PlaybackControl>>,
    thread: Option<JoinHandle<()>>,
    sample_rate: u32,
    engine_rate: u32,
    stats: PlaybackStatsReader,
    /// 持有「stream owner」线程的句柄。
    ///
    /// 与 xsynth-realtime 相同：cpal 0.15 的 `Stream` 在 Windows 上是 `!Send`
    /// （携带 `NotSendSyncAcrossAllPlatforms`），不能在 `Send` 结构上跨线程移动。
    /// 因此 `Stream` 在 stream owner 线程内部创建并存活，这里只持有其 `JoinHandle`
    /// （`Send + Sync`），从而让整个后端满足 `Api: Send + Sync`。
    _stream_owner: Option<JoinHandle<()>>,
}

impl Drop for AudioPlayback {
    fn drop(&mut self) {
        self.stop();
    }
}
