//! 卷帘布局开关。

/// 卷帘布局开关。
#[derive(Debug, Clone, Copy, Default)]
pub struct RollLayout {
    /// 纵向卷帘模式：网格与音符使用转置着色器
    /// （复用同 MIDI GPU 数据，瀑布流风格纵向流动）。
    pub vertical: bool,
    /// egui 叠加层接管卷帘骨架（键盘 / 标尺）时，gfx 只画网格线与音符：
    /// 网格绘制的裁剪区去掉键盘列与标尺行，标尺实例也不再提交。
    pub skip_chrome: bool,
}
