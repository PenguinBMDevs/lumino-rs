//! 事件列表纯格式化工具：小节位置、调号、文本与各类事件详情。
//!
//! 本模块不持有状态、不做 I/O，便于单元测试直接覆盖边界输入。

use lumino_note_core::automation::AutomationTarget;

/// 五度圈大调调名表（下标 = sharps + 7，范围 -7..=7）。
const MAJOR_KEY_NAMES: [&str; 15] = [
    "Cb", "Gb", "Db", "Ab", "Eb", "Bb", "F", "C", "G", "D", "A", "E", "B", "F#", "C#",
];

/// 五度圈小调调名表（下标 = sharps + 7，范围 -7..=7）。
const MINOR_KEY_NAMES: [&str; 15] = [
    "Ab", "Eb", "Bb", "F", "C", "G", "D", "A", "E", "B", "F#", "C#", "G#", "D#", "A#",
];

/// 单个拍号分段：从 `start_tick` 起每小节 `ticks_per_bar` tick，起始小节号为 `start_bar`（1 起）。
#[derive(Debug, Clone, Copy)]
struct BarSegment {
    start_tick: u32,
    start_bar: u32,
    ticks_per_bar: u32,
}

/// 基于 PPQ 与拍号变化表的小节位置格式化器。
///
/// `time_signatures` 的分母为人类可读值（4、8，而非 2 的幂指数）；
/// 首个拍号 tick 不为 0 时自动补 `(0, 4, 4)`；重复或非递增 tick 经稳定排序后安全处理。
#[derive(Debug, Clone)]
pub struct BarLookup {
    segments: Vec<BarSegment>,
}

impl BarLookup {
    /// 构造小节查询器。
    ///
    /// * `ppq` — 每四分音符 tick 数；
    /// * `time_signatures` — `(tick, 分子, 分母)` 列表，分母为可读值（如 4、8）。
    pub fn new(ppq: u16, time_signatures: &[(u32, u8, u8)]) -> Self {
        let mut changes = time_signatures.to_vec();
        // 稳定排序：相同 tick 保留输入先后顺序，后续按「后出现者生效」去重。
        changes.sort_by_key(|&(tick, _, _)| tick);

        let mut normalized: Vec<(u32, u8, u8)> = Vec::with_capacity(changes.len() + 1);
        if changes.first().map(|&(tick, _, _)| tick) != Some(0) {
            normalized.push((0, 4, 4));
        }
        for change in changes {
            if let Some(last) = normalized.last_mut() {
                if change.0 == last.0 {
                    *last = change;
                    continue;
                }
                if change.0 < last.0 {
                    // 稳定排序后理论上不会出现；防御性跳过非递增输入。
                    continue;
                }
            }
            normalized.push(change);
        }
        if normalized.is_empty() {
            normalized.push((0, 4, 4));
        }

        let mut segments: Vec<BarSegment> = Vec::with_capacity(normalized.len());
        for (start_tick, numerator, denominator) in normalized {
            let start_bar = match segments.last() {
                None => 1,
                Some(previous) => {
                    let delta = start_tick.saturating_sub(previous.start_tick);
                    let elapsed_bars = if delta == 0 {
                        0
                    } else {
                        delta.div_ceil(previous.ticks_per_bar)
                    };
                    previous.start_bar.saturating_add(elapsed_bars)
                }
            };
            let denominator = u64::from(denominator.max(1));
            let raw_ticks_per_bar =
                (u64::from(ppq) * u64::from(numerator) * 4 / denominator).max(1);
            let ticks_per_bar = raw_ticks_per_bar.min(u64::from(u32::MAX)) as u32;
            segments.push(BarSegment {
                start_tick,
                start_bar,
                ticks_per_bar,
            });
        }
        Self { segments }
    }

    /// 把 tick 格式化为 `"小节/小节内tick"`（小节从 1 开始）。
    pub fn format(&self, tick: u32) -> String {
        let index = self
            .segments
            .partition_point(|segment| segment.start_tick <= tick)
            .saturating_sub(1);
        let Some(segment) = self.segments.get(index) else {
            return "1/0".to_string();
        };
        let delta = tick.saturating_sub(segment.start_tick);
        let bar = segment
            .start_bar
            .saturating_add(delta / segment.ticks_per_bar);
        let tick_in_bar = delta % segment.ticks_per_bar;
        format!("{bar}/{tick_in_bar}")
    }
}

/// 用项目统一的多编码探测逻辑解码 MIDI 文本字节。
pub fn decode_text(bytes: &[u8]) -> String {
    lumino_midi_model::decode_midi_text(bytes)
}

/// 返回文本元事件 `meta_type` 的显示名称。
pub fn meta_type_label(meta_type: u8) -> String {
    match meta_type {
        0x01 => "Text".to_string(),
        0x02 => "Copyright".to_string(),
        0x04 => "Instrument Name".to_string(),
        0x07 => "Cue Point".to_string(),
        0x08 => "Program Name".to_string(),
        0x09 => "Device Name".to_string(),
        other => format!("Meta 0x{other:02X}"),
    }
}

/// 格式化文本元事件详情：`"{meta_label}: {decoded}"`。
pub fn format_text_event_detail(meta_type: u8, decoded: &str) -> String {
    format!("{}: {decoded}", meta_type_label(meta_type))
}

/// 格式化音符详情。
pub fn format_note_detail(key: u8, velocity: u8, gate_ticks: u32) -> String {
    format!("key={key} vel={velocity} gate={gate_ticks}")
}

/// 格式化自动化事件详情：`"{目标显示名} = {值}"`。
pub fn format_automation_detail(target: &AutomationTarget, value: u16) -> String {
    format!("{} = {value}", target.display_name())
}

/// 格式化音色切换详情（通道显示为 1 起）。
pub fn format_program_change_detail(program: u8, channel: u8) -> String {
    format!("program={program} ch={}", u32::from(channel) + 1)
}

/// 格式化速度详情。
pub fn format_tempo_detail(bpm: f32) -> String {
    format!("{bpm:.2} BPM")
}

/// 格式化拍号详情。
pub fn format_time_signature_detail(numerator: u8, denominator: u8) -> String {
    format!("{numerator}/{denominator}")
}

/// 按五度圈把 `(升降号数, 是否小调)` 格式化为 English 调名。
///
/// 超出 `-7..=7` 的升降号数按五度圈极限钳制，保证显示为合法调名且不 panic。
pub fn format_key_signature(sharps: i8, is_minor: bool) -> String {
    let index = usize::try_from(i16::from(sharps.clamp(-7, 7)) + 7).unwrap_or(7);
    let tonic = if is_minor {
        MINOR_KEY_NAMES.get(index).copied().unwrap_or("A")
    } else {
        MAJOR_KEY_NAMES.get(index).copied().unwrap_or("C")
    };
    if is_minor {
        format!("{tonic} minor")
    } else {
        format!("{tonic} major")
    }
}
