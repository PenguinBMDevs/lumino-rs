//! lumino-gfx：图形渲染层（基于 wgpu）。
//!
//! 负责钢琴卷帘、工程走带、CC 柱状条、标尺、键盘、网格、贴图瀑布流
//! 与 Miditrail 3D 等视图的 GPU 渲染，包含独立的 WGPU 渲染线程、
//! 视频导出管线以及 GPU 音符缓冲区（支持增量更新）。

mod arrangement_instances;
mod arrangement_renderer;
mod cc_bar_renderer;
pub mod constants;
mod context;
/// CPU 洋葱皮透明叠加层（B 方案：GPU 当前轨之前绘制 CPU 光栅结果）
mod cpu_onion_renderer;
/// 无头 GPU 兼容性检测（首启设备检查 / 设置页手动检查）
pub mod device_check;
/// 设备丢失 / 停帧状态（REND-019 PR-A 先行防护：全局标志 + 回调置位）
pub mod device_status;
/// GPU 代次与跨帧资源登记（REND-019 PR-B epoch 地基）
mod epoch;
/// 帧错误统一收口（REND-019 PR-A §1.6：5 处 with_frame 调用点分类处置）
pub mod frame_error;
mod global_bucket;
mod gpu_note_buffer;
mod gpu_resource_tracker;
pub mod grid;
mod grid_renderer;
mod instance_buffer;
mod note_renderer;
mod pipeline;
/// Tracy 剖析插桩（`tracy` feature，默认零开销）
mod profiling;
pub mod render_thread;
mod ruler_renderer;
mod uniform_binding;
/// 视频渲染导出：读回管线、命令入口与按风格拆分的渲染路径
mod video_export;
// mod velocity_line_renderer; // 已弃用 — 改用 CcBarRenderer

pub mod automation;
pub mod miditrail_renderer;
pub mod waterfall_renderer;

mod shader;

/// 测试共享 GPU 设备（并行测试单设备复用，避免多设备并发导致驱动停顿/挂死）
#[cfg(test)]
mod test_gpu;

pub use arrangement_instances::{
    ArrangementSceneParams, ArrangementViewColors, ArrangementViewport,
    build_arrangement_overlay_back, build_arrangement_overlay_front,
};
pub use arrangement_renderer::{
    ARRANGEMENT_NOTE_BORDER_DARKEN_FACTOR, ARRANGEMENT_NOTE_HEIGHT, ArrangementNoteInstance,
    ArrangementNoteUniform, ArrangementRenderer, ArrangementUniform, colors,
};
pub use cc_bar_renderer::{
    CcBarColors, CcBarData, CcBarInstance, CcBarRenderer, CcBarViewParams, CcBarViewportUniform,
    build_cc_bar_instances,
};
pub use context::{
    Context, ContextError, Result, SharedGpu, SharedGpuState, gpu_snapshot,
    install_recreated_shared_gpu, recreate_shared_gpu_worker,
};
pub use cpu_onion_renderer::{CpuOnionFrame, CpuOnionRenderer, CpuOnionUploadRect};
pub use device_check::{
    FallbackDiagnostics, GpuAdapterSummary, GpuCheckFailure, GpuCheckReport, check_gpu_support,
    debug_force_fail_requested, required_backend_name, run_check_with_timeout,
};
pub use device_status::{
    clear_device_lost, device_lost, mark_device_lost, set_device_lost_notifier,
};
pub use epoch::{EpochTagged, GpuEpoch};
pub use frame_error::{FrameErrorAction, classify_frame_error};
pub(crate) use global_bucket::readback_bytes_sync;
pub use global_bucket::{
    BucketSource, CullActiveParams, CullExtract, CullWindow, GlobalBucketError, GlobalBucketIndex,
    KEY_BUCKETS, ResidentCull, prefix_counts, prefix_counts_layered,
};
pub use gpu_note_buffer::{GpuNoteBuffer, NoteEvent, OnionSkinStreamMsg};
pub use grid::{generate_ruler_instances, is_black_key};
pub use grid_renderer::{GridOrientation, GridPrepareParams, GridRenderer};
/// 贴图瀑布流音符类型（从 lumino-waterfall 重导出）
pub use lumino_waterfall::texture_waterfall::WaterfallNote;
/// 贴图瀑布流渲染器（从 lumino-waterfall 重导出）
pub use lumino_waterfall::texture_waterfall::{
    TextureWaterfallConfig, TextureWaterfallProgressCallback, TextureWaterfallRenderMode,
    TextureWaterfallRenderer, TextureWaterfallUniform, WATERFALL_TRACKS_PER_GROUP,
    WaterfallCacheMeta, WaterfallCommand, WaterfallGenContext, WaterfallGenerateError,
    WaterfallGpuCtx, WaterfallGroupTile, WaterfallMeta, WaterfallStreamMsg, WaterfallTileCoord,
    WaterfallTrackParams, WaterfallTrackTile, WaterfallViewportParams,
    compute_waterfall_cache_hash, generate_waterfall_tiles, generate_waterfall_tiles_streaming,
    generate_waterfall_track_tile, merge_waterfall_group_tiles, merge_waterfall_track_tile_into,
    read_waterfall_track_tile_cache,
};
pub use note_renderer::{
    CameraParams, CameraUniform, CullRange, CullUniform, NOTE_BORDER_PX_MASK, NOTE_TRACK_ENC_SHIFT,
    NOTE_VELOCITY_MASK, NOTE_VELOCITY_SHIFT, NoteInstance, NoteRenderer, PREVIEW_BORDER_SENTINEL,
    RenderUniform, ViewState, border_px, calculate_border_width, encode_border_width,
    note_velocity, pack_key_color, track_enc, unpack_key_color, with_velocity,
};
pub use ruler_renderer::{
    RulerPrepareParams, RulerRenderer, RulerTickInstance, RulerViewportUniform,
};

pub use miditrail_renderer::{
    MiditrailNoteGpu, MiditrailRenderer, MiditrailUniformGpu, MiditrailViewMode, pack_color,
};
pub use render_thread::{
    ArrangementLodPlan, ArrangementNotePlan, ArrangementParams, OnionCullPlan, OnionParams,
    OnionTrackCullRange, RenderColors, RenderInstances, RenderParams, RenderToggles, RollLayout,
    TimeBaseParams, VideoExportParams, VideoExportStyle, ViewportParams, WgpuRenderThread,
};
/// MidiConsole 独立 GPU 渲染器。
///
/// 实现已迁至 `video_export/styles/midi_console`；保留原模块路径作为稳定别名，
/// 主 crate 的导出线程（`MidiConsoleBackend::Gpu`）继续通过
/// `lumino_gfx::midiconsole_renderer::*` 使用。
pub use video_export::styles::midi_console as midiconsole_renderer;
pub use waterfall_renderer::{WaterfallRenderer, WaterfallUniformGpu};
/// 重导出 wgpu 纹理格式，供 UI 层匹配视频导出像素格式
pub use wgpu::TextureFormat;

#[cfg(test)]
mod test_minimal;
