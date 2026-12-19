//! 保存门状态：本地保存与云上传的进行中标志。
//!
//! 两个标志是与 `WindowManager`（关闭拦截）共享的 `Arc<AtomicBool>`：本对象只
//! 持有同一份句柄，绝不复制真值。任何「保存中禁止关闭 / 串行拒绝重复保存」
//! 的判定都从这里读取。

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// 本地保存与云上传的进行中标志。
#[derive(Debug)]
pub(crate) struct SaveGateState {
    /// 本地保存进行中（异步保存任务开始时置 true，结束置 false）
    saving: Arc<AtomicBool>,
    /// 云端上传进行中（保存到云 / 自动回传期间置 true）
    cloud_saving: Arc<AtomicBool>,
}

impl Default for SaveGateState {
    fn default() -> Self {
        Self::new(
            Arc::new(AtomicBool::new(false)),
            Arc::new(AtomicBool::new(false)),
        )
    }
}

impl SaveGateState {
    /// 用与 `WindowManager` 共享的两个标志构造保存门。
    pub(crate) fn new(saving: Arc<AtomicBool>, cloud_saving: Arc<AtomicBool>) -> Self {
        Self {
            saving,
            cloud_saving,
        }
    }

    /// 本地保存标志句柄（后台保存任务克隆使用）。
    pub(crate) fn saving(&self) -> &Arc<AtomicBool> {
        &self.saving
    }

    /// 云上传标志句柄（后台上传任务克隆使用）。
    pub(crate) fn cloud_saving(&self) -> &Arc<AtomicBool> {
        &self.cloud_saving
    }

    /// 本地保存是否进行中。
    pub(crate) fn is_saving(&self) -> bool {
        self.saving.load(Ordering::SeqCst)
    }

    /// 云上传是否进行中。
    pub(crate) fn is_cloud_saving(&self) -> bool {
        self.cloud_saving.load(Ordering::SeqCst)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::SaveGateState;

    /// 默认状态两道门都开着
    #[test]
    fn test_default_gate_is_open() {
        let gate = SaveGateState::default();
        assert!(!gate.is_saving());
        assert!(!gate.is_cloud_saving());
    }

    /// 外部持有的 Arc 与保存门是同一份真值
    #[test]
    fn test_saving_flag_shares_arc_identity() {
        let gate = SaveGateState::default();
        let shared = Arc::clone(gate.saving());

        shared.store(true, std::sync::atomic::Ordering::SeqCst);
        assert!(gate.is_saving(), "外部写入必须被保存门读到");

        gate.saving()
            .store(false, std::sync::atomic::Ordering::SeqCst);
        assert!(!shared.load(std::sync::atomic::Ordering::SeqCst));
    }

    /// 本地保存与云上传互不串扰
    #[test]
    fn test_cloud_saving_is_independent() {
        let gate = SaveGateState::default();
        gate.cloud_saving()
            .store(true, std::sync::atomic::Ordering::SeqCst);

        assert!(gate.is_cloud_saving());
        assert!(!gate.is_saving(), "云上传不得置位本地保存门");
    }
}
