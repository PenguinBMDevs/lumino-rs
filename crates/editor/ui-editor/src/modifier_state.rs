//! 键盘修饰键的按下状态。
//!
//! 为什么独立成类型：这是**输入状态**，不是编辑器的文档状态。它存在的唯一
//! 理由是 `CtrlKeyChanged` / `ShiftKeyChanged` 消息可能因为焦点不在画布而
//! 送不到，于是由消息通道直接在 `Editor` 上记一份，供绘制与拖拽实时读取。

/// `Ctrl` / `Shift` 的当前按下状态。
#[derive(Debug, Clone, Copy, Default)]
pub struct ModifierState {
    /// `Ctrl` 当前是否按下。
    pub ctrl: bool,
    /// `Shift` 当前是否按下。
    pub shift: bool,
}
