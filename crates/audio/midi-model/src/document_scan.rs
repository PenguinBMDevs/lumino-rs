//! MIDI 文件头扫描与文本解码
//!
//! 从 `document.rs` 中提取的独立模块：轻量读取文件头（track_count / division）
//! 与解码 meta 文本（TrackName 等）。
//!
//! TrackName 的提取已改由 midly 快路径直接带出
//! （`TrackAllEvents.track_name`），本模块不再做第二次全量扫描。

use encoding_rs::*;

/// 如果数据有 RIFF wrapper，返回 MThd 起始位置之后的切片；否则返回原切片。
fn midi_data_after_riff(data: &[u8]) -> Option<&[u8]> {
    if data.len() < 4 {
        return None;
    }

    if &data[..4] == b"RIFF" {
        data.windows(4)
            .position(|w| w == b"MThd")
            .map(|pos| &data[pos..])
    } else if &data[..4] == b"MThd" {
        Some(data)
    } else {
        None
    }
}

/// 轻量扫描原始 MIDI 文件头，返回 (track_count, division)。
///
/// 支持普通 SMF 与 RIFF wrapper。
pub fn scan_header_info(data: &[u8]) -> Option<(u16, u16)> {
    let midi_data = midi_data_after_riff(data)?;

    if midi_data.len() < 14 {
        return None;
    }

    let header_len =
        u32::from_be_bytes([midi_data[4], midi_data[5], midi_data[6], midi_data[7]]) as usize;
    if header_len < 6 || 8 + header_len > midi_data.len() {
        return None;
    }

    let track_count = u16::from_be_bytes([midi_data[10], midi_data[11]]);
    let division = u16::from_be_bytes([midi_data[12], midi_data[13]]);
    Some((track_count, division))
}

/// 候选解码结果是否可接受：无替换字符且**不含半角片假名**。
///
/// 半角片假名（U+FF61–FF9F）是「GBK 文本被误当 Shift-JIS」的确定性产物：GBK 汉字区
/// 字节不会映射到该区域，而 SJIS 解 GBK 文本几乎必落此处——比「有无 U+FFFD」可靠
/// （合法 GBK 中文序列同时是合法 SJIS，不含 U+FFFD）。
fn plausible_candidate(text: &str) -> bool {
    !text.contains('\u{FFFD}') && !text.chars().any(|c| ('\u{FF61}'..='\u{FF9F}').contains(&c))
}

/// 是否含平假名 / 片假名（U+3040–U+30FF）——真日文强信号。
fn has_kana(text: &str) -> bool {
    text.chars().any(|c| ('\u{3040}'..='\u{30FF}').contains(&c))
}

/// 用指定编码解码并做可接受性检查（[`plausible_candidate`]）。
fn decode_candidate(bytes: &[u8], encoding: &'static encoding_rs::Encoding) -> Option<String> {
    let (cow, _) = encoding.decode_without_bom_handling(bytes);
    let text = cow.into_owned();
    plausible_candidate(&text).then_some(text)
}

/// 多编码探测 MIDI 文本：成功返回 `Some`，全部候选不可接受时返回 `None`。
///
/// 与 [`decode_midi_text`] 共享同一判别逻辑，区别仅在回退策略：调用方需要
/// 「探测是否成功」的信号时用本函数（例如压缩包条目名要回退后端既有行为，
/// 而不是 Latin-1）。
pub fn try_decode_midi_text(bytes: &[u8]) -> Option<String> {
    // 1. 纯 ASCII（ASCII 是有效的 UTF-8，可直接转换）
    if bytes.is_ascii() {
        return String::from_utf8(bytes.to_vec()).ok();
    }

    // 2. UTF-8
    if let Ok(text) = String::from_utf8(bytes.to_vec()) {
        return Some(text);
    }

    // 3. 多编码候选（各自排除 U+FFFD 与半角片假名）
    let gbk = decode_candidate(bytes, GBK);
    let sjis = decode_candidate(bytes, SHIFT_JIS);
    let eucjp = decode_candidate(bytes, EUC_JP);

    // 3a. 真日文强信号：候选含平 / 片假名 → 优先日文
    let japanese = sjis
        .as_ref()
        .filter(|text| has_kana(text.as_str()))
        .or(eucjp.as_ref().filter(|text| has_kana(text.as_str())));
    if let Some(text) = japanese {
        return Some(text.clone());
    }

    // 3b. GBK 优先（中文区用户群）；日文靠上面的假名信号回退
    gbk.or(sjis).or(eucjp)
}

