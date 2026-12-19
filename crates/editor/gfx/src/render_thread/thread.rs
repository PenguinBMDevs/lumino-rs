use std::sync::{
    Arc, Condvar, Mutex,
    atomic::{AtomicBool, AtomicU64, Ordering},
};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use super::commands::{ControlCommand, RenderCommand};
use super::params::RenderParams;
use super::render_loop::run_render_thread;
use super::render_loop::runner::context::{RenderContext, RenderThreadChannels};
use super::stats::RenderStats;
use crate::epoch::GpuEpoch;
use crate::gpu_resource_tracker::TrackedTexture;

mod blit;
mod onion_send;
#[cfg(test)]
mod tests;

/// 帧同步原语：渲染线程渲染完成 `frame_id` 对应帧后写入 `rendered_frame` 并 notify，
/// UI 线程在 present（copy 离屏纹理到 Surface）前 `wait_for_frame` 等待，
/// 避免拷到尚未被渲染线程处理的旧离屏帧（音符放置后不立即显示的竞态根因）。
type FrameSync = Arc<(Mutex<u64>, Condvar)>;

/// 洋葱皮通道的发送时钟：成功发送计数 + 「曾发送失败」标记。
///
/// UI 侧把 [`seq`](Self::seq) 快照写进 `OnionCullPlan::data_seq`；渲染线程按
/// 已消费消息计数比对，严格相等才启用 cull 区间裁剪。任何一次发送失败都会
/// 置 `unclean`（此时 UI 文档与 GPU 缓冲可能分叉，禁用裁剪）；下一次全量会话
/// 的 `BeginSession` 成功入队即清除（该会话会完整覆盖缓冲，数据重新对齐）。
#[derive(Default)]
pub(super) struct OnionMutationClock {
    seq: AtomicU64,
    unclean: AtomicBool,
}

impl OnionMutationClock {
    /// 一条消息/事件成功入队：序号 +1；全量会话开始则清除先前的失败标记。
    pub(super) fn mark_sent(&self, begins_session: bool) {
        self.seq.fetch_add(1, Ordering::SeqCst);
        if begins_session {
            self.unclean.store(false, Ordering::SeqCst);
        }
    }

    /// 发送失败（超时/断开）：标记文档与 GPU 可能分叉（禁用裁剪计划）。
    pub(super) fn mark_failed(&self) {
        self.unclean.store(true, Ordering::SeqCst);
    }

    /// 成功发送的消息/事件累计数。
    #[must_use]
    pub(super) fn seq(&self) -> u64 {
        self.seq.load(Ordering::SeqCst)
    }

    /// 是否存在未由新全量会话覆盖的发送失败。
    #[must_use]
    pub(super) fn is_unclean(&self) -> bool {
        self.unclean.load(Ordering::SeqCst)
    }
}

