//! 首帧大文档异步构建（P3）：索引 + 密度金字塔在后台线程完成，UI 线程只轮询。
//!
//! 224M 音符文档首次进入 CPU 洋葱皮时，同步构建索引（~1.9 s）+ 密度金字塔
//! （~3.8 s）会冻结 UI 6 秒。P3 把整条构建链移到后台线程：
//! - `start_build`：UI 线程只做一次文档浅拷贝（块级共享，~8 ms）+ 启动线程；
//! - 后台线程依次构建 `TrackIndex` 与（简化层需要时的）`DensityPyramid`，完成后
//!   经 channel 送回；
//! - `poll_pending_build`：每帧 `try_recv`，完成后一次性安装快照/索引/密度；
//! - 在飞期间 `Host` 持续 `request_redraw` 轮询，完成后当帧即可渲染。
//!
//! 小文档（音符总数 < [`ASYNC_BUILD_MIN_NOTES`]）仍走原同步路径，避免轻量工程
//! 与测试多等一帧；代次变化时过期任务直接丢弃，结果不会覆盖新文档。

use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, TryRecvError};

use lumino_cpu_onion::{DensityPyramid, OVERVIEW_MIN_MEASURES, TrackIndex};
use lumino_midi_model::MidiDocument;

use super::{CpuOnionFrameKey, CpuOnionState};

/// 触发异步构建的最小音符总数（小文档同步构建更快，也保持测试语义不变）。
const ASYNC_BUILD_MIN_NOTES: usize = 1_000_000;

/// 后台构建结果（索引 + 可选密度金字塔）。
struct BuildResult {
    snapshot: Arc<MidiDocument>,
    index: Arc<TrackIndex>,
    density: Option<DensityPyramid>,
    key_count: u16,
}

/// 在飞的后台构建任务。
pub(super) struct PendingBuild {
    /// 任务对应的文档音符代次（`track_notes_gen`）。
    track_gen: u64,
    /// 后台线程回传结果的通道。
    receiver: Receiver<BuildResult>,
    /// 启动时刻（安装完成时写诊断日志用）。
    started: std::time::Instant,
}

impl std::fmt::Debug for PendingBuild {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PendingBuild")
            .field("track_gen", &self.track_gen)
            .finish()
    }
}

/// 文档是否大到值得异步构建（按轨道汇总音符数，O(轨道数) 且不触碰音符数据）。
pub(super) fn async_eligible(document: &MidiDocument) -> bool {
    let notes: usize = document.notes.iter().map(|track| track.len()).sum();
    notes >= ASYNC_BUILD_MIN_NOTES
}

impl CpuOnionState {
    /// 是否有在飞的后台构建（Host 据此持续请求重绘轮询）。
    pub(crate) fn has_pending_build(&self) -> bool {
        self.pending_build.is_some()
    }

