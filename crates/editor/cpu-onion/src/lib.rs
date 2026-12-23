//! `lumino-cpu-onion` — 纯 CPU 洋葱皮渲染核心（Exact + 彩色覆盖光栅 LOD）。
//!
//! 从 `examples/cpu-onionskin` 抽取的**洋葱皮专用**子集：
//! - 只画「非当前轨 + 非静音轨」的音符（主轨由 GPU 渲染器负责，本 crate 不画）；
//! - 输出透明背景的 sRGB RGBA8 帧（背景 alpha = 0，音符 alpha = 255）；
//! - 与 GPU `onion_note.wgsl` 的外观规则一致：调色板色、边框 `×0.4`
//!   （线性空间）、每侧 2px、洋葱轨按 PFA 画家序覆盖（后起/高轨/晚事件胜出；
//!   当前轨优先由 GPU 主轨层保证）、无抗锯齿；
//! - 保留 SIMD（AVX2 运行时检测 + 标量兜底）与 tokio 多 band 并行；
//! - 高缩放时优先走 [`density`] 的**彩色覆盖光栅**：按 key × tick 单元保留
//!   PFA 最高优先级的两条候选轨与音符宽度，不逐音符扫描；单元超过 2px 时保持 Exact；
//! - 覆盖层不可用且同屏小节数 ≥30 时才退回蓝色密度热力图；透明背景，当前轨
//!   仍由 GPU 精确绘制；
//! - 力度颜色显示（`settings.display.velocity_color_enabled`：力度 0-127 →
//!   亮度 50-100%，保留色相与饱和度）**未在 CPU 洋葱皮实现**：本 crate 的 `NoteStyle` 只按
//!   轨道缓存基色，不读取 `NoteEvent::velocity`；该开关开启时 CPU 叠加层仍输出
//!   轨道基色（主轨由 GPU 着色器渲染、会随开关变化，故 CPU 后端下两者存在
//!   已知差异，2026-12 确认暂不实现 CPU 侧）；
//! - 不含 winit / softbuffer / present / screenshot / bench CLI，
//!   也不绘制键盘栏、标尺、网格、背景与主轨。
//!
//! # 坐标口径
//!
//! 本 crate 只负责 canvas 区域，没有 `keyboard_width` / `ruler_height`：
//! `x = tick * zoom_x - scroll_x`，
//! `y = (key_count - 1 - key) * zoom_y - scroll_y`。
//! 调用方把 [`CpuFrame`] 贴到主工程 canvas 区域即可；DPI 缩放由调用方在
//! 相机尺寸/缩放下发前完成。
//!
//! # 滚动增量
//!
//! [`CpuOnionRenderer::shift_frame`] 按整数像素平移已有帧，
//! [`CpuOnionRenderer::render_strip`] 只重画新露出的窄条。小数滚动必须先把
//! 相机 `scroll_x` 对齐到**帧实际滚动值**（整数累计）再渲染窄条，
//! 否则窄条与主区域会产生亚像素错位。
//!
//! # 线程安全
//!
//! [`CpuOnionRenderer`] 内部持有 tokio 多线程 runtime 与 band 缓冲区槽位，
//! 应在单一线程（通常是 UI/渲染线程）独占使用；音符数据通过
//! `Arc<MidiDocument>` 与编辑层共享，渲染期间不做任何音符复制。

pub mod camera;
pub mod color;
pub mod density;
pub mod frame;
pub mod index;
pub mod renderer;
pub mod waterfall;

mod band;
mod buffer;
mod compose;
mod notes;
mod profiling;
pub mod simd;
mod slot;

pub use camera::CanvasCamera;
pub use density::{
    DensityPyramid, OVERVIEW_MIN_MEASURES, overview_note_estimate, uses_overview,
    visible_measure_count,
};
pub use frame::CpuFrame;
pub use index::{LOOKBACK_TICKS, TrackIndex};
pub use lumino_extras::PixelRect as CpuOnionRect;
pub use renderer::CpuOnionRenderer;

/// 启动一个后台构建线程执行 `job`；线程创建失败返回 `false`。
///
/// 大文档首帧的索引 + 密度金字塔整建（秒级纯 CPU 工作）由上层调用本入口放到
/// 后台线程，UI 线程只轮询结果。线程站点集中在渲染核心 crate（与 band 渲染的
/// tokio runtime 同属重计算职责），避免在 `lumino-ui` 内新增线程站点。
pub fn spawn_background_job(name: &str, job: impl FnOnce() + Send + 'static) -> bool {
    std::thread::Builder::new()
        .name(name.to_owned())
        .spawn(job)
        .is_ok()
}
