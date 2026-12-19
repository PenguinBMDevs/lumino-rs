//! GS / XG / GM SysEx 解释层（REND-007）。
//!
//! 把 `MidiDocument::sys_ex` 的原始字节解释为**模态 / 复位指令**，供导出与实时两条
//! 链路共用同一份语义（与 REND-002 方案 B 的 Bank Select 约定同源）。
//!
//! 范围（用户 2026-12-11 终裁）：
//! - 识别并产出指令：GS Reset、GS Use for Rhythm Part、XG System On、GM / GM2 System On；
//! - **XG Drum Setup（逐鼓参数）整个不做**：内置合成器无逐鼓参数 API，可听化需要给
//!   xsynth fork 新增 DSP 特性（AGENTS 明令禁止）。本卡硬界限是「优先保证软解 MIDI」，
//!   硬件向能力不优先投入——该类消息落入通用忽略 + 计数桶，不设专用分支；
//! - 其余未知厂商 / 未知地址 / 坏校验和 / 截断消息一律忽略并计数，**不静默**。
//!
//! 端口语义：指令按来源轨道的 FF 21 端口作用于对应端口块（每端口 = 一台设备模型）；
//! 设备 ID 字节不做匹配（全收），避免不同厂商编号差异导致漏识别。

use crate::multi_port::effective_port;

/// 解释产出的模态 / 复位指令（Copy：导出与实时事件流按值消费）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModalityCommand {
    /// 端口块全设备复位（GS Reset / XG System On / GM On / GM2 On）。
    ///
    /// 语义为**全复位**（用户拍板方案 B）：模态回默认、控制器 / 程序 / 弯音回默认；
    /// 曲中 reset 会终止全部发声音符，这是规范行为。
    Reset {
        /// 生效端口（已按产品上限折叠，0..=[`crate::multi_port::MAX_PORTS`] - 1）。
        port: u8,
    },
    /// GS Use for Rhythm Part：把端口内某通道切为鼓 / 旋律。
    SetPercussion {
        /// 生效端口（已折叠）。
        port: u8,
        /// 端口内通道（0..16）。
        channel: u8,
        /// `true` = 鼓 / SFX，`false` = 旋律。
        on: bool,
    },
}

/// 忽略原因分类（计数桶；未知消息不静默丢弃）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IgnoreReason {
    /// 不是完整的 SysEx 帧（未以 `F0` 开头或未以 `F7` 结尾）。
    NotSysEx,
    /// 以 `F0` 开头但长度不足以承载目标消息体。
    Truncated,
    /// 厂商 ID 不在支持集合（Roland `41` / Yamaha `43` / Universal `7E`）。
    UnknownVendor,
    /// 厂商内未知地址 / 子 ID（含 XG Drum Setup——整体不支持，落此桶）。
    UnknownMessage,
    /// Roland 校验和不匹配。
    BadChecksum,
}

/// 单条 SysEx 的解释结果：要么产出指令，要么给出忽略原因。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Interpreted {
    /// 产出的指令（`None` 表示被忽略）。
    pub command: Option<ModalityCommand>,
    /// 忽略原因（`command` 为 `Some` 时恒为 `None`）。
    pub ignore: Option<IgnoreReason>,
}

/// 解释单条 SysEx 字节。
///
/// `port` 为来源轨道的 FF 21 端口（u7），内部按产品上限折叠。
pub fn interpret_sys_ex(port: u8, bytes: &[u8]) -> Interpreted {
    let port = effective_port(port);
    let body = match strip_frame(bytes) {
        Ok(body) => body,
        Err(reason) => return ignored(reason),
    };
    match body[0] {
        ROLAND_ID => interpret_roland(port, body),
        YAMAHA_ID => interpret_yamaha(port, body),
        UNIVERSAL_ID => interpret_universal(port, body),
        _ => ignored(IgnoreReason::UnknownVendor),
    }
}

/// Roland 厂商 ID。
const ROLAND_ID: u8 = 0x41;
/// Yamaha 厂商 ID。
const YAMAHA_ID: u8 = 0x43;
/// Universal Non-Realtime 厂商 ID（GM / GM2 系统消息）。
const UNIVERSAL_ID: u8 = 0x7E;
/// Roland GS model ID。
const ROLAND_MODEL_GS: u8 = 0x42;
/// Roland DT1（Data Set 1）命令 ID。
const ROLAND_CMD_DT1: u8 = 0x12;
/// Yamaha XG model ID。
const YAMAHA_MODEL_XG: u8 = 0x4C;

