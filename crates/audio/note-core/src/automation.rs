//! 自动化/控制器数据模型
//!
//! 从 yinhe 项目移植的 AutomationLane 数据模型，统一描述 CC、PitchBend、RPN、NRPN
//! 等可自动化参数的时序事件，并支持 Step / Curve 两种插值形状。
//!
//! 贝塞尔曲线几何（控制柄重算、插值求值、密集采样）见 [`curve`] 子模块；
//! `SegmentShape`、`AutomationTarget`、`AutomationEdit` 等共享自动化值类型定义
//! 上移到 `lumino-core`，此处仅 re-export 保持原路径不变。

pub mod curve;
mod midi_cc;
#[cfg(test)]
mod tests;

pub use lumino_core::automation::{AutomationEdit, AutomationTarget, SegmentShape};

use serde::{Deserialize, Serialize};

/// 单个自动化事件：某个时间点的值。
///
/// channel 与 track 不存储在此，由所属的 `AutomationLane` 隐含。
///
/// 事件带贝塞尔控制柄（与卷帘曲线工具的 `BezierAnchor` 同构）：
/// - `handles_auto = true`（默认）：柄由 `AutomationLane::recompute_auto_handles`
///   自动维护（取相邻段方向 1/3 = 三次贝塞尔精确直线），段外观为直线；
/// - 用户拖动控制柄后标记自定义（`handles_auto = false`），段按实际柄弯曲。
///
/// 旧数据（无柄字段）反序列化时自动回退为自动柄，语义不变。
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct AutomationEvent {
    /// tick 位置（MIDI 脉冲）。
    pub tick: u32,
    /// 原始值。范围取决于目标（0–127 for CC, 0–16383 for PB 等）。
    pub value: u16,
    /// 描述"从本事件到下一事件"的插值形状。
    #[serde(default)]
    pub shape: SegmentShape,
    /// 出向控制柄偏移（相对 tick/value，控制"到下一事件"的贝塞尔段）。
    #[serde(default)]
    pub out_handle: (f32, f32),
    /// 入向控制柄偏移（相对 tick/value，控制"来自上一事件"的贝塞尔段）。
    #[serde(default)]
    pub in_handle: (f32, f32),
    /// 控制柄是否自动维护（未被用户自定义）：`true` 时重算覆盖柄为直线。
    #[serde(default = "default_true")]
    pub handles_auto: bool,
}

impl Default for AutomationEvent {
    /// 默认事件为自动柄（直线段语义），与 `AutomationEvent::new` 一致。
    fn default() -> Self {
        Self::new(0, 0, SegmentShape::default())
    }
}

fn default_true() -> bool {
    true
}

impl AutomationEvent {
    /// 构造事件（控制柄自动维护，偏移为 0——由 lane 重算填充）。
    pub fn new(tick: u32, value: u16, shape: SegmentShape) -> Self {
        Self {
            tick,
            value,
            shape,
            out_handle: (0.0, 0.0),
            in_handle: (0.0, 0.0),
            handles_auto: true,
        }
    }

    /// 构造一个使用目标默认 shape 的事件。
    pub fn with_default_shape(tick: u32, value: u16, target: &AutomationTarget) -> Self {
        Self::new(tick, value, target.default_shape())
    }

    /// 出向控制柄绝对坐标（逻辑坐标：tick, value）。
    pub fn out_handle_abs(&self) -> (f32, f32) {
        (
            self.tick as f32 + self.out_handle.0,
            self.value as f32 + self.out_handle.1,
        )
    }

    /// 入向控制柄绝对坐标（逻辑坐标：tick, value）。
    pub fn in_handle_abs(&self) -> (f32, f32) {
        (
            self.tick as f32 + self.in_handle.0,
            self.value as f32 + self.in_handle.1,
        )
    }

    /// 设置出向控制柄（标记为自定义，不再自动维护）。
    ///
    /// **钳制规则**：出向柄的 tick 偏移不允许 < 0（不能越过锚点垂直切线），
    /// 防止贝塞尔曲线回环——回环会导致同一 tick 区间内曲线上下往返
    /// （视觉多条弯音曲线、播放弯音错乱）。
    pub fn set_out_handle(&mut self, offset: (f32, f32)) {
        self.out_handle = (offset.0.max(0.0), offset.1);
        self.handles_auto = false;
    }

    /// 设置入向控制柄（标记为自定义，不再自动维护）。
    ///
    /// **钳制规则**：入向柄的 tick 偏移不允许 > 0（不能越过锚点垂直切线），
    /// 防止贝塞尔曲线回环（同 [`AutomationEvent::set_out_handle`]）。
    pub fn set_in_handle(&mut self, offset: (f32, f32)) {
        self.in_handle = (offset.0.min(0.0), offset.1);
        self.handles_auto = false;
    }
}

/// 某个 track 上某个参数的一条有序自动化事件 lane。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AutomationLane {
    /// 自动化目标（参数标识），标识这条 lane 控制的 MIDI 参数。
    pub target: AutomationTarget,
    /// 音轨索引（与 `EditorData.current_track` 等对应）。
    pub track: u16,
    /// MIDI 通道号（0-15）。从 MIDI 文件导入时保留原始通道，
    /// 用户新建事件时默认为 0。
    pub channel: u8,
    /// 按 tick 排序的事件列表。
    pub events: Vec<AutomationEvent>,
}

impl AutomationLane {
    /// 返回 tick 落在 `[start_tick, end_tick)` 范围内的事件切片。
    pub fn events_in_range(&self, start_tick: u32, end_tick: u32) -> &[AutomationEvent] {
        let start_idx = self.events.partition_point(|e| e.tick < start_tick);
        let end_idx = self.events.partition_point(|e| e.tick < end_tick);
        &self.events[start_idx..end_idx]
    }

    /// Chase：找到 `target_tick` 之前的最后一个事件值。
    ///
    /// 若之前无事件则返回 `None`。
    pub fn chase_value(&self, target_tick: u32) -> Option<u16> {
        let idx = self.events.partition_point(|e| e.tick < target_tick);
        if idx > 0 {
            Some(self.events[idx - 1].value)
        } else {
            None
        }
    }

    /// 用事件 tick/value/shape 计算一个稳定的哈希值，用于渲染缓存键。
    pub fn content_hash(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        self.track.hash(&mut hasher);
        self.channel.hash(&mut hasher);
        self.target.hash(&mut hasher);
        self.events.len().hash(&mut hasher);
        for event in &self.events {
            event.tick.hash(&mut hasher);
            event.value.hash(&mut hasher);
            match event.shape {
                SegmentShape::Step => 0u8.hash(&mut hasher),
                SegmentShape::Curve { tension } => {
                    1u8.hash(&mut hasher);
                    tension.hash(&mut hasher);
                }
            }
        }
        hasher.finish()
    }
}
