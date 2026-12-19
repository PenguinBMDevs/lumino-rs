//! 走带视图渲染参数。

use crate::{ArrangementNoteInstance, ArrangementNoteUniform, ArrangementUniform};

use super::OnionCullPlan;

/// 走带视图渲染参数：仅在 `active == true` 时其余字段有意义。
#[derive(Debug, Clone, Default)]
pub struct ArrangementParams {
    /// 是否为音轨总览模式（总览模式下不渲染钢琴卷帘网格）
    pub active: bool,
    /// 覆盖层实例（背景/lane/网格/框选/指示线），每帧重建
    pub overlay_instances: Vec<ArrangementNoteInstance>,
    /// 覆盖层中"背景层"实例数（背景/lane/网格），绘制在音符之下
    pub overlay_back_len: usize,
    /// 侧栏音轨顺序（文档音轨 id 列表，索引=泳道序号）
    pub track_order: Vec<u32>,
    /// 各泳道可见性（与 `track_order` 对齐，`false`=静音不绘制）
    pub track_visible: Vec<bool>,
    /// 文档音轨 → 泳道序号 映射（存储缓冲，着色器按 doc track 索引）
    pub lane_index: Vec<f32>,
    /// 音符着色器 uniform（滚动/缩放/泳道高/画布偏移）
    pub note_uniform: ArrangementNoteUniform,
    /// 覆盖层 uniform
    pub uniform: ArrangementUniform,
    /// 走带音符 cull 范围裁剪计划（与洋葱皮共用 `OnionCullPlan` 结构）。
    ///
    /// `tracks` 列出本帧可见泳道对应的文档轨候选区间；`None` = 全量 cull
    /// （默认/兜底/视频导出）。装箱保持 `RenderParams` 体积 < 1KB。
    pub cull_plan: Option<Box<OnionCullPlan>>,
}
