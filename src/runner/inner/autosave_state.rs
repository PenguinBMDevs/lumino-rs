//! 周期自动保存与恢复流程的状态聚合。
//!
//! 原本散落在 `RunnerInner` 上的 9 个自动保存字段收敛为一个状态对象，让三条
//! 数据安全路径（周期写入、崩溃恢复、正常退出清理）共享同一份真值：
//!
//! - 写入任务的后台标志（在飞 / 待清理 / 失败 / main 可信）由 `Arc<AtomicBool>`
//!   与后台任务共享，UI 侧只通过访问器读取；
//! - 恢复流程的瞬态（候选、提示挂起、退出保留）只在主线程迁移；
//! - 退出清理只按 [`AutosaveState::has_unresolved_recovery`] 判断是否保留文件，
//!   不再逐个字段拼条件。

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use crate::runner::menu::file::auto_save::AutosaveRecovery;

/// 周期自动保存与恢复流程状态。
#[derive(Debug, Default)]
pub(crate) struct AutosaveState {
    /// 下一次周期写入的触发时刻；未启用时为 `None`，不产生额外唤醒。
    next: Option<Instant>,
    /// 周期写入任务进行中（后台任务占位，防上轮写入与本轮快照重叠）。
    in_flight: Arc<AtomicBool>,
    /// 退出时写入仍在飞：标记「完成后删除」，避免正常退出留下过期文件。
    cleanup_pending: Arc<AtomicBool>,
    /// 正在进行的恢复（主 / 备份候选；加载成功或失败后消费）。
    recovery: Option<AutosaveRecovery>,
    /// 后台写入失败标记（任务置位，主线程每会话提示一次）。
    failed: Arc<AtomicBool>,
    /// 失败提示是否已显示（每会话只提示一次）。
    notice_shown: bool,
    /// 应用内恢复对话框已弹出、等待用户选择（DEBT-12）。
    ///
    /// 与 `pending_autosave_prompt`（尚未弹出）区分：退出清理必须两者都检查，
    /// 否则会在用户决策前删掉文件。
    prompt_pending: bool,
    /// 恢复询问被用户关闭（未做决定）：正常退出必须**保留**自动保存文件。
    ///
    /// 误关窗口不该等于「放弃恢复」——否则关窗 + 正常退出会把用户唯一一份
    /// 崩溃前内容删掉，下次启动再也看不到候选。
    preserve_on_exit: bool,
    /// 主自动保存文件是否「本会话已确认可信」（DEBT-12）。
    ///
    /// 只有可信的 main 才允许在下次写入前轮换为 backup；损坏的 main 在改名
    /// `*-lost-*` 时同步置 false，防止覆盖有效备份。
    main_trusted: Arc<AtomicBool>,
}

impl AutosaveState {
    /// 下一次周期写入的触发时刻。
    pub(crate) fn next_deadline(&self) -> Option<Instant> {
        self.next
    }

    /// 重排（或清空）下一次触发时刻。
    pub(crate) fn set_next_deadline(&mut self, next: Option<Instant>) {
        self.next = next;
    }

    /// 当前是否已到写入时刻（未排程或已过期均为「到点」）。
    pub(crate) fn is_schedule_due(&self, now: Instant) -> bool {
        !self.next.is_some_and(|deadline| now < deadline)
    }

    /// 写入任务占位标志（后台任务克隆使用）。
    pub(crate) fn in_flight(&self) -> &Arc<AtomicBool> {
        &self.in_flight
    }

    /// 「写入完成后删除」标志（后台任务克隆使用）。
    pub(crate) fn cleanup_pending(&self) -> &Arc<AtomicBool> {
        &self.cleanup_pending
    }

    /// 正在进行的恢复候选。
    pub(crate) fn recovery(&self) -> Option<&AutosaveRecovery> {
        self.recovery.as_ref()
    }

    /// 记录一次恢复候选（随后由加载流程消费）。
    pub(crate) fn set_recovery(&mut self, recovery: AutosaveRecovery) {
        self.recovery = Some(recovery);
    }

    /// 取走恢复候选（加载成功或失败时消费）。
    pub(crate) fn take_recovery(&mut self) -> Option<AutosaveRecovery> {
        self.recovery.take()
    }

    /// 写入失败标志（后台任务克隆使用）。
    pub(crate) fn failed(&self) -> &Arc<AtomicBool> {
        &self.failed
    }

    /// 取一次失败提示：返回本次是否应显示。
    ///
    /// 无论是否显示都会清掉后台失败标志；提示位只在本会话第一次为真。
    pub(crate) fn take_failure_notice(&mut self) -> bool {
        let failed = self.failed.swap(false, Ordering::SeqCst);
        if failed && !self.notice_shown {
            self.notice_shown = true;
            true
        } else {
            false
        }
    }

