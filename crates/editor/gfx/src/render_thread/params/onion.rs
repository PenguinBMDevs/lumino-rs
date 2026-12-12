//! 洋葱皮渲染参数。

use crate::CpuOnionFrame;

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
}
