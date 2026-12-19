//! 保存确认对话框的关闭流程状态。
//!
//! 将「挂起的关闭动作」与「保存完成后是否继续」两个原本分散的裸字段收敛为
//! 一个可单测的状态对象，让「请求 → 武装 → 取走 / 清空」的状态迁移有单一真源，
//! 避免两者分别清零导致半关闭状态。

use super::pending_close::PendingCloseAction;

/// 关闭 / 保存挂起流程状态。
///
/// 工程存在未保存更改时，用户触发「关闭工程 / 打开另一个工程 / 新建 / 退出」
/// 或点击窗口关闭按钮，动作先暂存在此，等用户在保存确认对话框中选择
/// 「保存 / 放弃 / 取消」后再决定如何迁移。
#[derive(Debug, Default)]
pub(crate) struct CloseFlowState {
    /// 被保存确认对话框挂起、等待执行的关闭类动作
    pending: Option<PendingCloseAction>,
    /// 保存完成后是否继续执行挂起动作（仅用户选择「保存」时武装）
    run_after_save: bool,
}

impl CloseFlowState {
    /// 是否存在挂起的关闭动作。
    pub(crate) fn is_pending(&self) -> bool {
        self.pending.is_some()
    }

    /// 暂存一个关闭动作，等待保存确认对话框的决策。
    pub(crate) fn request(&mut self, action: PendingCloseAction) {
        self.pending = Some(action);
    }

    /// 武装「保存完成后继续」标志：仅当存在挂起动作时置位。
    pub(crate) fn arm_after_save(&mut self) {
        self.run_after_save = self.pending.is_some();
    }

    /// 保存完成后是否需要继续执行挂起动作。
    pub(crate) fn should_run_after_save(&self) -> bool {
        self.run_after_save
    }

    /// 取走挂起动作，并清除「保存完成后继续」标志。
    ///
    /// 先清标志再取走动作，保证取走后流程状态完全归零。
    pub(crate) fn take_pending(&mut self) -> Option<PendingCloseAction> {
        self.run_after_save = false;
        self.pending.take()
    }

    /// 清空挂起动作与「保存完成后继续」标志。
    pub(crate) fn clear(&mut self) {
        self.pending = None;
        self.run_after_save = false;
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::{CloseFlowState, PendingCloseAction};

    /// 写入后可取走，取走后不再处于挂起状态
    #[test]
    fn test_take_pending_returns_action_and_clears_pending() {
        let mut state = CloseFlowState::default();
        state.request(PendingCloseAction::CloseProject);

        assert!(state.is_pending());
        assert_eq!(state.take_pending(), Some(PendingCloseAction::CloseProject));
        assert!(!state.is_pending());
    }

    /// 没有挂起动作时，武装后保存完成不应继续
    #[test]
    fn test_arm_after_save_without_pending_does_not_resume() {
        let mut state = CloseFlowState::default();
        state.arm_after_save();

        assert!(!state.should_run_after_save());
    }

    /// 有挂起动作时武装生效，取走后返回原动作且标志清零
    #[test]
    fn test_arm_after_save_with_pending_resumes_and_take_clears() {
        let mut state = CloseFlowState::default();
        state.request(PendingCloseAction::Exit);
        state.arm_after_save();

        assert!(state.should_run_after_save());
        assert_eq!(state.take_pending(), Some(PendingCloseAction::Exit));
        assert!(!state.should_run_after_save());
        assert!(!state.is_pending());
    }

    /// 清空同时归零挂起动作与武装标志
    #[test]
    fn test_clear_resets_pending_and_resume_flag() {
        let mut state = CloseFlowState::default();
        state.request(PendingCloseAction::NewProject);
        state.arm_after_save();
        state.clear();

        assert!(!state.is_pending());
        assert!(!state.should_run_after_save());
        assert_eq!(state.take_pending(), None);
    }

    /// 打开最近文件的路径在存取后原样保留
    #[test]
    fn test_open_recent_path_is_preserved() {
        let path = PathBuf::from("projects/demo.lmpj");
        let mut state = CloseFlowState::default();
        state.request(PendingCloseAction::OpenRecent(path.clone()));

        assert_eq!(
            state.take_pending(),
            Some(PendingCloseAction::OpenRecent(path))
        );
    }
}
