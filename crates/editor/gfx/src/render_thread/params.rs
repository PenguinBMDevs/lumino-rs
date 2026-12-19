mod arrangement;
mod colors;
mod export;
mod instances;
mod layout;
mod onion;
mod time_base;
mod toggles;
mod viewport;

pub use arrangement::{ArrangementLodPlan, ArrangementNotePlan, ArrangementParams};
pub use colors::RenderColors;
pub use export::{VideoExportParams, VideoExportStyle};
pub use instances::RenderInstances;
pub use layout::RollLayout;
pub use onion::{OnionCullPlan, OnionParams, OnionTrackCullRange};
pub use time_base::TimeBaseParams;
pub use toggles::RenderToggles;
pub use viewport::ViewportParams;

/// 渲染参数 - 从 UI 线程传递到 WGPU 线程
#[derive(Debug, Clone)]
pub struct RenderParams {
    /// 视口与卷帘几何（屏幕映射、滚动缩放、键盘/标尺尺寸与键范围）
    pub viewport: ViewportParams,
    /// 网格 / 卷帘 / 标尺颜色集合
    pub colors: RenderColors,
    /// GPU 实例列表（音符 / 标尺刻度 / CC 柱）
    pub instances: RenderInstances,
    /// 时间基（PPQ / 每小节与每拍 tick 数 / 拍号变化）
    pub time_base: TimeBaseParams,
    /// 走带视图渲染参数（覆盖层/泳道映射/uniform）
    pub arrangement: ArrangementParams,
    /// 力度面板区域 (x, y, width, height) — 屏幕坐标，用于 scissor
    pub velocity_panel_rect: Option<(f32, f32, f32, f32)>,
    /// 视频导出专属参数（预览路径不读取；风格三选一 + 瀑布流/MIDITrail uniforms）
    pub video_export: VideoExportParams,
    /// 卷帘布局开关
    pub layout: RollLayout,
    /// 渲染路径开关
    pub toggles: RenderToggles,
    /// 本帧是否携带「必须在 present 前立即可见」的内容变化。
    ///
    /// 语义（2026-10-01 滚动拖拽全程卡顿修复）：
    /// - `true`：音符编辑增量 / 洋葱皮重传 / 预览音符 / 走带覆盖层 / CC 柱 /
    ///   视口尺寸变化（离屏纹理重建）等——UI 线程 present 前必须
    ///   [`crate::WgpuRenderThread::wait_for_frame`]，否则会拷到未含本次内容的
    ///   旧离屏帧，即「音符放置后不立即显示」竞态。
    /// - `false`：纯视口变化帧（拖拽滚动/缩放）——UI 线程跳过 `wait_for_frame`，
    ///   直接 present 最近完成的离屏纹理，画面最多落后一帧，数据正确性不受影响。
    ///
    /// 默认 `true`：未知调用方（视频导出 / 测试）走保守的等待路径。
    pub content_dirty: bool,
    /// 洋葱皮渲染参数（CPU 叠加帧 / 后端开关 / 全局显隐）
    pub onion: OnionParams,
}

impl Default for RenderParams {
    fn default() -> Self {
        Self {
            viewport: ViewportParams::default(),
            colors: RenderColors::default(),
            instances: RenderInstances::default(),
            time_base: TimeBaseParams::default(),
            arrangement: ArrangementParams::default(),
            velocity_panel_rect: None,
            video_export: VideoExportParams::default(),
            layout: RollLayout::default(),
            toggles: RenderToggles::default(),
            content_dirty: true,
            onion: OnionParams::default(),
        }
    }
}

impl RenderParams {
    /// 从首个拍号推导 `(每小节 tick 数, 每拍 tick 数)`（背景 shader 用）。
    ///
    /// 变化拍号由 CPU 标尺实例处理，这里只给背景网格一个恒定刻度。
    pub fn ticks_from_first_time_signature(
        ppq: f32,
        time_signatures: &[(u32, u8, u8)],
    ) -> (u32, u32) {
        let (_, numerator, denominator) = time_signatures.first().copied().unwrap_or((0, 4, 4));
        let beat_ticks = ppq * 4.0 / denominator.max(1) as f32;
        let measure_ticks = beat_ticks * numerator.max(1) as f32;
        (measure_ticks as u32, beat_ticks as u32)
    }
}
