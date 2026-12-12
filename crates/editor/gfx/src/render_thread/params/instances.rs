//! GPU 实例列表。

use crate::{CcBarInstance, NoteInstance, RulerTickInstance};

/// 一帧提交给 GPU 的实例列表集合。
#[derive(Debug, Clone, Default)]
pub struct RenderInstances {
    /// 音符实例
    pub notes: Vec<NoteInstance>,
    /// 标尺刻度实例
    pub ruler_ticks: Vec<RulerTickInstance>,
    /// CC 柱状条实例（力度面板所有模式：Velocity/CC/Bend）
    pub cc_bars: Vec<CcBarInstance>,
}
