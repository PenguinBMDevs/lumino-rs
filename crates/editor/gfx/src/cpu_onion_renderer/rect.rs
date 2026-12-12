//! 帧内像素矩形（脏区几何）：[`CpuOnionUploadRect`]。
//!
//! 纯数据 + 纯几何，不依赖 GPU，因此可以脱离设备单测。
//!
//! # 坐标口径
//!
//! 本类型描述的是**纹理内部的像素区域**（帧内坐标，左上角 + 尺寸），与
//! `CpuOnionFrame::x` / `CpuOnionFrame::y`（四边形在屏幕上的物理像素位置）
//! 完全无关：后者决定「画到屏幕哪儿」，前者决定「重写纹理哪块像素」。
//! 二者绝不能互相换算，否则脏区会随窗口位置漂移。

pub use lumino_cpu_onion::CpuOnionRect as CpuOnionUploadRect;
