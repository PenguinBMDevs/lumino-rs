//! CPU 瀑布流运行时状态：文档快照、索引/LOD 后台构建、纹理上传与帧结果。
//!
//! 与 GPU 路径的 `KeyboardRenderer` 输出同尺寸 `Rgba8Unorm` 纹理；CPU 侧只产出
//! RGBA8 像素（`CpuFrame`），本模块负责把像素写进持久 `wgpu::Texture` 并返回
//! 稳定的 `Arc<TextureView>` 供 egui 外部纹理登记（同一指针 = 同一张纹理）。

use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Instant;

use lumino_cpu_onion::TrackIndex;
use lumino_cpu_onion::waterfall::{
    CpuWaterfallRenderer, WaterfallLod, WaterfallParams, lod_may_be_needed,
};
use lumino_gfx::GpuEpoch;
use lumino_midi_model::MidiDocument;
use wgpu;

/// 触发异步构建的最小音符总数（小工程/测试同步构建，避免多等一帧）。
const ASYNC_BUILD_MIN_NOTES: usize = 1_000_000;
/// 后台构建 band 数上限（与 CPU 洋葱皮一致：12 逻辑核封顶）。
const MAX_WORKERS: usize = 12;

/// 当前 CPU 瀑布流要服务的入口（三条路径共用同一套渲染器与数据）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WaterfallTarget {
    Fullscreen,
    EntryPreview,
    SidebarPreview,
}

/// 本帧请求（由 Host 从 Root/布局采集）。
pub(crate) struct WaterfallRequest {
    pub(crate) target: WaterfallTarget,
    pub(crate) params: WaterfallParams,
}

/// 一次更新后的输出：`view` 为当前可显示的纹理视图（可能需要重新写入
/// `root.waterfall_player.view` / `right_sidebar.piano_waterfall.waterfall_view`）。
pub(crate) struct WaterfallOutcome {
    pub(crate) view: Option<Arc<wgpu::TextureView>>,
    pub(crate) pending: bool,
}

/// 持久纹理（尺寸 / GPU 代次变化时重建）。
struct WaterfallTexture {
    texture: wgpu::Texture,
    view: Arc<wgpu::TextureView>,
    size: (u32, u32),
    epoch: GpuEpoch,
}

/// 后台构建结果。
struct BuildResult {
    doc_gen: u64,
    key_count: u16,
    snapshot: Option<Arc<MidiDocument>>,
    index: Option<Arc<TrackIndex>>,
    lod: Option<Arc<WaterfallLod>>,
}

/// 在飞的后台构建任务。
struct PendingBuild {
    doc_gen: u64,
    key_count: u16,
    full: bool,
    receiver: Receiver<BuildResult>,
    started: Instant,
}

/// CPU 瀑布流状态（挂在 `Host` 上，仅 CPU 后端使用）。
#[derive(Default)]
pub(crate) struct CpuWaterfallState {
    renderer: Option<CpuWaterfallRenderer>,
    snapshot: Option<Arc<MidiDocument>>,
    index: Option<Arc<TrackIndex>>,
    lod: Option<Arc<WaterfallLod>>,
    built_gen: Option<u64>,
    /// LOD 对应的 `(文档代次, 键数)`；`None` = 未构建/已失效。
    lod_key: Option<(u64, u16)>,
    pending: Option<PendingBuild>,
    texture: Option<WaterfallTexture>,
    /// 上次更新的目标入口（入口切换时清空旧视图由 Host 负责）。
    last_target: Option<WaterfallTarget>,
    /// 上次日志/Tracy 记录的 LOD 档位（仅变化时输出，避免刷屏）。
    last_logged_mode: Option<Option<lumino_cpu_onion::waterfall::WaterfallLodMode>>,
}

impl CpuWaterfallState {
    /// 彻底停用（切回 GPU）：释放渲染器、快照、LOD 与纹理。
    pub(crate) fn deactivate(&mut self) {
        if self.renderer.is_none()
            && self.snapshot.is_none()
            && self.index.is_none()
            && self.lod.is_none()
            && self.pending.is_none()
            && self.texture.is_none()
        {
            return;
        }
        tracing::debug!("[cpu-waterfall] 停用 CPU 瀑布流（释放渲染器、索引与纹理）");
        *self = Self::default();
    }

