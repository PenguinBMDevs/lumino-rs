//! WGPU 渲染线程模块
//!
//! 提供独立的 WGPU 渲染线程，用于在后台执行 GPU 渲染操作。
//!
//! 架构设计：
//! - 使用独立的渲染线程管理所有 GPU 资源
//! - 使用 mpsc 通道传递渲染命令
//! - 使用离屏纹理架构：渲染线程渲染到纹理，主线程复制到 Surface
//!
//! 子模块：
//! - `commands`: 渲染命令和控制命令定义
//! - `params`: 渲染参数结构体
//! - `stats`: 渲染统计信息
//! - `thread`: WgpuRenderThread 结构体和实现
//! - `render_loop`: 渲染循环实现

/// 渲染命令与控制命令定义
pub mod commands;
/// UI 线程传递到渲染线程的渲染参数
pub mod params;
/// 渲染循环实现（帧逼帧的 GPU 渲染与调度）
pub mod render_loop;
/// 渲染线程统计信息
pub mod stats;
/// `WgpuRenderThread` 渲染线程结构与实现
pub mod thread;

/// 视频导出读回管线（实现在 `crate::video_export::readback`；
/// 保留此路径作为既有公开 API 的稳定别名）。
pub use crate::video_export::ExportPipeline;
pub use commands::{ControlCommand, FrameSender, RenderCommand, VideoFrameMessage};
pub use params::{
    ArrangementLodPlan, ArrangementNotePlan, ArrangementParams, OnionCullPlan, OnionParams,
    OnionTrackCullRange, RenderColors, RenderInstances, RenderParams, RenderToggles, RollLayout,
    TimeBaseParams, VideoExportParams, VideoExportStyle, ViewportParams,
};
pub use stats::RenderStats;
pub use thread::WgpuRenderThread;

/// 兼容旧模块路径 `render_thread::export_pipeline::ExportPipeline`。
///
/// 新代码请直接用 [`ExportPipeline`](crate::render_thread::ExportPipeline)
/// 或 `crate::video_export::readback`；本别名只做迁移垫片。
pub mod export_pipeline {
    pub use crate::video_export::readback::ExportPipeline;
}
