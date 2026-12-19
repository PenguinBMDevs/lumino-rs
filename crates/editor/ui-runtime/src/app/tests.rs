//! 原生运行时状态单测。

use super::state::note_border_width;

/// `track_enc` 必须写进 border_width 高 16 位：cull shader 用它区分主音轨，
/// 漏写会让画布上的所有音符被裁掉（真机表现为「画了但看不到」）；
/// 力度必须写进 bits 8..15（与 `border_px` 互不干扰）。
#[test]
fn note_border_width_encodes_track_enc() {
    let t0 = note_border_width(0, 100);
    let t1 = note_border_width(1, 127);
    assert_eq!(t0 >> 16, 1);
    assert_eq!(t1 >> 16, 2);
    assert_eq!(t0 & 0xFF, 1);
    assert_eq!(t1 & 0xFF, 1);
    assert_eq!((t0 >> 8) & 0x7F, 100);
    assert_eq!((t1 >> 8) & 0x7F, 127);
}
