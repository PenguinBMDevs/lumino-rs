//! 共享自动化值类型
//!
//! 从 `lumino-note-core` 上移的自动化值类型，统一描述 CC、PitchBend、RPN、NRPN
//! 等可自动化参数的标识与段插值形状，并支持 Step / Curve 两种插值形状。
//! `AutomationEdit` 编辑操作见 `edit` 子模块。

pub mod edit;

pub use edit::AutomationEdit;

use serde::{Deserialize, Serialize};

/// 弯音 14-bit 范围中心值
///
/// MIDI Pitch Bend 值范围为 0–16383，中心（无弯音）为 8192。
/// 对应键盘编辑器中的有符号范围 -8192..+8191。
pub const PITCH_BEND_CENTER: i16 = 8192;

/// 段插值形状：描述从一个事件到下一个事件的过渡方式。
///
/// 存储在每个事件的 `shape` 字段上，描述"从本事件开始"的线段的插值方式。
/// 最后一个事件的 shape 无实际作用（后面没有线段）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SegmentShape {
    /// 离散：保持当前值直到下个事件才瞬间跳变。与 MIDI CC 原生语义一致。
    Step,
    /// 曲线：`tension` 控制曲线弯曲方向与程度
    /// （`0` 等价于直线，`> 0` 慢起快落，`< 0` 快起慢落）。
    Curve {
        /// 曲线张力，范围 -127..=127。
        tension: i8,
    },
}

impl Default for SegmentShape {
    /// MIDI 导入与未指定时的默认值。Step 与 MIDI CC 原生语义一致。
    fn default() -> Self {
        SegmentShape::Step
    }
}

impl SegmentShape {
    /// 在归一化进度 `t ∈ [0, 1]` 上计算插值因子 `f ∈ [0, 1]`。
    /// 实际值 = v1 + (v2 - v1) * f。
    #[inline]
    pub fn interpolate(self, normalized_t: f32) -> f32 {
        debug_assert!(
            (0.0..=1.0).contains(&normalized_t),
            "interpolate t out of range: {normalized_t}"
        );
        let t = normalized_t.clamp(0.0, 1.0);
        match self {
            SegmentShape::Step => 0.0,
            SegmentShape::Curve { tension } => {
                let tension_norm = (tension as f32) / 127.0; // [-1, 1]
                if tension_norm >= 0.0 {
                    // 慢起快落: 线性 → x²
                    (1.0 - tension_norm) * t + tension_norm * t * t
                } else {
                    // 快起慢落: 线性 → 1 - (1-x)²
                    let tension_norm = -tension_norm;
                    (1.0 - tension_norm) * t + tension_norm * (1.0 - (1.0 - t).powi(2))
                }
            }
        }
    }
}

/// 可自动化参数的标识。
///
/// 这是所有自动化数据的统一键 —— CC、PitchBend、RPN、NRPN 等。
/// 每个 variant 映射到一条按 tick 排序的 `(tick, value)` 事件 lane。
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum AutomationTarget {
    /// MIDI CC 0–127。
    CC {
        /// 控制器编号（0–127）。
        controller: u8,
    },
    /// MIDI Pitch Bend (0–16383, 中心 8192)。
    PitchBend,
    /// RPN (Registered Parameter Number)，14-bit 参数地址 0–16383。
    Rpn {
        /// RPN 参数地址（0–16383）。
        parameter: u16,
    },
    /// NRPN (Non-Registered Parameter Number)，14-bit 参数地址 0–16383。
    Nrpn {
        /// NRPN 参数地址（0–16383）。
        parameter: u16,
    },
}

impl AutomationTarget {
    /// 该目标是否使用完整的 14-bit 范围 (0–16383)。
    ///
    /// RPN 0 (Pitch Bend Sensitivity) 与 RPN 2 (Coarse Tune) 为 7-bit 值 (0–127)。
    /// 只有 RPN 1 (Fine Tune) 是 14-bit。
    pub fn is_14bit(&self) -> bool {
        matches!(
            self,
            AutomationTarget::PitchBend
                | AutomationTarget::Rpn { parameter: 1 }
                | AutomationTarget::Nrpn { .. }
        )
    }