/// WGPU 渲染线程
///
/// 真正独立的渲染线程，管理所有 GPU 资源和渲染操作
pub struct WgpuRenderThread {
    /// 渲染统计
    pub stats: Arc<Mutex<RenderStats>>,
    /// 运行状态
    running: Arc<AtomicBool>,
    /// 渲染命令发送端
    command_sender: Option<std::sync::mpsc::Sender<RenderCommand>>,
    /// 音符事件发送端（UI 线程 → 渲染线程增量更新）
    ///
    /// 之前 bug：`enable_separate_render_thread()` 中 `let (_tx, rx) = channel()`
    /// `_tx` 立即 dropped 导致 `rx` 永远收到 Disconnected，`process_events()` 死信。
    /// 修复：sender 存储在此，通过 `send_note_event()` 暴露给 UI 线程。
    note_event_sender: Option<std::sync::mpsc::Sender<crate::NoteEvent>>,
    /// 洋葱皮流式上传发送端（UI 线程分块构建 → 渲染线程 streaming_append 到 GPU）
    ///
    /// 性能优化（6 亿音符 CPU 峰值 2026-08-05）：流式分块传输取代全量
    /// `Vec` 传输（旧方案 9.6 GB @ 6 亿音符）。
    ///
    /// 通道为有界 `bounded(3)` + [`ONION_SKIN_SEND_TIMEOUT`] 超时发送
    /// （REND-019 PR-A′，规范 §1.6 `send_timeout` 方案）：
    /// - 正常：满通道等待渲染线程消费（背压）——Begin/Chunk/Done 全会话
    ///   必然完整送达；
    /// - 渲染线程卡死（TDR 前窗口 / 驱动挂起）：等待上限后丢弃该消息并置
    ///   `onion_skin_degraded`，UI 侧节流强制全量重建补发。
    ///
    /// 禁止回退 `try_send`（立即丢弃）——多块会话必然残缺 → 整层不渲染，
    /// 见 [`send_with_timeout`] 的历史教训。
    onion_skin_streaming_sender: Option<crossbeam_channel::Sender<crate::OnionSkinStreamMsg>>,
    /// 线程句柄
    thread_handle: Option<JoinHandle<()>>,
    /// 离屏纹理的缓存视图（供 egui 外部纹理采样）。
    ///
    /// 与 `latest_texture` 同源：纹理代次变化（`Arc` 指针变化）时重建视图，
    /// 避免每帧 `create_view` 造成不必要的分配。
    latest_view: Mutex<Option<(usize, std::sync::Arc<wgpu::TextureView>)>>,

    /// 渲染完成的离屏纹理，供主线程读取
    pub latest_texture: Arc<Mutex<Option<Arc<TrackedTexture>>>>,
    /// 洋葱皮生成进度缓冲（渲染线程写入，UI 线程读取并转发到进度窗口）
    waterfall_progress: Arc<Mutex<Vec<(String, f32)>>>,
    /// 活体音符实例缓冲发布通道（渲染线程每帧写入 → UI 线程侧边瀑布流面板读取）
    ///
    /// 镜像 `latest_texture` 的发布模式：渲染线程每帧把洋葱皮 GPU 实例缓冲的
    /// 克隆句柄 + 实例数写入此处，UI 线程只读 storage 直接 bind，杜绝第二份拷贝。
    pub note_data_pub: Arc<Mutex<Option<(wgpu::Buffer, u32)>>>,
    /// 帧同步：递增分配的 frame_id 发送端 + 渲染完成信号（见 [`FrameSync`]）
    outgoing_frame: AtomicU64,
    /// 帧同步原语（渲染线程写 `rendered_frame` + notify，UI 线程 `wait_for_frame`）
    frame_sync: FrameSync,
    /// 渲染线程存活标志（REND-019 PR-A §1.6）：线程退出（含兜底捕获）即置
    /// false——发送侧快速失败，避免向已退出的线程投递消息。
    alive: Arc<AtomicBool>,
    /// 洋葱皮通道降级标志（REND-019 PR-A §1.6）：通道满导致消息丢弃时置位，
    /// UI 侧每帧取走并强制下一次全量重建补发（防段表残缺）。
    onion_skin_degraded: Arc<AtomicBool>,
    /// 洋葱皮数据变异时钟（发送计数 + 失败分叉标记）。
    onion_clock: OnionMutationClock,
    /// 本渲染线程所属 GPU 代次（REND-019 PR-B）：线程内全部渲染器 / 纹理 /
    /// 导出管线均在该代次下创建；跨代次即整体判废、重建线程（PR-C）。
    epoch: GpuEpoch,
}

/// 渲染线程退出守卫：Drop 即置 `alive = false`。
///
/// 覆盖正常返回与 `catch_unwind` 兜底两条路径；release（`panic = abort`）
/// 下进程终止由 profile 兜底。
struct AliveGuard(Arc<AtomicBool>);