    /// 轮询后台构建结果；代次已变则丢弃过期任务，线程 panic 断连则退回同步路径。
    pub(super) fn poll_pending_build(&mut self, current_gen: u64) {
        let Some(pending) = self.pending_build.as_ref() else {
            return;
        };
        if pending.track_gen != current_gen {
            self.pending_build = None;
            return;
        }
        let result = match pending.receiver.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => {
                // 后台线程异常退出：丢弃在飞任务，下一帧回退同步构建。
                self.pending_build = None;
                return;
            }
        };
        let track_gen = pending.track_gen;
        let elapsed_ms = pending.started.elapsed().as_millis();
        self.pending_build = None;
        self.document = Some(result.snapshot);
        self.index = Some(result.index);
        self.index_gen = Some(track_gen);
        self.stale_tracks.clear();
        self.frozen = None;
        self.frame = None;
        if let Some(density) = result.density {
            self.density.install(track_gen, result.key_count, density);
        } else {
            self.density.reset();
        }
        tracing::debug!(
            doc_gen = track_gen,
            ms = elapsed_ms,
            "[cpu-onion] 后台构建索引与密度金字塔完成"
        );
        crate::profiling::tracy_plot!("ui.cpu_onion.async_build_installed", 1.0);
    }

    /// 启动后台构建（索引 + 简化层所需密度）；线程创建失败返回 `false` 走同步路径。
    pub(super) fn start_build(
        &mut self,
        document: &MidiDocument,
        key: &CpuOnionFrameKey,
        simplified: bool,
    ) -> bool {
        let snapshot = Arc::new(document.clone());
        let track_gen = key.track_notes_gen;
        let key_count = key.geometry.camera.key_count.max(1);
        let workers = super::bands::worker_bands();
        let (sender, receiver) = mpsc::channel();
        // 线程站点归属 `lumino-cpu-onion`（与渲染 band 的 tokio runtime 同属
        // 重计算职责）；`lumino-ui` 内不新增线程，满足 boundary_guard 棘轮。
        let spawned = lumino_cpu_onion::spawn_background_job("cpu-onion-build", move || {
            crate::profiling::tracy_span!("ui.cpu_onion.async_build");
            let index = {
                crate::profiling::tracy_span!("ui.cpu_onion.async_index");
                Arc::new(TrackIndex::build(&snapshot))
            };
            let density = if simplified {
                crate::profiling::tracy_span!("ui.cpu_onion.async_density");
                Some(DensityPyramid::build_with_index(
                    &snapshot, &index, workers, key_count,
                ))
            } else {
                None
            };
            let _ = sender.send(BuildResult {
                snapshot,
                index,
                density,
                key_count,
            });
        });
        if !spawned {
            return false;
        }
        self.pending_build = Some(PendingBuild {
            track_gen,
            receiver,
            started: std::time::Instant::now(),
        });
        tracing::debug!(
            doc_gen = track_gen,
            notes = document
                .notes
                .iter()
                .map(|track| track.len())
                .sum::<usize>(),
            simplified,
            "[cpu-onion] 启动大文档后台构建（索引 + 密度金字塔）"
        );
        crate::profiling::tracy_plot!("ui.cpu_onion.async_build_started", 1.0);
        true
    }

    /// 当前帧是否应走简化层（无索引时按文档 division 估算可见小节数，与
    /// `uses_overview` 同口径；有索引时直接复用其判定）。
    pub(super) fn simplified_for_build(
        &self,
        document: &MidiDocument,
        key: &CpuOnionFrameKey,
    ) -> bool {
        let camera = &key.geometry.camera;
        if self.coverage_zoom(camera) {
            return true;
        }
        if let Some(index) = self.index.as_ref() {
            return lumino_cpu_onion::uses_overview(index, camera);
        }
        let measure_ticks = u32::from(document.division()).saturating_mul(4).max(1);
        let (start, end) = camera.visible_tick_range();
        if end <= start {
            return false;
        }
        let first = start / measure_ticks;
        let last = end.saturating_sub(1) / measure_ticks;
        let measures = last.saturating_sub(first).saturating_add(1);
        measures >= OVERVIEW_MIN_MEASURES && document.notes.iter().any(|track| !track.is_empty())
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use lumino_cpu_onion::CanvasCamera;
    use lumino_midi_model::{MidiDocument, NoteEvent};

    use super::super::{CpuOnionFrameKey, CpuOnionState};
    use super::{PendingBuild, async_eligible};

    fn small_document() -> MidiDocument {
        let mut document = MidiDocument::empty_with_tracks(2, 480);
        document.insert_note(0, NoteEvent::new(0, 100, 60, 100, 0));
        document.insert_note(1, NoteEvent::new(200, 300, 64, 100, 0));
        document
    }

    fn key(track_gen: u64) -> CpuOnionFrameKey {
        CpuOnionFrameKey {
            track_notes_gen: track_gen,
            current_track: 0,
            mute_fingerprint: 0,
            palette_idx: 0,
            geometry: super::super::super::camera::CpuOnionGeometry {
                x: 0,
                y: 0,
                width: 64,
                height: 64,
                camera: CanvasCamera {
                    width: 64,
                    height: 64,
                    scroll_x: 0.0,
                    scroll_y: 0.0,
                    zoom_x: 0.1,
                    zoom_y: 20.0,
                    key_count: 128,
                },
            },
        }
    }

    #[test]
    fn small_document_stays_on_sync_path() {
        assert!(
            !async_eligible(&small_document()),
            "小文档必须继续走同步构建（测试与轻量工程不多等一帧）"
        );
    }

    #[test]
    fn pending_build_installs_index_and_density() {
        let mut state = CpuOnionState::default();
        let document = small_document();
        let frame_key = key(7);
        assert!(state.start_build(&document, &frame_key, true));
        assert!(state.has_pending_build());
        let deadline = Instant::now() + Duration::from_secs(5);
        while state.has_pending_build() && Instant::now() < deadline {
            state.poll_pending_build(7);
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(!state.has_pending_build(), "后台构建应在超时内完成");
        assert_eq!(state.index_gen, Some(7));
        assert!(state.index.is_some(), "安装后必须有派生索引");
        assert!(state.document.is_some(), "安装后必须有文档快照");
        assert!(
            state.density.has_pyramid(),
            "简化层构建应同时安装密度金字塔"
        );
    }

    #[test]
    fn pending_build_is_discarded_when_generation_changes() {
        let mut state = CpuOnionState::default();
        let document = small_document();
        let frame_key = key(7);
        assert!(state.start_build(&document, &frame_key, false));
        // 代次已变（用户编辑）：在飞任务直接丢弃，结果不得覆盖新文档。
        state.poll_pending_build(8);
        assert!(!state.has_pending_build());
        assert_eq!(state.index_gen, None, "过期任务不得推进 index_gen");
        assert!(state.index.is_none());
        // 明确引用类型（避免未使用导入告警时误删）。
        let _ = std::mem::size_of::<PendingBuild>();
    }
}