    /// 该目标的原始最大值（用于将数值归一化为面板高度）。
    pub fn max_value(&self) -> u16 {
        match self {
            AutomationTarget::CC { .. } => 127,
            AutomationTarget::PitchBend => 16383,
            AutomationTarget::Rpn { parameter } => match parameter {
                0 => 127,   // Pitch Bend Sensitivity (semitones)
                2 => 127,   // Coarse Tune (semitones, -64..+63 stored as 0..127)
                _ => 16383, // Fine Tune (14-bit)
            },
            AutomationTarget::Nrpn { .. } => 16383,
        }
    }

    /// 该目标可编辑值的完整范围 `(min, max)`（供事件列表行编辑做范围钳制/校验）。
    ///
    /// 与 [`Self::max_value`] 同口径：所有目标的最小值恒为 `0`，最大值即
    /// `max_value()` 的返回值；其中 CC 分支统一委托 [`cc_value_range`]（恒
    /// `(0, 127)`），便于日后若出现 CC 特例在此收口、上下游只读本函数。
    pub fn value_range(&self) -> (u16, u16) {
        match self {
            AutomationTarget::CC { controller } => cc_value_range(*controller),
            _ => (0, self.max_value()),
        }
    }

    /// 默认值 / 中心值（用于绘制参考线）。
    pub fn default_value(&self) -> u16 {
        match self {
            AutomationTarget::CC { controller } => match controller {
                10 | 71 | 72 | 73 | 74 => 64,
                _ => 0,
            },
            AutomationTarget::PitchBend => PITCH_BEND_CENTER as u16,
            AutomationTarget::Rpn { parameter } => match parameter {
                0 => 2,                        // Pitch Bend Sensitivity (2 semitones)
                1 => PITCH_BEND_CENTER as u16, // Fine Tune (center of 14-bit range)
                _ => 0,
            },
            AutomationTarget::Nrpn { .. } => 0,
        }
    }

    /// 该目标是否有非零中心线（PitchBend、Fine Tune 等）。
    pub fn has_center_line(&self) -> bool {
        matches!(
            self,
            AutomationTarget::PitchBend
                | AutomationTarget::Rpn { parameter: 1 }
                | AutomationTarget::CC { controller: 10 }
                | AutomationTarget::CC { controller: 71 }
                | AutomationTarget::CC { controller: 72 }
                | AutomationTarget::CC { controller: 73 }
                | AutomationTarget::CC { controller: 74 }
        )
    }

    /// 编辑器新建事件时本目标默认采用的插值形状。
    ///
    /// - 开关类 CC（Sustain/Sostenuto/Soft/Legato/Portamento）默认 `Step`
    /// - 其他连续量（Volume/Pan/PB/FineTune/...）默认 `Curve { tension: 0 }`（=直线）
    /// - MIDI 导入时一律使用 `Step`（保留 MIDI 原生语义）
    pub fn default_shape(&self) -> SegmentShape {
        match self {
            AutomationTarget::CC { controller } => match controller {
                64..=68 => SegmentShape::Step,
                _ => SegmentShape::Curve { tension: 0 },
            },
            AutomationTarget::PitchBend => SegmentShape::Curve { tension: 0 },
            AutomationTarget::Rpn { parameter: _ } => SegmentShape::Curve { tension: 0 },
            AutomationTarget::Nrpn { parameter: _ } => SegmentShape::Curve { tension: 0 },
        }
    }