    /// 应用内恢复对话框是否已弹出、等待用户选择。
    pub(crate) fn is_prompt_pending(&self) -> bool {
        self.prompt_pending
    }

    /// 记录恢复对话框已弹出。
    pub(crate) fn mark_prompt_pending(&mut self) {
        self.prompt_pending = true;
    }

    /// 清除恢复对话框挂起状态（用户已做选择）。
    pub(crate) fn clear_prompt_pending(&mut self) {
        self.prompt_pending = false;
    }

    /// 恢复对话框被窗口关闭：清挂起，并要求正常退出保留文件。
    ///
    /// 未做决定不等于「放弃恢复」，文件必须留到下次启动继续询问。
    pub(crate) fn dismiss_prompt(&mut self) {
        self.prompt_pending = false;
        self.preserve_on_exit = true;
    }

    /// 主自动保存文件可信标志（后台任务克隆使用）。
    pub(crate) fn main_trusted(&self) -> &Arc<AtomicBool> {
        &self.main_trusted
    }

    /// 退出清理前是否仍有未完成的恢复决策。
    ///
    /// 覆盖三类来源：正在加载的恢复候选、已弹出未回复的对话框、用户关窗
    /// 未做决定；任一为真都必须保留自动保存文件。
    pub(crate) fn has_unresolved_recovery(&self) -> bool {
        self.recovery.is_some() || self.prompt_pending || self.preserve_on_exit
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::atomic::Ordering;
    use std::time::{Duration, Instant};

    use super::{AutosaveRecovery, AutosaveState};

    /// 构造一个恢复候选（内容不参与判定）
    fn recovery_candidate() -> AutosaveRecovery {
        AutosaveRecovery {
            main: PathBuf::from("autosave.lmpj"),
            backup: PathBuf::from("autosave-backup.lmpj"),
            using_backup: false,
        }
    }

    /// 失败提示本会话只显示一次，且每次读取都清后台标志
    #[test]
    fn test_take_failure_notice_only_first_time() {
        let mut state = AutosaveState::default();
        state.failed().store(true, Ordering::SeqCst);

        assert!(state.take_failure_notice(), "首次失败必须提示");
        assert!(
            !state.failed().load(Ordering::SeqCst),
            "读取提示后必须清掉后台失败标志"
        );
        assert!(!state.take_failure_notice(), "无新失败时不得重复提示");

        state.failed().store(true, Ordering::SeqCst);
        assert!(
            !state.take_failure_notice(),
            "同一会话第二次失败不得再次提示"
        );
        assert!(
            !state.failed().load(Ordering::SeqCst),
            "即使不提示也必须清掉后台标志"
        );
    }

    /// 恢复候选可存取，取走后不再挂起
    #[test]
    fn test_recovery_roundtrip() {
        let mut state = AutosaveState::default();
        assert!(state.recovery().is_none());

        state.set_recovery(recovery_candidate());
        assert!(state.recovery().is_some(), "写入后应处于恢复中");

        assert!(state.take_recovery().is_some(), "应能取走恢复候选");
        assert!(state.recovery().is_none(), "取走后不再挂起");
        assert!(state.take_recovery().is_none(), "重复取走返回空");
    }

    /// 三类未完成决策任一为真都必须保留文件
    #[test]
    fn test_has_unresolved_recovery_covers_three_sources() {
        let mut state = AutosaveState::default();
        assert!(!state.has_unresolved_recovery(), "无决策时允许清理");

        state.set_recovery(recovery_candidate());
        assert!(state.has_unresolved_recovery(), "恢复加载中必须保留");
        let _ = state.take_recovery();

        state.mark_prompt_pending();
        assert!(state.has_unresolved_recovery(), "对话框待回复必须保留");
        state.clear_prompt_pending();

        state.dismiss_prompt();
        assert!(state.has_unresolved_recovery(), "关窗未决定必须保留");
    }

    /// 关窗同时清挂起并置退出保留
    #[test]
    fn test_dismiss_prompt_clears_pending_and_preserves() {
        let mut state = AutosaveState::default();
        state.mark_prompt_pending();
        assert!(state.is_prompt_pending());

        state.dismiss_prompt();
        assert!(!state.is_prompt_pending(), "关窗后不再等待选择");
        assert!(
            state.has_unresolved_recovery(),
            "关窗未决定时退出必须保留文件"
        );
    }

    /// 到点判定与清空排程
    #[test]
    fn test_schedule_due_and_clear() {
        let mut state = AutosaveState::default();
        let now = Instant::now();
        assert!(state.is_schedule_due(now), "未排程视为到点");

        state.set_next_deadline(Some(now + Duration::from_secs(60)));
        assert!(!state.is_schedule_due(now), "未到期时不得触发");

        state.set_next_deadline(Some(now));
        assert!(state.is_schedule_due(now), "到期即触发");

        state.set_next_deadline(None);
        assert!(state.is_schedule_due(now), "清空排程后回到未排程状态");
    }
}
