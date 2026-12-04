//! 窗口失焦时的修饰键清理：Ctrl / Shift 的窗口通道可能收不到 Released。

use crate::Message;
use crate::root::Root;
use lumino_core::storage::config::UiConfig;

#[test]
fn focus_lost_clears_ctrl_and_shift() {
    let mut root = Root::new(&UiConfig::default());
    root.update(Message::CtrlKeyChanged(true));
    root.update(Message::ShiftKeyChanged(true));

    assert!(root.toolbar.ctrl_pressed, "前置：窗口通道已收到 Ctrl 按下");
    assert!(root.editor.ctrl_pressed(), "前置：Editor 已收到 Ctrl 按下");
    assert!(
        root.toolbar.shift_pressed,
        "前置：窗口通道已收到 Shift 按下"
    );
    assert!(
        root.editor.shift_pressed(),
        "前置：Editor 已收到 Shift 按下"
    );

    root.clear_modifiers_on_focus_lost();

    assert!(!root.toolbar.ctrl_pressed, "失焦后工具栏不能残留 Ctrl");
    assert!(!root.editor.ctrl_pressed(), "失焦后 Editor 不能残留 Ctrl");
    assert!(!root.toolbar.shift_pressed, "失焦后工具栏不能残留 Shift");
    assert!(!root.editor.shift_pressed(), "失焦后 Editor 不能残留 Shift");
}
