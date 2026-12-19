//! `event.rs` 单元测试：MIDI 文本解码必须走多编码探测入口。
//!
//! 覆盖口径：GBK 轨名不得被裸解成 U+FFFD 替换字符，ASCII 轨名行为零回归。

use encoding_rs::GBK;
use midly::{MetaMessage, TrackEventKind};

use super::{MidiEvent, parse_track_event_kind};

/// 用 GBK 把文本编码为**真实字节**（样本由编码器生成，不手抄字节，避免抄错）。
fn gbk_bytes(text: &str) -> Vec<u8> {
    GBK.encode(text).0.into_owned()
}

/// 构造 `TrackName` 元事件并解析，返回解码后的轨名。
fn track_name_of(bytes: &[u8]) -> String {
    let kind = TrackEventKind::Meta(MetaMessage::TrackName(bytes));
    match parse_track_event_kind(0, 0, &kind).expect("TrackName 元事件必须解析出事件") {
        MidiEvent::TrackName { name, .. } => name,
        other => panic!("应解析为 TrackName，实际为 {other:?}"),
    }
}

/// GBK 轨名必须解回原文，且不得残留 U+FFFD 替换字符。
#[test]
fn gbk_track_name_decodes_to_original() {
    let name = track_name_of(&gbk_bytes("钢琴"));
    assert!(
        !name.contains('\u{FFFD}'),
        "GBK 轨名裸解会留下替换字符，必须走多编码探测入口"
    );
    assert_eq!(name, "钢琴", "GBK 轨名应解为原文");
}

/// ASCII 轨名零回归：多编码探测入口不得改变纯 ASCII 行为。
#[test]
fn ascii_track_name_zero_regression() {
    assert_eq!(track_name_of(b"Piano"), "Piano", "ASCII 轨名零回归");
}