/// 解码 MIDI 文本（轨名 / 歌词 / 标记 / 文本事件）。
///
/// 探测顺序（DECODE-001）：
/// 1. ASCII / UTF-8 快路径（零回归）；
/// 2. 多编码候选（GBK / Shift-JIS / EUC-JP），各自排除 U+FFFD 与半角片假名；
/// 3. **日文强信号优先**：候选含平 / 片假名即判为真日文（防日文名被 GBK 吞成合法汉字）；
/// 4. 其余按 GBK → Shift-JIS → EUC-JP 取首个可接受候选（中文区用户群 GBK 优先）；
/// 5. 回退 Latin-1（逐字节映射，永不失败）。
///
/// 已知歧义：纯汉字日文（如「日本語」）与 GBK 字节空间重叠，无假名信号可依，
/// 按 GBK 优先处理——不按系统区域 / 语言设置区分行为，同一工程在不同机器解码结果一致。
pub fn decode_midi_text(bytes: &[u8]) -> String {
    try_decode_midi_text(bytes).unwrap_or_else(|| bytes.iter().map(|&byte| byte as char).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 用指定编码把文本编码为**真实字节**（样本由编码器生成，避免手抄字节出错）。
    fn encoded(encoding: &'static encoding_rs::Encoding, text: &str) -> Vec<u8> {
        encoding.encode(text).0.into_owned()
    }

    /// 解码结果是否含半角片假名（GBK 文本被误当 Shift-JIS 的确定性产物）。
    fn has_halfwidth_kana(text: &str) -> bool {
        text.chars().any(|c| ('\u{FF61}'..='\u{FF9F}').contains(&c))
    }

    #[test]
    fn ascii_and_utf8_fast_path_unchanged() {
        assert_eq!(decode_midi_text(b"Piano"), "Piano", "ASCII 零回归");
        assert_eq!(decode_midi_text("钢琴".as_bytes()), "钢琴", "UTF-8 零回归");
        assert_eq!(
            decode_midi_text("ピアノ".as_bytes()),
            "ピアノ",
            "UTF-8 零回归"
        );
        assert_eq!(decode_midi_text(&[]), "", "空输入");
    }

    #[test]
    fn gbk_chinese_track_names_decode_to_original() {
        for name in ["钢琴", "周杰伦", "千本樱", "黑乐谱"] {
            let decoded = decode_midi_text(&encoded(GBK, name));
            assert_eq!(decoded, name, "GBK 轨名 {name} 应解为原文");
            assert!(
                !has_halfwidth_kana(&decoded),
                "{name} 不得被 Shift-JIS 误吞成半角片假名"
            );
        }
    }

    #[test]
    fn shift_jis_kana_names_not_swallowed_by_gbk() {
        // 含假名的日文必须靠假名信号识别（纯汉字日文与 GBK 字节空间重叠，属已知歧义）。
        for name in ["ピアノ", "さくら", "テスト"] {
            let decoded = decode_midi_text(&encoded(SHIFT_JIS, name));
            assert_eq!(decoded, name, "含假名的 SJIS 轨名 {name} 应解为原文");
        }
    }

    #[test]
    fn euc_jp_kana_names_decode_to_original() {
        for name in ["ひらがな", "カタカナ"] {
            let decoded = decode_midi_text(&encoded(EUC_JP, name));
            assert_eq!(decoded, name, "含假名的 EUC-JP 轨名 {name} 应解为原文");
        }
    }

    #[test]
    fn invalid_bytes_fall_back_to_latin1_without_panic() {
        // 截断的双字节序列（GBK 汉字区首字节 + ASCII 尾）。
        let truncated = [0xB8, 0x41];
        assert!(
            !decode_midi_text(&truncated).is_empty(),
            "截断字节不应 panic"
        );

        // 纯非法字节：回退 Latin-1 逐字节映射。
        let invalid = [0xFF, 0xFE, 0xFD];
        let decoded = decode_midi_text(&invalid);
        assert_eq!(decoded.chars().count(), 3, "Latin-1 回退应逐字节映射");
        assert!(
            !decoded.contains('\u{FFFD}'),
            "Latin-1 回退不应产生替换字符"
        );
    }

    #[test]
    fn scan_header_info_smf_and_riff() {
        // 裸 SMF：MThd + len=6 + format 0 + 1 轨 + division 480。
        let header = [
            0x4D, 0x54, 0x68, 0x64, 0x00, 0x00, 0x00, 0x06, 0x00, 0x00, 0x00, 0x01, 0x01, 0xE0,
        ];
        assert_eq!(scan_header_info(&header), Some((1, 480)));

        // RIFF wrapper：MThd 位于 +12，必须被正确剥离。
        let riff_header = [
            0x52, 0x49, 0x46, 0x46, 0x00, 0x00, 0x00, 0x00, 0x52, 0x4D, 0x49, 0x44,
        ];
        let mut midi = Vec::new();
        midi.extend_from_slice(&riff_header);
        midi.extend_from_slice(&header);
        assert_eq!(scan_header_info(&midi), Some((1, 480)));

        // 非法 / 过短输入。
        assert_eq!(scan_header_info(&[]), None);
        assert_eq!(scan_header_info(b"NOTMIDI"), None);
    }
}
