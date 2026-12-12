//! 渲染颜色参数。

/// 网格 / 卷帘 / 标尺共用的颜色集合。
///
/// 除 `background` 外，其余均为**线性空间**分量（主题色需先转线性），
/// 与 `GridColors` 的命名保持一致，避免 UI 与 gfx 两侧各起一套字段名。
#[derive(Debug, Clone, Copy)]
pub struct RenderColors {
    /// 清屏 / 背景色（f64，供 wgpu `clear_color`）
    pub background: [f64; 4],
    /// 网格背景色
    pub bg: [f32; 4],
    /// 黑键区域背景色（RGBA）
    pub bg_black_key: [f32; 4],
    /// 小节线颜色（RGBA）
    pub bar_line: [f32; 4],
    /// 拍子线颜色（RGBA）
    pub beat_line: [f32; 4],
    /// 半拍线颜色（RGBA）
    pub half_beat_line: [f32; 4],
    /// 细分网格线颜色（RGBA）
    pub grid_line: [f32; 4],
    /// 琴键分隔线颜色（RGBA）
    pub key_line: [f32; 4],
}

impl Default for RenderColors {
    fn default() -> Self {
        Self {
            background: [0.1, 0.1, 0.1, 1.0],
            bg: [0.1, 0.1, 0.1, 1.0],
            bg_black_key: [0.07, 0.07, 0.07, 1.0],
            bar_line: [0.3, 0.3, 0.3, 1.0],
            beat_line: [0.2, 0.2, 0.2, 1.0],
            half_beat_line: [0.15, 0.15, 0.15, 1.0],
            grid_line: [0.15, 0.15, 0.15, 1.0],
            key_line: [0.4, 0.4, 0.4, 1.0],
        }
    }
}
