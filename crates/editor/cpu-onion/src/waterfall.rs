//! CPU 瀑布流播放器渲染核心（纯 CPU，无 wgpu）。
//!
//! 与 `lumino-cpu-onion` 的洋葱皮叠加层平行但独立：瀑布流坐标系为
//! **x = 键列（非均匀白/黑键宽）、y = tick（向下流动）**，绘制全部音轨、
//! 当前轨染蓝、无边框；显示顺序与活跃键优先级对齐 Piano From Above：
//! 音符按白键层 → 黑键层、层内 `(start_tick, 轨下标)` 升序绘制，活跃键取同键
//! `(start_tick, 轨下标)` 最大的发声音符（见 `render.rs` / `lod_render.rs` /
//! `keys.rs`）；输出透明底 RGBA8 帧，由 Host 上传为 `Rgba8Unorm` 纹理交给 egui 采样。
//!
//! # LOD（与钢琴卷帘同版本）
//!
//! 档位判定与数据规划复用 `density` 模块：
//! 1. 彩色覆盖光栅优先（`bin_ticks × zoom_x ≤ 2px`）；
//! 2. 覆盖不可用且可见小节数 ≥ 30 → 蓝色密度热力图；
//! 3. 其余 → Exact 逐音符光栅。
//!
//! # 线程
//!
//! 本模块不创建线程、不触碰 GPU；Host 负责把 [`CpuWaterfallRenderer`] 放在
//! 渲染入口线程上驱动，并把大文档索引/LOD 构建交给 `spawn_background_job`。

mod geometry;
mod keys;
mod lod;
mod lod_render;
mod render;
mod renderer;
mod style;

#[cfg(test)]
mod tests;

pub use lod::{WaterfallLod, WaterfallLodMode, lod_may_be_needed};
pub use renderer::{CpuWaterfallRenderer, WaterfallParams};
