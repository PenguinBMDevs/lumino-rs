//! 洋葱皮渲染参数。

use crate::CpuOnionFrame;

/// 单音轨洋葱皮 cull 候选区间（文档音符索引半开区间 `[lo, hi)`）。
///
/// 由 UI 侧按「文档每轨按 `start_tick` 有序 + 视口 tick 窗口 + 每轨最大音长」
/// 计算；渲染线程按段表偏移映射到全局实例索引，只对候选区间分发 compute cull。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OnionTrackCullRange {
    /// 文档音轨 id（0 基；段表按同一 id 关联）
    pub track_id: u32,
    /// 轨道内起始音符索引（含）
    pub lo: u32,
    /// 轨道内结束音符索引（不含）
    pub hi: u32,
}

/// 洋葱皮 cull 范围裁剪计划（UI 线程 → 渲染线程，随 [`OnionParams`] 下发）。
///
/// 语义：
/// - `enabled == false`（默认）：渲染侧保持旧的全量 chunk cull，行为零变化；
/// - `enabled == true` 且 `data_seq` 等于渲染线程已应用的洋葱皮数据消息序号：
///   只对 `tracks` 列出的轨道候选区间分发 cull；未列出的轨道视为不可见整轨跳过；
/// - 序号不匹配 / 流式会话进行中 / 列表与段表不一致：渲染侧保守退回全量 cull。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OnionCullPlan {
    /// UI 侧洋葱皮数据消息发送序号快照（`WgpuRenderThread::onion_mutation_seq`）。
    ///
    /// 渲染线程本地维护已消费消息计数，只有严格相等才启用裁剪计划——保证
    /// 计划中的音符索引与 GPU 缓冲/段表处于同一数据版本。
    pub data_seq: u64,
    /// 是否启用候选区间裁剪（默认 `false` = 旧全量 cull）
    pub enabled: bool,
    /// 可见音轨的候选实例区间（按 `track_id` 升序；空区间可省略）
    pub tracks: Vec<OnionTrackCullRange>,
}

/// 洋葱皮渲染参数：CPU 叠加帧、后端开关与全局显隐。
#[derive(Debug, Clone, Default)]
pub struct OnionParams {
    /// CPU 洋葱皮透明叠加层（B 方案：画在 GPU 当前轨之前）。
    ///
    /// `Some(frame)` 时渲染线程先把 CPU 光栅结果上传为 sRGB 纹理，再在
    /// **背景网格之后、GPU 洋葱皮与当前轨音符之前**绘制一个屏幕空间四边形；
    /// `None`（默认）时完全不走这段代码，渲染行为零变化。
    ///
    /// 语义与约束：
    /// - `frame` 的矩形为**物理像素**（调用方负责 DPI 换算，本层不做缩放）；
    /// - 仅横向钢琴卷帘生效：走带模式在渲染通道开头提前返回，不会绘制；
    /// - 需要 depth attachment 的 UI 通道（管线携带只读 `DEPTH_FORMAT` 状态），
    ///   无 depth 的视频导出通道本步不接；
    /// - 帧内容变化（`version` 递增）的调用方应同时置位
    ///   `RenderParams::content_dirty`，否则 UI 线程可能跳过本帧的 present 等待。
    pub frame: Option<CpuOnionFrame>,
    /// CPU 洋葱皮后端是否生效（Host：`OnionSkinBackend::Cpu`）。
    ///
    /// 仅作渲染侧的行为开关，默认 `false`（GPU 后端，行为零变化）：
    /// - `true` 时**跳过** hires 贴图瀑布流叠加层（半废稿：CPU 叠加层已负责
    ///   非当前轨的洋葱皮，重复叠加会和 CPU 帧互相遮挡、且白付采样成本）；
    /// - `false` 时保持原绘制顺序（贴图瀑布流照常绘制）。
    ///
    /// 与 [`Self::frame`] 相互独立：帧为 `None` 但本开关为 `true`
    /// （如纵向卷帘本步不生成 CPU 帧）时，洋葱皮就只是暂时缺失，不会回退到
    /// GPU 全轨数据。
    pub cpu_active: bool,
    /// 洋葱皮全局开关（工具栏按钮，默认 `false` = 关闭）。
    ///
    /// 只影响**本帧的洋葱皮叠加层**：
    /// - `true`：按原顺序绘制 hires 贴图洋葱皮层（`texture_waterfall_renderer`）；
    /// - `false`：跳过该叠加层（用户要求「关闭就彻底关闭」——高精度贴图也是洋葱皮，
    ///   只藏 GPU 实例层会留下一份幽灵贴图）。
    ///
    /// GPU 实例层的显隐走 `OnionSkinStreamMsg::SetViewState.onion_visible`（uniform），
    /// **不经过本字段**：那条路径零重传、数据常驻；本字段只用于渲染通道里的叠加层，
    /// 贴图资源同样不卸载（关闭只是不画）。
    pub visible: bool,
    /// GPU 洋葱皮 cull 范围裁剪计划（默认关闭 = 旧全量 cull）。
    ///
    /// 仅影响 compute cull 的扫描范围；深度/颜色/轨道闸门仍由原 shader 判定，
    /// 裁剪计划只是「扫描超集」——列出的区间必须覆盖所有可能可见的实例。
    ///
    /// `None` = 不裁剪；`Some(Box<..>)` 装箱保持 `RenderParams` 体积 ≤1KB
    /// （计划启用时才分配，UI 每帧通常一条；`RenderParams::default()` 零分配）。
    pub cull_plan: Option<Box<OnionCullPlan>>,
}
