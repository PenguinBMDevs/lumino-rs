//! REND-007 S1：SysEx 解释器字节样本测试（验收 B1 / B4 单元层）。
//!
//! 全部使用真实字节序列；Roland 校验和按规范计算：
//! `cs = (128 - (Σ(addr + data) mod 128)) mod 128`。

use super::*;

// ── 真实字节样本 ──────────────────────────────────────────────────

/// GS Reset：`F0 41 10 42 12 40 00 7F 00 41 F7`。
const GS_RESET: &[u8] = &[
    0xF0, 0x41, 0x10, 0x42, 0x12, 0x40, 0x00, 0x7F, 0x00, 0x41, 0xF7,
];
/// GS Use for Rhythm Part，part 1（→ 通道 0），数据 00 = 旋律。
const GS_RHYTHM_PART1_MELODIC: &[u8] = &[
    0xF0, 0x41, 0x10, 0x42, 0x12, 0x40, 0x11, 0x15, 0x00, 0x1A, 0xF7,
];
/// GS Use for Rhythm Part，part 1（→ 通道 0），数据 01 = 鼓。
const GS_RHYTHM_PART1_RHYTHM: &[u8] = &[
    0xF0, 0x41, 0x10, 0x42, 0x12, 0x40, 0x11, 0x15, 0x01, 0x19, 0xF7,
];
/// GS Use for Rhythm Part，part 1（→ 通道 0），数据 02 = SFX。
const GS_RHYTHM_PART1_SFX: &[u8] = &[
    0xF0, 0x41, 0x10, 0x42, 0x12, 0x40, 0x11, 0x15, 0x02, 0x18, 0xF7,
];
/// GS Use for Rhythm Part，part 10（地址 nibble 0 → 通道 9），数据 01 = 鼓。
const GS_RHYTHM_PART10_RHYTHM: &[u8] = &[
    0xF0, 0x41, 0x10, 0x42, 0x12, 0x40, 0x10, 0x15, 0x01, 0x1A, 0xF7,
];
/// XG System On：`F0 43 10 4C 00 00 7E 00 F7`。
const XG_SYSTEM_ON: &[u8] = &[0xF0, 0x43, 0x10, 0x4C, 0x00, 0x00, 0x7E, 0x00, 0xF7];
/// XG Drum Setup 1（地址 30 0A 00）——**整体不支持**，应落忽略桶。
const XG_DRUM_SETUP: &[u8] = &[0xF0, 0x43, 0x10, 0x4C, 0x30, 0x0A, 0x00, 0x40, 0xF7];
/// GM System On：`F0 7E 7F 09 01 F7`。
const GM_SYSTEM_ON: &[u8] = &[0xF0, 0x7E, 0x7F, 0x09, 0x01, 0xF7];
/// GM2 System On：`F0 7E 7F 09 03 F7`。
const GM2_SYSTEM_ON: &[u8] = &[0xF0, 0x7E, 0x7F, 0x09, 0x03, 0xF7];

/// 取出指令，失败时给出上下文。
fn command_of(port: u8, bytes: &[u8]) -> ModalityCommand {
    let result = interpret_sys_ex(port, bytes);
    result.command.expect("该样本应产出模态指令，却被忽略")
}

/// 取出忽略原因。
fn ignore_of(port: u8, bytes: &[u8]) -> IgnoreReason {
    let result = interpret_sys_ex(port, bytes);
    result.ignore.expect("该样本应被忽略，却产出了指令")
}

// ── 复位指令 ──────────────────────────────────────────────────────

#[test]
fn gs_reset_yields_port_reset() {
    assert_eq!(
        command_of(0, GS_RESET),
        ModalityCommand::Reset { port: 0 },
        "GS Reset 应产出端口块全复位"
    );
}

#[test]
fn xg_system_on_yields_port_reset() {
    assert_eq!(
        command_of(3, XG_SYSTEM_ON),
        ModalityCommand::Reset { port: 3 },
        "XG System On 应产出端口块全复位"
    );
}

#[test]
fn gm_system_on_yields_port_reset() {
    assert_eq!(
        command_of(1, GM_SYSTEM_ON),
        ModalityCommand::Reset { port: 1 },
        "GM System On 应产出端口块全复位"
    );
}

#[test]
fn gm2_system_on_yields_port_reset() {
    assert_eq!(
        command_of(1, GM2_SYSTEM_ON),
        ModalityCommand::Reset { port: 1 },
        "GM2 System On 应产出端口块全复位"
    );
}

#[test]
fn device_id_is_not_matched() {
    // 设备 ID 改为 7F（非 GS 默认 10）仍应识别：设备 ID 不做匹配（全收）。
    let mut bytes = GS_RESET.to_vec();
    bytes[2] = 0x7F;
    assert_eq!(
        command_of(0, &bytes),
        ModalityCommand::Reset { port: 0 },
        "设备 ID 不应参与匹配"
    );
}

#[test]
fn port_is_clamped_to_product_limit() {
    // FF 21 端口为 u7：超出产品上限 16 的端口折叠到端口 15。
    assert_eq!(
        command_of(127, GS_RESET),
        ModalityCommand::Reset { port: 15 },
        "超上限端口应折叠到端口 15"
    );
}

