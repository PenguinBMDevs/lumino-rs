//! Runner 云状态聚合：把管理器、只读快照与 UI 瞬态收拢到一处。
//!
//! 边界不变：`cloud` 业务锁只由后台线程持有；UI 只读 `status` 快照。

use std::sync::{Arc, Mutex, RwLock};

use lumino_cloud::CloudManager;

use crate::runner::cloud::{CloudIntent, CloudStatusSnapshot};

/// 云状态：管理器 + 只读快照 + UI 瞬态。
///
/// 原先 `RunnerInner` 上分散的四个云字段收拢为一个内聚单元；
/// 业务锁的持有边界不变（仅后台线程），UI 只读 `status` 快照。
pub(crate) struct CloudState {
    /// 云存储管理器（后台线程锁内执行耗时操作）
    manager: Arc<Mutex<CloudManager>>,
    /// 云连接无锁快照（DEBT-06 #123）：后台操作完成后发布，UI 只读
    status: Arc<RwLock<CloudStatusSnapshot>>,
    /// UI 瞬态：入口意图与断连提醒是否已弹出
    ui: CloudUiState,
}

/// 云 UI 瞬态：入口意图与断连提醒标志。
#[derive(Debug, Default)]
struct CloudUiState {
    /// 云入口意图（记录用户从哪里进入，连接成功后按意图打开对应面板）
    intent: Option<CloudIntent>,
    /// 断连提醒面板是否已弹出（每次会话只弹一次）
    alert_shown: bool,
}

impl CloudUiState {
    /// 记录云入口意图。
    fn set_intent(&mut self, intent: CloudIntent) {
        self.intent = Some(intent);
    }

    /// 取出并清空云入口意图（无意图时返回 `None`）。
    fn take_intent(&mut self) -> Option<CloudIntent> {
        self.intent.take()
    }

    /// 标记断连提醒已弹出：首次返回 `true`，之后恒为 `false`。
    fn mark_alert_shown(&mut self) -> bool {
        if self.alert_shown {
            false
        } else {
            self.alert_shown = true;
            true
        }
    }
}

impl CloudState {
    /// 用管理器与只读快照构造云状态。
    pub(crate) fn new(
        manager: Arc<Mutex<CloudManager>>,
        status: Arc<RwLock<CloudStatusSnapshot>>,
    ) -> Self {
        Self {
            manager,
            status,
            ui: CloudUiState::default(),
        }
    }

    /// 云存储管理器（仅后台线程持锁操作）。
    pub(crate) fn manager(&self) -> &Arc<Mutex<CloudManager>> {
        &self.manager
    }

    /// 云连接无锁快照（UI 只读，不触碰业务锁）。
    pub(crate) fn status(&self) -> &Arc<RwLock<CloudStatusSnapshot>> {
        &self.status
    }

    /// 记录云入口意图。
    pub(crate) fn set_intent(&mut self, intent: CloudIntent) {
        self.ui.set_intent(intent);
    }

    /// 取出并清空云入口意图（无意图时返回 `None`）。
    pub(crate) fn take_intent(&mut self) -> Option<CloudIntent> {
        self.ui.take_intent()
    }

    /// 标记断连提醒已弹出：首次调用返回 `true`，之后返回 `false`。
    pub(crate) fn mark_alert_shown(&mut self) -> bool {
        self.ui.mark_alert_shown()
    }
}

#[cfg(test)]
mod tests {
    use super::CloudUiState;
    use crate::runner::cloud::CloudIntent;

    /// 入口意图写入后再取出，值保持一致且原位置清空。
    #[test]
    fn test_cloud_ui_state_intent_roundtrip() {
        let mut ui = CloudUiState::default();
        ui.set_intent(CloudIntent::UploadMaterial);
        assert_eq!(ui.take_intent(), Some(CloudIntent::UploadMaterial));
        assert_eq!(ui.take_intent(), None);
    }

    /// 未设置意图时取出为空。
    #[test]
    fn test_cloud_ui_state_take_intent_empty() {
        let mut ui = CloudUiState::default();
        assert_eq!(ui.take_intent(), None);
    }

    /// 断连提醒只在首次标记时返回 true。
    #[test]
    fn test_cloud_ui_state_mark_alert_shown_only_first() {
        let mut ui = CloudUiState::default();
        assert!(ui.mark_alert_shown());
        assert!(!ui.mark_alert_shown());
        assert!(!ui.mark_alert_shown());
    }
}