    /// 本帧更新：返回纹理视图（新帧或复用）并触发必要上传。
    pub(crate) fn update(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        epoch: GpuEpoch,
        document: &MidiDocument,
        request: &WaterfallRequest,
    ) -> WaterfallOutcome {
        crate::profiling::tracy_span!("ui.cpu_waterfall.state_update");
        let doc_gen = request.params.document_gen;
        let key_count = request.params.key_count.max(1);
        crate::profiling::tracy_zone!("ui.cpu_waterfall.poll_pending", {
            self.poll_pending(doc_gen, key_count);
        });
        let want_lod = crate::profiling::tracy_zone!("ui.cpu_waterfall.request_wants_lod", {
            request_wants_lod(document, &request.params)
        });

        let mut pending = false;
        if self.built_gen != Some(doc_gen) || self.snapshot.is_none() || self.index.is_none() {
            if self.pending.is_none() {
                let _ = self.build_full(document, doc_gen, key_count, want_lod);
            }
            pending = self.pending.is_some() || self.built_gen != Some(doc_gen);
        }
        if pending {
            return self.pending_outcome();
        }
        if want_lod && self.lod_key != Some((doc_gen, key_count)) {
            if self.pending.is_none() {
                let _ = self.build_lod_only(doc_gen, key_count);
            }
            if self.pending.is_some() || self.lod_key != Some((doc_gen, key_count)) {
                return self.pending_outcome();
            }
        }

        let (Some(snapshot), Some(index)) = (self.snapshot.clone(), self.index.clone()) else {
            return self.pending_outcome();
        };
        let lod = if self.lod_key == Some((doc_gen, key_count)) {
            self.lod.clone()
        } else {
            None
        };
        let renderer = self
            .renderer
            .get_or_insert_with(|| CpuWaterfallRenderer::new(false));
        let changed = renderer.update(
            snapshot.as_ref(),
            index.as_ref(),
            lod.as_deref(),
            &request.params,
        );
        let mode = renderer.last_lod_mode();
        if self.last_logged_mode != Some(mode) {
            self.last_logged_mode = Some(mode);
            crate::profiling::tracy_plot!(
                "ui.cpu_waterfall.lod_mode",
                match mode {
                    Some(lumino_cpu_onion::waterfall::WaterfallLodMode::Exact) | None => 0.0,
                    Some(lumino_cpu_onion::waterfall::WaterfallLodMode::Coverage { .. }) => 1.0,
                    Some(lumino_cpu_onion::waterfall::WaterfallLodMode::Overview { .. }) => {
                        2.0
                    }
                }
            );
            tracing::debug!(
                doc_gen,
                zoom_x = request.params.zoom_x,
                ?mode,
                "[cpu-waterfall] LOD 档位"
            );
        }
        let pixels = Arc::clone(&renderer.frame().pixels);
        let (width, height) = (renderer.frame().width, renderer.frame().height);
        let (view, texture_created) =
            crate::profiling::tracy_zone!("ui.cpu_waterfall.ensure_texture", {
                self.ensure_texture(device, epoch, (width.max(1), height.max(1)))
            });
        if (changed || texture_created)
            && let Some(texture) = self.texture.as_ref()
        {
            upload_frame(
                queue,
                &texture.texture,
                &pixels,
                width.max(1),
                height.max(1),
            );
        }
        self.last_target = Some(request.target);
        WaterfallOutcome {
            view: Some(view),
            pending: self.pending.is_some(),
        }
    }

    /// 在飞/尚未有帧时的输出：有旧纹理视图就继续显示（避免整块空白），否则 `None`。
    fn pending_outcome(&self) -> WaterfallOutcome {
        WaterfallOutcome {
            view: self
                .texture
                .as_ref()
                .map(|texture| Arc::clone(&texture.view)),
            pending: true,
        }
    }

