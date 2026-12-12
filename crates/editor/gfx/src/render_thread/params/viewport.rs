//! 视口与卷帘几何参数。

/// 视口与卷帘几何：屏幕映射、滚动缩放、键盘/标尺尺寸与键范围。
#[derive(Debug, Clone, Copy)]
pub struct ViewportParams {
    /// 物理视口大小
    pub size: (u32, u32),
    /// 逻辑视口大小
    pub logical_size: (f32, f32),
    /// 缩放因子
    pub scale_factor: f32,
    /// 滚动位置 (x, y)
    pub scroll: (f32, f32),
    /// 缩放 (x, y)
    pub zoom: (f32, f32),
    /// 键盘宽度
    pub keyboard_width: f32,
    /// 标尺高度
    pub ruler_height: f32,
    /// Canvas 偏移
    pub canvas_offset: (f32, f32),
    /// Canvas 大小
    pub canvas_size: (f32, f32),
    /// 最大键索引 (visible_key_count - 1)
    pub max_key_index: f32,
}

impl Default for ViewportParams {
    fn default() -> Self {
        Self {
            size: (800, 600),
            logical_size: (800.0, 600.0),
            scale_factor: 1.0,
            scroll: (0.0, 0.0),
            zoom: (0.1, 20.0),
            keyboard_width: 60.0,
            ruler_height: 30.0,
            canvas_offset: (0.0, 0.0),
            canvas_size: (800.0, 600.0),
            max_key_index: 127.0,
        }
    }
}
