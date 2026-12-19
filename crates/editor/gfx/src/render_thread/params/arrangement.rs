//! 走带视图渲染参数。

use crate::{ArrangementNoteInstance, ArrangementNoteUniform, ArrangementUniform};

use super::OnionCullPlan;

/// 走带概览 LOD 计划（由 UI 侧按可见泳道 × 屏幕列生成）。
///
/// 聚合片元/渲染片元按「泳道槽 × 1px 逻辑列」组成 cell 网格；每 cell 存 8×u32
/// （256 位 key 掩码），不丢任何音符（硬约束：1px 以下仍须绘制）。
#[derive(Debug, Clone, PartialEq)]
pub struct ArrangementLodPlan {
    /// 可见泳道段起始（连续泳道索引）
    pub first_lane: u32,
    /// 可见泳道数量（cell 行数；与 `lane_colors.len()` 一致）
    pub lane_count: u32,
    /// 屏幕列数（逻辑像素列，`ceil(canvas_width / cell_px)`）
    pub columns: u32,
    /// 每列宽度（逻辑像素，恒 1.0）
    pub cell_px: f32,
    /// 每可见泳道对应的轨道色（打包 RGB = `r<<16 | g<<8 | b`，与 key_color 高 24 位同编码）
    pub lane_colors: Vec<u32>,
}

/// 走带渲染计划：一次装箱同时携带 cull 区间裁剪与概览 LOD 计划。
///
/// 装箱挂载在 `ArrangementParams::note_plan`，保持 `RenderParams` 体积 < 1KB。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ArrangementNotePlan {
    /// cull 范围裁剪计划（结构复用洋葱皮 `OnionCullPlan`）
    pub cull: OnionCullPlan,
    /// 概览 LOD 计划（`None` = 精确渲染路径）
    pub lod: Option<ArrangementLodPlan>,
}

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
    /// 走带渲染计划（cull 区间 + 可选 LOD）；`None` = 全量 cull 精确路径
    /// （默认/兜底/视频导出）。
    pub note_plan: Option<Box<ArrangementNotePlan>>,
}