/// 剥离 SysEx 帧：返回 `F0` 与结尾 `F7` 之间的消息体。
///
/// - 不以 `F0` 开头 → [`IgnoreReason::NotSysEx`]；
/// - 找不到结尾 `F7`（帧未结束）→ [`IgnoreReason::Truncated`]；
/// - `F7` 之后仍有字节（尾随垃圾，整帧不可信）→ [`IgnoreReason::NotSysEx`]；
/// - 消息体为空 → [`IgnoreReason::Truncated`]。
fn strip_frame(bytes: &[u8]) -> Result<&[u8], IgnoreReason> {
    if bytes.first() != Some(&0xF0) {
        return Err(IgnoreReason::NotSysEx);
    }
    let Some(end) = bytes.iter().position(|&byte| byte == 0xF7) else {
        return Err(IgnoreReason::Truncated);
    };
    if end + 1 != bytes.len() {
        return Err(IgnoreReason::NotSysEx);
    }
    let body = &bytes[1..end];
    if body.is_empty() {
        return Err(IgnoreReason::Truncated);
    }
    Ok(body)
}

/// 解释 Roland GS 消息（`41 <dev> 42 12 <addr×3> <data…> <cs>`）。
///
/// 支持：GS Reset、GS Use for Rhythm Part。其余地址落未知消息桶。
fn interpret_roland(port: u8, body: &[u8]) -> Interpreted {
    // 41 dev 42 12 + 3 地址 + ≥1 数据 + 校验和
    const MIN_LEN: usize = 9;
    if body.len() < MIN_LEN {
        return ignored(IgnoreReason::Truncated);
    }
    if body[2] != ROLAND_MODEL_GS || body[3] != ROLAND_CMD_DT1 {
        return ignored(IgnoreReason::UnknownMessage);
    }
    let addr = &body[4..7];
    let data = &body[7..body.len() - 1];
    let checksum = body[body.len() - 1];
    if !roland_checksum_ok(addr, data, checksum) {
        return ignored(IgnoreReason::BadChecksum);
    }

    // GS Reset：地址 40 00 7F，数据 00 → 端口块全复位。
    if addr == [0x40, 0x00, 0x7F] && data[0] == 0x00 {
        return applied(ModalityCommand::Reset { port });
    }
    // Use for Rhythm Part：地址 40 1p 15，p = part 号（1..=9，0 表示 10）。
    if addr[0] == 0x40 && addr[1] & 0xF0 == 0x10 && addr[2] == 0x15 {
        return roland_rhythm_part(port, addr[1] & 0x0F, data[0]);
    }
    ignored(IgnoreReason::UnknownMessage)
}

/// Roland 校验和：`Σ(addr + data + checksum) mod 128 == 0`。
fn roland_checksum_ok(addr: &[u8], data: &[u8], checksum: u8) -> bool {
    let sum = addr
        .iter()
        .chain(data.iter())
        .map(|&byte| u32::from(byte))
        .sum::<u32>()
        + u32::from(checksum);
    sum % 128 == 0
}

/// GS Use for Rhythm Part 的 part 号与数据 → 模态指令。
///
/// part 1..=9 对应通道 0..=8，part 10（地址 nibble 0）对应通道 9；
/// 数据 00 = 旋律，01 = 鼓，02 = SFX（按鼓处理），其余值落未知消息桶。
fn roland_rhythm_part(port: u8, part: u8, data: u8) -> Interpreted {
    let channel = if part == 0 { 9 } else { part - 1 };
    match data {
        0x00 => applied(ModalityCommand::SetPercussion {
            port,
            channel,
            on: false,
        }),
        0x01 | 0x02 => applied(ModalityCommand::SetPercussion {
            port,
            channel,
            on: true,
        }),
        _ => ignored(IgnoreReason::UnknownMessage),
    }
}

/// 解释 Yamaha XG 消息（`43 <dev> 4C <addr×3> <data…>`，无校验和）。
///
/// XG 地址为 3 字节（`aa bb cc`）。支持：XG System On（地址 `00 00 7E`，数据 `00`）。
/// **XG Drum Setup 整体不支持**（地址 `30 …`），与其它未知地址一并落未知消息桶。
fn interpret_yamaha(port: u8, body: &[u8]) -> Interpreted {
    // 43 dev 4C + 3 地址 + ≥1 数据
    const MIN_LEN: usize = 7;
    if body.len() < MIN_LEN {
        return ignored(IgnoreReason::Truncated);
    }
    if body[2] != YAMAHA_MODEL_XG {
        return ignored(IgnoreReason::UnknownMessage);
    }
    let addr = &body[3..6];
    let data = &body[6..];
    // XG System On：地址 00 00 7E + 数据 00 → 端口块全复位。
    if addr == [0x00, 0x00, 0x7E] && data[0] == 0x00 {
        return applied(ModalityCommand::Reset { port });
    }
    ignored(IgnoreReason::UnknownMessage)
}

