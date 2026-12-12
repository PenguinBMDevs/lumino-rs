//! 协作广播的批次计账。

/// 协作广播的嵌套深度与面包数。
///
/// 多步历史回滚期间（`depth > 0`）只累积广播，不逐步发送；回到 0 时统一发一次。
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct CollabBatchState {
    /// 当前嵌套深度；> 0 表示正处于批次内。
    pub(crate) depth: u32,
    /// 批次实际吐出的次数（测试用，验证 N 步回滚应合并为 1 次）。
    #[cfg(test)]
    pub(crate) broadcasts: u32,
}