    /// 人类可读显示名称（用于下拉框）。
    pub fn display_name(&self) -> String {
        match self {
            AutomationTarget::CC { controller } => {
                let name = cc_name(*controller);
                if name.is_empty() {
                    format!("CC {}", controller)
                } else {
                    format!("CC {} ({})", controller, name)
                }
            }
            AutomationTarget::PitchBend => "Pitch Bend".into(),
            AutomationTarget::Rpn { parameter } => match parameter {
                0 => "PB Sensitivity (RPN 0)".into(),
                1 => "Fine Tune (RPN 1)".into(),
                2 => "Coarse Tune (RPN 2)".into(),
                _ => format!("RPN {}", parameter),
            },
            AutomationTarget::Nrpn { parameter } => {
                format!("NRPN {}", parameter)
            }
        }
    }
}

/// 某个 MIDI 控制器的可编辑值域 `(min, max)`。
///
/// 依据：MIDI CC 的数据字节恒为 7-bit，线上值域始终是 `0..=127`，与控制器
/// 编号无关。开关型 CC（例如 CC64 以 `>= 64` 判踏板按下）是下游的语义
/// 解释，不改变线上值域；CC0/CC32、CC6/CC38 等 14-bit 字节对也是每字节
/// 独立 `0..=127`，两字节拼合的范围由上层解释、本函数不负责。
///
/// 参数 `controller` 保留以备未来若有特例在此收口，当前所有编号均返回
/// `(0, 127)`。
pub fn cc_value_range(controller: u8) -> (u16, u16) {
    let _ = controller;
    (0, 127)
}

/// 通用 MIDI CC 名称（标准 GM/GS 分配）。
fn cc_name(cc: u8) -> &'static str {
    match cc {
        0 => "Bank Select MSB",
        1 => "Mod Wheel",
        2 => "Breath",
        4 => "Foot",
        5 => "Portamento Time",
        6 => "Data Entry MSB",
        7 => "Volume",
        8 => "Balance",
        10 => "Pan",
        11 => "Expression",
        32 => "Bank Select LSB",
        38 => "Data Entry LSB",
        64 => "Sustain",
        65 => "Portamento",
        66 => "Sostenuto",
        67 => "Soft Pedal",
        68 => "Legato",
        71 => "Resonance",
        72 => "Release",
        73 => "Attack",
        74 => "Cutoff",
        84 => "Portamento Control",
        91 => "Reverb",
        92 => "Tremolo",
        93 => "Chorus",
        94 => "Detune",
        95 => "Phaser",
        100 => "RPN LSB",
        101 => "RPN MSB",
        _ => "",
    }
}

#[cfg(test)]
mod tests {
    use super::{AutomationTarget, cc_value_range};

    /// 值域表口径：CC 恒 `(0, 127)`、PitchBend 与 14-bit RPN/NRPN 为 `(0, 16383)`、
    /// 7-bit 的 RPN 0 为 `(0, 127)`（与 `max_value` 同口径、最小值恒 0）。
    #[test]
    fn test_cc_and_target_value_ranges() {
        for cc in [0u8, 7, 64, 127] {
            assert_eq!(
                cc_value_range(cc),
                (0, 127),
                "CC {cc} 的值域应恒为 (0, 127)"
            );
        }
        assert_eq!(
            AutomationTarget::CC { controller: 7 }.value_range(),
            (0, 127),
            "CC 7 (Volume) 的目标值域应为 (0, 127)"
        );
        assert_eq!(
            AutomationTarget::PitchBend.value_range(),
            (0, 16383),
            "PitchBend 的目标值域应为 (0, 16383)"
        );
        assert_eq!(
            AutomationTarget::Rpn { parameter: 0 }.value_range(),
            (0, 127),
            "RPN 0 (PB Sensitivity) 的目标值域应为 (0, 127)"
        );
        assert_eq!(
            AutomationTarget::Rpn { parameter: 1 }.value_range(),
            (0, 16383),
            "RPN 1 (Fine Tune) 的目标值域应为 (0, 16383)"
        );
        assert_eq!(
            AutomationTarget::Nrpn { parameter: 5 }.value_range(),
            (0, 16383),
            "NRPN 的目标值域应为 (0, 16383)"
        );
    }
}