/// 解释 Universal Non-Realtime 系统消息（`7E <dev> 09 <01|03>`）。
///
/// `09 01` = GM System On，`09 03` = GM2 System On，均产出端口块全复位。
fn interpret_universal(port: u8, body: &[u8]) -> Interpreted {
    const MIN_LEN: usize = 4;
    if body.len() < MIN_LEN {
        return ignored(IgnoreReason::Truncated);
    }
    if body[2] == 0x09 && matches!(body[3], 0x01 | 0x03) {
        return applied(ModalityCommand::Reset { port });
    }
    ignored(IgnoreReason::UnknownMessage)
}

/// 构造「产出指令」结果。
fn applied(command: ModalityCommand) -> Interpreted {
    Interpreted {
        command: Some(command),
        ignore: None,
    }
}

/// 忽略计数桶（文档级解释的统计结果）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct IgnoreCounts {
    /// 非完整 SysEx 帧。
    pub not_sys_ex: u32,
    /// 长度不足。
    pub truncated: u32,
    /// 未知厂商。
    pub unknown_vendor: u32,
    /// 厂商内未知消息（含 XG Drum Setup）。
    pub unknown_message: u32,
    /// Roland 校验和错误。
    pub bad_checksum: u32,
}

impl IgnoreCounts {
    /// 累加一条忽略原因。
    fn record(&mut self, reason: IgnoreReason) {
        match reason {
            IgnoreReason::NotSysEx => self.not_sys_ex += 1,
            IgnoreReason::Truncated => self.truncated += 1,
            IgnoreReason::UnknownVendor => self.unknown_vendor += 1,
            IgnoreReason::UnknownMessage => self.unknown_message += 1,
            IgnoreReason::BadChecksum => self.bad_checksum += 1,
        }
    }

    /// 被忽略的总数。
    pub fn total(&self) -> u32 {
        self.not_sys_ex
            + self.truncated
            + self.unknown_vendor
            + self.unknown_message
            + self.bad_checksum
    }
}

/// 时间线上的一条 SysEx（解释结果 + 原始字节，供外部设备透传复用）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SysExEntry {
    /// 事件 tick。
    pub tick: u32,
    /// 生效端口（已折叠）。
    pub port: u8,
    /// 解释出的指令（被忽略时为 `None`）。
    pub command: Option<ModalityCommand>,
    /// 忽略原因（已解释时为 `None`）。
    pub ignore: Option<IgnoreReason>,
    /// 原始字节（透传给外部设备时原样发送）。
    pub raw: Vec<u8>,
}

/// 文档级解释结果：按 tick 稳定排序的条目 + 忽略计数。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SysExTimeline {
    /// 按 tick 升序（同 tick 保持文件序）的条目。
    pub entries: Vec<SysExEntry>,
    /// 忽略计数。
    pub ignored: IgnoreCounts,
}

/// 解释文档的全部 SysEx。
///
/// `sys_ex` 为 `MidiDocument::sys_ex`（`(tick, track, bytes)`）；
/// `track_port` 把轨道号映射为 FF 21 端口号。
pub fn interpret_document_sys_ex(
    sys_ex: &[(u32, u16, Vec<u8>)],
    track_port: impl Fn(u16) -> u8,
) -> SysExTimeline {
    let mut entries = Vec::with_capacity(sys_ex.len());
    let mut ignored_counts = IgnoreCounts::default();
    for (tick, track, bytes) in sys_ex {
        let port = effective_port(track_port(*track));
        let interpreted = interpret_sys_ex(port, bytes);
        if let Some(reason) = interpreted.ignore {
            ignored_counts.record(reason);
        }
        entries.push(SysExEntry {
            tick: *tick,
            port,
            command: interpreted.command,
            ignore: interpreted.ignore,
            raw: bytes.clone(),
        });
    }
    // 稳定排序：同 tick 保持文件序（与控制事件的「不做二级重排」口径一致）。
    entries.sort_by_key(|entry| entry.tick);
    SysExTimeline {
        entries,
        ignored: ignored_counts,
    }
}

/// 构造「被忽略」结果。
fn ignored(reason: IgnoreReason) -> Interpreted {
    Interpreted {
        command: None,
        ignore: Some(reason),
    }
}

#[cfg(test)]
mod tests;