impl Drop for AliveGuard {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

impl WgpuRenderThread {
    /// 创建并启动渲染线程
    ///
    /// 采用离屏纹理架构：
    /// WGPU 渲染线程在后台将所有内容渲染到离屏纹理中，然后主线程将该纹理复制到 Surface。
    ///
    /// # 参数
    /// - `epoch`: 渲染线程所属 GPU 代次（REND-019 PR-B；线程内资源登记基准）。
    /// - `note_event_sender`: 音符事件发送端，UI 线程通过它发送增量更新事件。
    ///   必须由调用方持有，不能立即 drop（否则通道死信）。
    /// - `note_events_rx`: 音符事件接收端，渲染线程通过 `process_events()` 消费。
    pub fn spawn(
        device: wgpu::Device,
        queue: wgpu::Queue,
        texture_format: wgpu::TextureFormat,
        epoch: GpuEpoch,
        note_event_sender: std::sync::mpsc::Sender<crate::NoteEvent>,
        note_events_rx: std::sync::mpsc::Receiver<crate::NoteEvent>,
    ) -> anyhow::Result<Self> {
        tracing::info!("WgpuRenderThread::spawn - Starting render thread with offscreen texture");

        let stats = Arc::new(Mutex::new(RenderStats::default()));
        let running = Arc::new(AtomicBool::new(true));
        let (command_sender, command_receiver) = std::sync::mpsc::channel::<RenderCommand>();
        let latest_texture: Arc<Mutex<Option<Arc<TrackedTexture>>>> = Arc::new(Mutex::new(None));
        let waterfall_progress: Arc<Mutex<Vec<(String, f32)>>> = Arc::new(Mutex::new(Vec::new()));
        // 帧同步原语：渲染线程渲染完成后写入 rendered_frame 并 notify
        let frame_sync: FrameSync = Arc::new((Mutex::new(0u64), Condvar::new()));
        // REND-019（PR-A）：渲染线程存活标志 + 洋葱皮降级标志
        let alive = Arc::new(AtomicBool::new(true));
        let onion_skin_degraded = Arc::new(AtomicBool::new(false));

        // 洋葱皮流式上传 channel（有界 3 块；REND-019 PR-A′：crossbeam send_timeout
        // 提供背压上限，取代 std 阻塞 send 与曾用的 try_send 丢弃方案）
        let (onion_skin_streaming_tx, onion_skin_streaming_rx) =
            crossbeam_channel::bounded::<crate::OnionSkinStreamMsg>(3);

        let stats_clone = Arc::clone(&stats);
        let running_clone = Arc::clone(&running);
        let latest_texture_clone = Arc::clone(&latest_texture);
        let waterfall_progress_clone = Arc::clone(&waterfall_progress);
        let note_data_pub: Arc<Mutex<Option<(wgpu::Buffer, u32)>>> = Arc::new(Mutex::new(None));
        let note_data_pub_clone = Arc::clone(&note_data_pub);
        let frame_sync_clone = Arc::clone(&frame_sync);
        let alive_clone = Arc::clone(&alive);

        // 启动渲染线程
        let thread_handle = thread::spawn(move || {
            // REND-019（PR-A）：线程退出（正常 / 兜底）即置 alive=false
            let _alive_guard = AliveGuard(Arc::clone(&alive_clone));
            let ctx = RenderContext::new(device, queue, texture_format, epoch);
            let channels = RenderThreadChannels {
                running: running_clone,
                command_receiver,
                latest_texture_clone,
                stats_clone,
                note_events_rx,
                waterfall_progress: waterfall_progress_clone,
                note_data_pub: note_data_pub_clone,
                onion_skin_streaming_rx,
                frame_sync: frame_sync_clone,
            };
            run_render_thread(ctx, channels);
        });

        Ok(Self {
            stats,
            running,
            command_sender: Some(command_sender),
            note_event_sender: Some(note_event_sender),
            onion_skin_streaming_sender: Some(onion_skin_streaming_tx),
            thread_handle: Some(thread_handle),
            latest_view: Mutex::new(None),
            latest_texture,
            waterfall_progress,
            note_data_pub,
            outgoing_frame: AtomicU64::new(0),
            onion_clock: OnionMutationClock::default(),
            frame_sync,
            alive,
            onion_skin_degraded,
            epoch,
        })
    }

