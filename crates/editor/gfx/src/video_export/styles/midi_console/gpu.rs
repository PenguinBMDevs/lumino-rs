//! MidiConsole GPU 渲染器 — GPU 上下文

use super::{CellGpu, MidiconsoleGpuContext, MidiconsoleRenderer};

impl MidiconsoleGpuContext {
    /// 创建 GPU 上下文（无可用适配器时返回 `None`）。
    pub fn new(width: u32, height: u32) -> Option<Self> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapter = futures::executor::block_on(
            instance.request_adapter(&wgpu::RequestAdapterOptions::default()),
        )
        .ok()?;
        let (device, queue) =
            futures::executor::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
                label: Some("midiconsole_gpu_export"),
                required_features: adapter.features() & wgpu::Features::default(),
                required_limits: wgpu::Limits::default(),
                memory_hints: wgpu::MemoryHints::default(),
                trace: wgpu::Trace::Off,
                experimental_features: wgpu::ExperimentalFeatures::disabled(),
            }))
            .ok()?;
        let renderer = MidiconsoleRenderer::new(&device, &queue, width, height);
        Some(Self {
            device,
            queue,
            renderer,
        })
    }

    /// 渲染一帧并以 RGBA 字节返回（失败时 `None`，调用方回退 CPU）。
    ///
    /// 仅测试/预览用；生产导出走 [`Self::render_frame_bgra_into`]（零 swizzle）。
    pub fn render_frame(&mut self, cells: &[CellGpu], tick: u32) -> Option<Vec<u8>> {
        self.renderer
            .render_to_rgba(&self.device, &self.queue, cells, tick)
    }

    /// 渲染一帧并直接写入调用方 BGRA 缓冲（独立预览/测试路径）。
    ///
    /// 返回 `false` 表示网格数量不符或读回失败；生产导出不使用本上下文，
    /// 而是走 `render_submit` + `ExportPipeline`。
    pub fn render_frame_bgra_into(&mut self, cells: &[CellGpu], tick: u32, dst: &mut [u8]) -> bool {
        self.renderer
            .render_to_bgra_into(&self.device, &self.queue, cells, tick, dst)
    }
}
