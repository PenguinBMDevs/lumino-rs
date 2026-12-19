//! 交互工具工作流：区域着色、Bake、I2M、圆角、形状桥接 / 插入与切片。
//!
//! 每个子模块是一个完整手势的生命周期；事件分发在 `events`。

pub(crate) mod area_paint;
pub(crate) mod bake;
pub(crate) mod i2m;
pub(crate) mod round_corner;
pub(crate) mod shape_bridge;
pub(crate) mod shape_insert;
pub(crate) mod slice_cut;