    /// 发送渲染参数
    ///
    /// 返回本次分配的 `frame_id`，调用方应在 present（copy 离屏纹理到 Surface）前
    /// 调用 [`WgpuRenderThread::wait_for_frame`] 等待渲染线程完成该帧渲染，
    /// 避免拷到尚未被渲染线程处理的旧离屏帧（音符放置后不立即显示的竞态根因）。
    /// 调用方可用 [`RenderParams::content_dirty`] 判定本帧是否真的需要该等待。
    ///
    /// 注意：[`WgpuRenderThread::wait_for_frame`] 保证的是**提交序**（渲染线程
    /// `queue.submit` 之后即置位），不是「GPU 执行完成」。想按 GPU 完成度做背压
    /// 不能拿它当信号。
    pub fn send_params(&self, params: RenderParams) -> u64 {
        // 递增分配 frame_id，与渲染线程的 rendered_frame 完成信号配对
        let frame_id = self.outgoing_frame.fetch_add(1, Ordering::SeqCst) + 1;
        if let Some(ref sender) = self.command_sender {
            // 通道为无界 mpsc，`send` 仅在渲染线程已退出（receiver 被 drop）时报错。
            // 积压合并在渲染线程侧完成：`process_commands` drain 全部命令、
            // 只保留最后一条 Render（drain-to-latest，见 render_loop/commands.rs）。
            if sender
                .send(RenderCommand::Render {
                    params: Box::new(params),
                    frame_id,
                })
                .is_err()
            {
                // 渲染线程已关闭：本帧渲染请求丢弃（计数不再作为在途依据，见 frames_in_flight）
                if let Ok(mut stats) = self.stats.lock() {
                    stats.dropped_frames += 1;
                }
            }
        }
        frame_id
    }

    /// 等待渲染线程完成 `frame_id` 对应帧的渲染
    ///
    /// 必须在 [`WgpuRenderThread::copy_offscreen_to_surface`] 之前调用：渲染线程
    /// 与 UI 线程共享同一离屏纹理与 command queue，只有等本帧渲染 submission 入队后，
    /// UI 线程的 copy submission（FIFO）才会读到含本次编辑（如音符 Insert）的最新画面。
    ///
    /// 带超时（100ms）防死锁：渲染线程异常时不无限阻塞 UI；超时后退回"落后一帧"，
    /// 下一帧 redraw 会补齐（与旧行为一致，不会更差）。
    ///
    /// REND-019（PR-A §1.6）：调用方在返回后必须复查
    /// [`crate::device_lost`]——置位时本帧放弃 blit（见
    /// `host/render/separate_thread/core.rs`）。
    pub fn wait_for_frame(&self, frame_id: u64) {
        let (mtx, cvar) = &*self.frame_sync;
        // 锁中毒时退化为不等待（直接 present 旧帧），不放大故障
        let Ok(guard) = mtx.lock() else {
            return;
        };
        // 阻塞直到渲染线程完成 frame_id 对应帧（或超时 100ms 防死锁）。
        // 返回的 guard 立即 drop——等待已在 wait_timeout_while 内完成，无需继续持有。
        drop(
            cvar.wait_timeout_while(guard, Duration::from_millis(100), |rendered| {
                *rendered < frame_id
            })
            .map(|(guard, _)| guard),
        );
    }

    /// 发送控制命令
    pub fn send_control(&self, cmd: ControlCommand) {
        if let Some(ref sender) = self.command_sender
            && let Err(e) = sender.send(RenderCommand::Control(cmd))
        {
            tracing::warn!("Failed to send control command: {}", e);
        }
    }

    /// 克隆命令发送端（用于视频导出后台线程与渲染线程通信）
    pub fn try_clone_command_sender(&self) -> Option<std::sync::mpsc::Sender<RenderCommand>> {
        self.command_sender.clone()
    }

    /// 发送音符事件到渲染线程（增量更新通道）
    ///
    /// UI 线程编辑音符后调用此方法，渲染线程通过 `process_events()` 消费。
    /// 支持的事件：`Reset`（全量重载）、`Add`/`Update`/`UpdateMany`/`Remove`/`Clear`（增量）。
    ///
    /// 若渲染线程已关闭（sender 失效），事件被丢弃并记录警告。
    pub fn send_note_event(&self, event: crate::NoteEvent) {
        if let Some(ref sender) = self.note_event_sender {
            match sender.send(event) {
                Ok(()) => {
                    self.onion_clock.mark_sent(false);
                }
                Err(e) => {
                    self.onion_clock.mark_failed();
                    tracing::warn!("Failed to send note event (render thread closed?): {}", e);
                }
            }
        }
    }

