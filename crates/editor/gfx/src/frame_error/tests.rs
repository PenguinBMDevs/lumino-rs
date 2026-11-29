//! R0：`handle_frame_error` 对 [`FrameErrorKind`] 的分类表驱动测试。

use super::{FrameErrorAction, FrameErrorKind, classify_frame_error};

/// 分类表：五种类别的动作 + 是否安排重绘（单一权威期望表）。
#[test]
fn test_r0_frame_error_classification_table() {
    let table = [
        // (类别, 期望动作, 期望 should_redraw)
        (
            FrameErrorKind::Outdated,
            FrameErrorAction::Reconfigured,
            true,
        ),
        (FrameErrorKind::Timeout, FrameErrorAction::SkipFrame, true),
        (FrameErrorKind::Occluded, FrameErrorAction::SkipFrame, true),
        (
            FrameErrorKind::Validation,
            FrameErrorAction::SkipFrame,
            true,
        ),
        (FrameErrorKind::Lost, FrameErrorAction::Stop, false),
    ];
    for (kind, expected, redraw) in table {
        let action = classify_frame_error(kind);
        assert_eq!(action, expected, "FrameErrorKind::{kind:?} 分类错误");
        assert_eq!(
            action.should_redraw(),
            redraw,
            "FrameErrorKind::{kind:?} 的 should_redraw 判定错误"
        );
    }
}

/// Stop 必须拒绝安排重绘（§1.6：禁止对 Lost 盲 `request_redraw` 死循环）。
#[test]
fn test_r0_stop_never_requests_redraw() {
    assert!(!FrameErrorAction::Stop.should_redraw());
    assert!(FrameErrorAction::Reconfigured.should_redraw());
    assert!(FrameErrorAction::SkipFrame.should_redraw());
}
