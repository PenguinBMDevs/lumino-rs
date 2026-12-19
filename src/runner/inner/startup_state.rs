//! 启动提示的延迟排程状态。
//!
//! 原生模态框不能在 `resumed` 里同步弹出，否则主窗口尚未绘制就会被阻塞，
//! 用户看到白屏且无法交互。因此崩溃日志提示与自动保存恢复提示统一排到首帧
//! 之后，由事件循环按截止时刻唤醒执行。

use std::time::Instant;

/// 一次到点后要执行的启动提示。
#[derive(Debug, Clone, Copy)]
pub(crate) struct StartupPrompts {
    /// 是否执行崩溃日志提示
    pub(crate) crash_notice: bool,
    /// 是否执行自动保存恢复提示
    pub(crate) autosave_prompt: bool,
}

/// 启动提示延迟状态。
#[derive(Debug, Default)]
pub(crate) struct StartupState {
    /// 触发时刻；`None` 表示没有排程
    prompt_at: Option<Instant>,
    /// 待处理的崩溃日志提示
    pending_crash_notice: bool,
    /// 待处理的自动保存恢复提示
    pending_autosave_prompt: bool,
}

impl StartupState {
    /// 排程一次启动提示：两项提示都置待处理，到 `at` 后执行。
    pub(crate) fn schedule(&mut self, at: Instant) {
        self.pending_crash_notice = true;
        self.pending_autosave_prompt = true;
        self.prompt_at = Some(at);
    }

    /// 排程的触发时刻（供事件循环合并唤醒）。
    pub(crate) fn deadline(&self) -> Option<Instant> {
        self.prompt_at
    }

    /// 是否仍有排程未执行。
    ///
    /// 退出清理据此保留自动保存文件：提示未跑完时用户还没做出恢复决定。
    pub(crate) fn is_scheduled(&self) -> bool {
        self.prompt_at.is_some()
    }

    /// 到点后取走本轮要执行的提示；未排程或未到点返回 `None`。
    ///
    /// 取走时同时清空截止时刻与两个待处理标志，重复调用不会二次执行。
    pub(crate) fn take_due(&mut self, now: Instant) -> Option<StartupPrompts> {
        let deadline = self.prompt_at?;
        if now < deadline {
            return None;
        }
        self.prompt_at = None;
        Some(StartupPrompts {
            crash_notice: std::mem::take(&mut self.pending_crash_notice),
            autosave_prompt: std::mem::take(&mut self.pending_autosave_prompt),
        })
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::StartupState;

    /// 排程后两项提示都待处理，并记录截止时刻
    #[test]
    fn test_schedule_sets_deadline_and_marks_both_prompts() {
        let mut state = StartupState::default();
        let at = Instant::now() + Duration::from_millis(350);

        state.schedule(at);

        assert_eq!(state.deadline(), Some(at));
        assert!(state.is_scheduled());
    }

    /// 未到点不得消费提示
    #[test]
    fn test_take_due_before_deadline_keeps_state() {
        let mut state = StartupState::default();
        let now = Instant::now();
        state.schedule(now + Duration::from_secs(1));

        assert!(state.take_due(now).is_none(), "未到点不得执行");
        assert!(state.is_scheduled(), "未到点时排程必须保留");
    }

    /// 到点取走后清空排程与两个标志，重复取走返回 None
    #[test]
    fn test_take_due_returns_prompts_and_clears_state() {
        let mut state = StartupState::default();
        let now = Instant::now();
        state.schedule(now);

        let prompts = state.take_due(now).expect("到点应返回提示");
        assert!(prompts.crash_notice, "崩溃日志提示应待执行");
        assert!(prompts.autosave_prompt, "自动保存恢复提示应待执行");
        assert!(!state.is_scheduled(), "执行后排程必须清空");
        assert!(state.take_due(now).is_none(), "不得二次执行");
    }
}