    fn poll_pending(&mut self, doc_gen: u64, key_count: u16) {
        let Some(pending) = self.pending.as_ref() else {
            return;
        };
        if pending.doc_gen != doc_gen || pending.key_count != key_count {
            self.pending = None;
            return;
        }
        let result = match pending.receiver.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => {
                tracing::warn!("[cpu-waterfall] 后台构建线程异常退出，丢弃在飞任务");
                self.pending = None;
                return;
            }
        };
        let full = pending.full;
        let elapsed_ms = pending.started.elapsed().as_millis();
        self.pending = None;
        crate::profiling::tracy_zone!("ui.cpu_waterfall.install_result", {
            self.install_result(result, full);
        });
        tracing::debug!(
            doc_gen = doc_gen,
            key_count,
            full,
            ms = elapsed_ms,
            "[cpu-waterfall] 后台构建安装完成"
        );
    }

    fn install_result(&mut self, result: BuildResult, full: bool) {
        if full {
            self.snapshot = result.snapshot;
            self.index = result.index;
            self.built_gen = Some(result.doc_gen);
            self.lod_key = None;
            self.lod = None;
            if let Some(renderer) = self.renderer.as_mut() {
                renderer.invalidate();
            }
        }
        if let Some(lod) = result.lod {
            self.lod = Some(lod);
            self.lod_key = Some((result.doc_gen, result.key_count));
            if let Some(renderer) = self.renderer.as_mut() {
                renderer.invalidate();
            }
        } else if !full {
            // LOD-only 构建结果为空：保持未就绪状态，不错误标记为已构建。
            self.lod = None;
            self.lod_key = None;
        }
    }

    /// 构建/重建快照 + 索引（+ 可选 LOD）。返回 `false` 表示后台线程启动失败。
    fn build_full(
        &mut self,
        document: &MidiDocument,
        doc_gen: u64,
        key_count: u16,
        want_lod: bool,
    ) -> bool {
        let snapshot = crate::profiling::tracy_zone!("ui.cpu_waterfall.snapshot_clone", {
            Arc::new(document.clone())
        });
        let notes = note_count(&snapshot);
        let workers = worker_count();
        if notes >= ASYNC_BUILD_MIN_NOTES
            && self.spawn_build(
                Arc::clone(&snapshot),
                None,
                doc_gen,
                key_count,
                want_lod,
                true,
            )
        {
            return true;
        }
        crate::profiling::tracy_span!("ui.cpu_waterfall.sync_build");
        let index = Arc::new(TrackIndex::build(&snapshot));
        let lod = want_lod.then(|| {
            Arc::new(WaterfallLod::build_with_index(
                &snapshot, &index, workers, key_count,
            ))
        });
        self.snapshot = Some(Arc::clone(&snapshot));
        self.index = Some(Arc::clone(&index));
        self.built_gen = Some(doc_gen);
        self.lod = lod.clone();
        self.lod_key = lod.as_ref().map(|_| (doc_gen, key_count));
        if let Some(renderer) = self.renderer.as_mut() {
            renderer.invalidate();
        }
        true
    }

    /// 仅重建 LOD（已有快照/索引，缩放从 Exact 进入 LOD 档位时触发）。
    fn build_lod_only(&mut self, doc_gen: u64, key_count: u16) -> bool {
        let (Some(snapshot), Some(index)) = (self.snapshot.clone(), self.index.clone()) else {
            return false;
        };
        let notes = note_count(&snapshot);
        if notes >= ASYNC_BUILD_MIN_NOTES
            && self.spawn_build(
                Arc::clone(&snapshot),
                Some(Arc::clone(&index)),
                doc_gen,
                key_count,
                true,
                false,
            )
        {
            return true;
        }
        crate::profiling::tracy_span!("ui.cpu_waterfall.sync_lod_build");
        let workers = worker_count();
        let lod = Arc::new(WaterfallLod::build_with_index(
            &snapshot, &index, workers, key_count,
        ));
        self.lod = Some(lod);
        self.lod_key = Some((doc_gen, key_count));
        if let Some(renderer) = self.renderer.as_mut() {
            renderer.invalidate();
        }
        true
    }

    fn spawn_build(
        &mut self,
        snapshot: Arc<MidiDocument>,
        existing_index: Option<Arc<TrackIndex>>,
        doc_gen: u64,
        key_count: u16,
        want_lod: bool,
        full: bool,
    ) -> bool {
        let (sender, receiver) = mpsc::channel();
        let workers = worker_count();
        let spawned = lumino_cpu_onion::spawn_background_job("cpu-waterfall-build", move || {
            crate::profiling::tracy_span!("ui.cpu_waterfall.async_build");
            let index = match existing_index {
                Some(index) => index,
                None => Arc::new(TrackIndex::build(&snapshot)),
            };
            let lod = if want_lod {
                crate::profiling::tracy_span!("ui.cpu_waterfall.async_lod");
                Some(Arc::new(WaterfallLod::build_with_index(
                    &snapshot, &index, workers, key_count,
                )))
            } else {
                None
            };
            let _ = sender.send(BuildResult {
                doc_gen,
                key_count,
                snapshot: Some(snapshot),
                index: Some(index),
                lod,
            });
        });
        if spawned {
            tracing::debug!(
                doc_gen = doc_gen,
                key_count,
                full,
                want_lod,
                "[cpu-waterfall] 启动后台构建"
            );
            self.pending = Some(PendingBuild {
                doc_gen,
                key_count,
                full,
                receiver,
                started: Instant::now(),
            });
        }
        spawned
    }

    fn ensure_texture(
        &mut self,
        device: &wgpu::Device,
        epoch: GpuEpoch,
        size: (u32, u32),
    ) -> (Arc<wgpu::TextureView>, bool) {
        if let Some(texture) = self.texture.as_ref()
            && texture.size == size
            && texture.epoch == epoch
        {
            return (Arc::clone(&texture.view), false);
        }
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("cpu_waterfall_texture"),
            size: wgpu::Extent3d {
                width: size.0.max(1),
                height: size.1.max(1),
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let view = Arc::new(texture.create_view(&wgpu::TextureViewDescriptor::default()));
        self.texture = Some(WaterfallTexture {
            texture,
            view: Arc::clone(&view),
            size,
            epoch,
        });
        (view, true)
    }
}