    /// 洋葱皮数据变异序号快照（成功发送的消息/事件计数）。
    ///
    /// UI 侧构建 [`crate::RenderParams::onion`] 的 cull 计划时写入 `data_seq`；
    /// 渲染线程只在已消费计数严格相等时启用裁剪。
    #[must_use]
    pub fn onion_mutation_seq(&self) -> u64 {
        self.onion_clock.seq()
    }

    /// 洋葱皮通道是否处于「发送曾失败」状态（为 true 时禁用 cull 裁剪计划）。
    #[must_use]
    pub fn onion_stream_unclean(&self) -> bool {
        self.onion_clock.is_unclean()
    }

    /// 音符事件通道是否存活（sender 仍然存在且未关闭）
    pub fn is_note_event_channel_alive(&self) -> bool {
        self.note_event_sender.is_some()
    }

    /// 渲染线程是否存活（REND-019 PR-A）。
    ///
    /// 线程主循环退出（含 panic 兜底路径）即置 false——发送侧据此快速失败。
    #[must_use]
    pub fn is_alive(&self) -> bool {
        self.alive.load(Ordering::SeqCst)
    }

    /// 取走洋葱皮降级标志（REND-019 PR-A）。
    ///
    /// 返回 true 表示此前有洋葱皮消息因通道满被丢弃——UI 侧应调用
    /// `OnionSkinState::force_full_next()` 强制下一次全量重建补发。
    pub fn take_onion_skin_degraded(&self) -> bool {
        self.onion_skin_degraded.swap(false, Ordering::SeqCst)
    }

    /// 本渲染线程所属 GPU 代次（REND-019 PR-B）。
    #[must_use]
    pub fn epoch(&self) -> GpuEpoch {
        self.epoch
    }

    /// 获取渲染统计
    pub fn stats(&self) -> RenderStats {
        self.stats.lock().map(|s| s.clone()).unwrap_or_default()
    }

    /// 取出并清空洋葱皮生成进度缓冲（UI 线程每帧调用）
    pub fn drain_waterfall_progress(&self) -> Vec<(String, f32)> {
        self.waterfall_progress
            .lock()
            .map(|mut buf| std::mem::take(&mut *buf))
            .unwrap_or_default()
    }

    /// 取出渲染线程发布的活体音符实例缓冲与实例数（UI 线程侧边瀑布流面板调用）。
    ///
    /// 返回 `None` 表示渲染线程尚未发布过数据（首帧之前）。返回的 `wgpu::Buffer`
    /// 为渲染线程缓冲的克隆句柄，二者指向同一份 GPU 数据，binding 不会触发第二份拷贝。
    pub fn take_note_data(&self) -> Option<(wgpu::Buffer, u32)> {
        puffin::profile_scope!("take_note_data_lock");
        self.note_data_pub
            .lock()
            .ok()
            .and_then(|guard| guard.clone())
    }

    /// 关闭渲染线程
    pub fn shutdown(mut self) {
        self.running.store(false, Ordering::Relaxed);

        // 关闭音符事件通道（drop sender 让渲染线程的 try_recv 收到 Disconnected 退出循环）
        self.note_event_sender.take();
        // 关闭洋葱皮流式通道
        self.onion_skin_streaming_sender.take();

        // 发送关闭命令
        if let Some(ref sender) = self.command_sender {
            let _ = sender.send(RenderCommand::Control(ControlCommand::Shutdown));
        }

        // 等待线程结束
        if let Some(handle) = self.thread_handle.take()
            && let Err(e) = handle.join()
        {
            tracing::error!("Render thread panicked: {:?}", e);
        }

        tracing::info!("WgpuRenderThread::shutdown - Render thread stopped");
    }
}
