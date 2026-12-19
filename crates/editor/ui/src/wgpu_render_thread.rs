//! WGPU 渲染线程模块 — 从 lumino-gfx 重导出
//!
//! 渲染线程已迁移到 `lumino-gfx` crate，此处为向后兼容的 shim。

/// 视口参数（`RenderParams::viewport` 的字段集合）。
pub use lumino_gfx::ViewportParams;
pub use lumino_gfx::render_thread::{
    ArrangementParams, ControlCommand, OnionParams, RenderColors, RenderCommand, RenderInstances,
    RenderParams, RenderStats, RenderToggles, RollLayout, TimeBaseParams, WgpuRenderThread,
};
