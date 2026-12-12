//! 时间基参数。

/// 时间基：PPQ、每小节/每拍 tick 数与拍号变化。
#[derive(Debug, Clone)]
pub struct TimeBaseParams {
    /// 分辨率（Pulses Per Quarter note）
    pub ppq: f32,
    /// 每小节 tick 数
    pub ticks_per_measure: u32,
    /// 每拍 tick 数
    pub ticks_per_beat: u32,
    /// 拍号变化列表 (tick, 分子, 分母)
    pub time_signatures: Vec<(u32, u8, u8)>,
}

impl Default for TimeBaseParams {
    fn default() -> Self {
        Self {
            ppq: 1920.0,
            ticks_per_measure: 7680,
            ticks_per_beat: 1920,
            time_signatures: vec![(0, 4, 4)],
        }
    }
}