/// 把 RGBA8 帧写入 `Rgba8Unorm` 纹理（行距 `width*4`；`write_texture` 允许非 256 对齐）。
fn upload_frame(
    queue: &wgpu::Queue,
    texture: &wgpu::Texture,
    pixels: &[u8],
    width: u32,
    height: u32,
) {
    crate::profiling::tracy_span!("ui.cpu_waterfall.write_texture_full");
    if pixels.len()
        != (width as usize)
            .saturating_mul(height as usize)
            .saturating_mul(4)
    {
        return;
    }
    crate::profiling::tracy_plot!("ui.cpu_waterfall.upload_rows", height as f64);
    crate::profiling::tracy_plot!("ui.cpu_waterfall.upload_bytes", pixels.len() as f64);
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        pixels,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(width * 4),
            rows_per_image: Some(height),
        },
        wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
    );
}

fn worker_count() -> usize {
    std::thread::available_parallelism()
        .map_or(4, |parallelism| parallelism.get())
        .clamp(1, MAX_WORKERS)
}

fn note_count(document: &MidiDocument) -> usize {
    document.notes.iter().map(|track| track.len()).sum()
}

/// 复用 `lod_may_be_needed` 的保守预判：按当前 params 估算可见 tick 区间。
fn request_wants_lod(document: &MidiDocument, params: &WaterfallParams) -> bool {
    if !params.zoom_x.is_finite() || params.zoom_x <= 0.0 {
        return false;
    }
    let kb_h = (params.width as f32 * 0.0675).clamp(36.0, 140.0);
    let note_px = (params.height as f32 - kb_h).max(1.0);
    let measure_ticks = u32::from(document.division()).saturating_mul(4).max(1);
    let measure_ticks_f = measure_ticks as f32;
    let lo = (params.scroll_x.max(0.0) / params.zoom_x).floor();
    let hi = ((params.scroll_x.max(0.0) + note_px) / params.zoom_x).ceil() + measure_ticks_f;
    let visible = (
        lo.max(0.0).min(u32::MAX as f32) as u32,
        hi.max(0.0).min(u32::MAX as f32) as u32,
    );
    let has_notes = document.notes.iter().any(|track| !track.is_empty());
    lod_may_be_needed(params.zoom_x, measure_ticks, visible, has_notes)
}

impl std::fmt::Debug for CpuWaterfallState {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("CpuWaterfallState")
            .field("built_gen", &self.built_gen)
            .field("has_index", &self.index.is_some())
            .field("has_lod", &self.lod.is_some())
            .field("pending", &self.pending.is_some())
            .field("has_texture", &self.texture.is_some())
            .field("last_target", &self.last_target)
            .finish()
    }
}
