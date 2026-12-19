//! 事件分发：按下 / 移动 / 释放 / 预览与批量插入。
//!
//! 本组只处理一次交互事件；形状工具工作流在 `tools`。

pub(crate) mod batch_insert;
pub(crate) mod edit_ops;
pub(crate) mod moved;
pub(crate) mod pressed;
pub(crate) mod preview;
pub(crate) mod released;
