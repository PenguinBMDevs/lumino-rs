//! 格式化函数 — 按语言格式化音符精度、附点类型、配置枚举等显示名称

use crate::types::Language;
use crate::{DotType, NotePrecision};

/// 获取音符精度名称（按语言）
pub fn note_precision_name(precision: NotePrecision, lang: Language) -> &'static str {
    match lang {
        Language::ZhCn => match precision {
            NotePrecision::Whole => "全音符",
            NotePrecision::Half => "二分音符",
            NotePrecision::Quarter => "四分音符",
            NotePrecision::Eighth => "八分音符",
            NotePrecision::Sixteenth => "十六分音符",
            NotePrecision::ThirtySecond => "三十二分音符",
            NotePrecision::SixtyFourth => "六十四分音符",
            NotePrecision::OneTwentyEighth => "128分音符",
            NotePrecision::Custom => "自定义",
        },
        Language::EnUs => match precision {
            NotePrecision::Whole => "Whole Note",
            NotePrecision::Half => "Half Note",
            NotePrecision::Quarter => "Quarter Note",
            NotePrecision::Eighth => "Eighth Note",
            NotePrecision::Sixteenth => "Sixteenth Note",
            NotePrecision::ThirtySecond => "32nd Note",
            NotePrecision::SixtyFourth => "64th Note",
            NotePrecision::OneTwentyEighth => "128th Note",
            NotePrecision::Custom => "Custom",
        },
    }
}

/// 获取附点类型名称（按语言）
///
/// 中文统一用音乐记谱术语「附点」：单附点 = `附点`，双附点 = `双附点`；
/// 不使用「符点 / 复点」等异体写法。`Tuplet` 仅表示连音选项。
pub fn dot_type_name(dot_type: DotType, lang: Language) -> &'static str {
    use crate::DotType::*;
    match lang {
        Language::ZhCn => match dot_type {
            None => "（无）",
            Tuplet => "连音",
            Single => "附点",
            Double => "双附点",
        },
        Language::EnUs => match dot_type {
            None => "(None)",
            Tuplet => "Tuplet",
            Single => "Dotted",
            Double => "Double Dotted",
        },
    }
}

/// 获取框选框模式显示名称（按语言）
pub fn selection_box_mode_name(
    mode: crate::storage::config::SelectionBoxMode,
    lang: Language,
) -> &'static str {
    use crate::storage::config::SelectionBoxMode::*;
    match lang {
        Language::ZhCn => match mode {
            Direct => "直接跟随",
            Spring => "弹簧动画",
        },
        Language::EnUs => match mode {
            Direct => "Direct",
            Spring => "Spring Animation",
        },
    }
}

/// 获取橡皮擦行为显示名称（按语言）
pub fn eraser_behavior_name(
    behavior: crate::storage::config::EraserBehavior,
    lang: Language,
) -> &'static str {
    use crate::storage::config::EraserBehavior::*;
    match lang {
        Language::ZhCn => match behavior {
            Default => "默认 (Shift+拖动框选)",
            DirectSelect => "直接框选 (无需Shift)",
        },
        Language::EnUs => match behavior {
            Default => "Default (Shift+drag)",
            DirectSelect => "Direct Select (no Shift)",
        },
    }
}

/// 获取音轨添加行为显示名称（按语言）
pub fn track_add_behavior_name(
    behavior: crate::storage::config::TrackAddBehavior,
    lang: Language,
) -> &'static str {
    use crate::storage::config::TrackAddBehavior::*;
    match lang {
        Language::ZhCn => match behavior {
            AutoSwitch => "自动跳转到新音轨",
            StayCurrent => "保持当前音轨",
        },
        Language::EnUs => match behavior {
            AutoSwitch => "Auto-switch to new track",
            StayCurrent => "Stay on current track",
        },
    }
}

/// 获取合成器后端显示名称（按语言）
pub fn synth_backend_name(
    backend: crate::storage::config::SynthBackend,
    lang: Language,
) -> &'static str {
    use crate::storage::config::SynthBackend::*;
    match lang {
        Language::ZhCn => match backend {
            XSynth => "内置",
            Lgs => "LGS (GPU)",
            Kdmapi => "KDMAPI",
            Maestro => "Maestro",
            System => "系统 MIDI",
            crate::storage::config::SynthBackend::None => "无 (None)",
        },
        Language::EnUs => match backend {
            XSynth => "Built-in",
            Lgs => "LGS (GPU)",
            Kdmapi => "KDMAPI",
            Maestro => "Maestro",
            System => "System MIDI",
            crate::storage::config::SynthBackend::None => "None",
        },
    }
}

/// 千分位格式化：`1234567` → `"1,234,567"`（UI-015 音符总量显示）。
pub fn format_thousands(n: u64) -> String {
    let s = n.to_string();
    let bytes = s.as_bytes();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, b) in bytes.iter().enumerate() {
        if i > 0 && (bytes.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(*b as char);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::format_thousands;
    use super::{Language, dot_type_name};
    use crate::DotType;

    #[test]
    fn test_dot_type_names_use_attached_dot_terms() {
        assert_eq!(dot_type_name(DotType::Tuplet, Language::ZhCn), "连音");
        assert_eq!(dot_type_name(DotType::Single, Language::ZhCn), "附点");
        assert_eq!(dot_type_name(DotType::Double, Language::ZhCn), "双附点");
        assert_eq!(dot_type_name(DotType::Single, Language::EnUs), "Dotted");
        assert_eq!(
            dot_type_name(DotType::Double, Language::EnUs),
            "Double Dotted"
        );
    }

    #[test]
    fn test_format_thousands() {
        assert_eq!(format_thousands(0), "0");
        assert_eq!(format_thousands(999), "999");
        assert_eq!(format_thousands(1000), "1,000");
        assert_eq!(format_thousands(1234567), "1,234,567");
        assert_eq!(format_thousands(18_906_416), "18,906,416");
    }
}