// ── 鼓通道重指派 ──────────────────────────────────────────────────

#[test]
fn gs_rhythm_part_melodic_turns_channel_off() {
    assert_eq!(
        command_of(0, GS_RHYTHM_PART1_MELODIC),
        ModalityCommand::SetPercussion {
            port: 0,
            channel: 0,
            on: false
        },
        "数据 00 应把通道切回旋律"
    );
}

#[test]
fn gs_rhythm_part_rhythm_turns_channel_on() {
    assert_eq!(
        command_of(0, GS_RHYTHM_PART1_RHYTHM),
        ModalityCommand::SetPercussion {
            port: 0,
            channel: 0,
            on: true
        },
        "数据 01 应把通道切为鼓"
    );
}

#[test]
fn gs_rhythm_part_sfx_counts_as_percussion() {
    assert_eq!(
        command_of(0, GS_RHYTHM_PART1_SFX),
        ModalityCommand::SetPercussion {
            port: 0,
            channel: 0,
            on: true
        },
        "数据 02（SFX）应按鼓通道处理"
    );
}

#[test]
fn gs_rhythm_part_ten_maps_to_channel_nine() {
    assert_eq!(
        command_of(0, GS_RHYTHM_PART10_RHYTHM),
        ModalityCommand::SetPercussion {
            port: 0,
            channel: 9,
            on: true
        },
        "part 10（地址 nibble 0）应映射到通道 9"
    );
}

// ── 忽略桶 ────────────────────────────────────────────────────────

#[test]
fn xg_drum_setup_falls_into_ignored_bucket() {
    assert_eq!(
        ignore_of(0, XG_DRUM_SETUP),
        IgnoreReason::UnknownMessage,
        "XG Drum Setup 整体不支持，应落未知消息桶（不设专用分支）"
    );
}

#[test]
fn bad_roland_checksum_is_rejected() {
    let mut bytes = GS_RESET.to_vec();
    let last_data = bytes.len() - 2; // 校验和位于 F7 之前
    bytes[last_data] = bytes[last_data].wrapping_add(1);
    assert_eq!(
        ignore_of(0, &bytes),
        IgnoreReason::BadChecksum,
        "校验和不匹配的 Roland 消息应被拒绝"
    );
}

#[test]
fn unknown_vendor_is_ignored() {
    assert_eq!(
        ignore_of(0, &[0xF0, 0x01, 0x02, 0x03, 0xF7]),
        IgnoreReason::UnknownVendor,
        "未支持厂商应落未知厂商桶"
    );
}

#[test]
fn truncated_message_is_ignored() {
    assert_eq!(
        ignore_of(0, &[0xF0, 0x41, 0x10, 0x42]),
        IgnoreReason::Truncated,
        "长度不足的 Roland 消息应落截断桶"
    );
}

#[test]
fn non_sysex_bytes_are_ignored() {
    assert_eq!(
        ignore_of(0, &[0x90, 0x3C, 0x64]),
        IgnoreReason::NotSysEx,
        "非 SysEx 字节应落非 SysEx 桶"
    );
}

#[test]
fn trailing_bytes_after_f7_are_rejected() {
    let mut bytes = GM_SYSTEM_ON.to_vec();
    bytes.push(0x00);
    assert_eq!(
        ignore_of(0, &bytes),
        IgnoreReason::NotSysEx,
        "F7 之后仍有字节的帧不应被接受"
    );
}

// ── 文档级解释 ────────────────────────────────────────────────────

#[test]
fn document_timeline_sorts_by_tick_and_counts_ignores() {
    let sys_ex = vec![
        (480_u32, 1_u16, XG_DRUM_SETUP.to_vec()),
        (0_u32, 0_u16, GS_RESET.to_vec()),
        (0_u32, 1_u16, GM_SYSTEM_ON.to_vec()),
    ];
    let timeline = interpret_document_sys_ex(&sys_ex, |track| u8::try_from(track).unwrap_or(0));

    let ticks: Vec<u32> = timeline.entries.iter().map(|e| e.tick).collect();
    assert_eq!(ticks, vec![0, 0, 480], "条目应按 tick 升序");
    assert_eq!(
        timeline.entries[0].raw, GS_RESET,
        "同 tick 应保持文件序（不做二级重排）"
    );
    assert_eq!(
        timeline.ignored.unknown_message, 1,
        "Drum Setup 应计入忽略桶"
    );
    assert_eq!(timeline.ignored.total(), 1, "其余两条应全部产出指令");
}

#[test]
fn document_timeline_maps_track_to_port() {
    let sys_ex = vec![(0_u32, 2_u16, GS_RESET.to_vec())];
    let timeline = interpret_document_sys_ex(&sys_ex, |track| track as u8);

    assert_eq!(
        timeline.entries[0].command,
        Some(ModalityCommand::Reset { port: 2 }),
        "指令端口应来自来源轨道的 FF 21 端口"
    );
}

#[test]
fn ignore_counts_total_sums_all_buckets() {
    let counts = IgnoreCounts {
        not_sys_ex: 1,
        truncated: 2,
        unknown_vendor: 3,
        unknown_message: 4,
        bad_checksum: 5,
    };
    assert_eq!(counts.total(), 15, "总数应为各桶之和");
}
