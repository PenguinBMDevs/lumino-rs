//! 应用层状态的跨模块流程测试。
//!
//! 这些用例不构造 `RunnerInner`，而是把 M4 收拢出的状态对象按真实调用顺序
//! 串起来，验证「关闭确认 / 启动恢复 / 退出清理 / 保存门」在跨模块协作时的
//! 状态迁移，防止后续调整把单模块内部的正确性改坏。

use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::time::Instant;

use crate::runner::inner::{
    AutosaveState, CloseFlowState, PendingCloseAction, SaveGateState, StartupState,
};
use crate::runner::menu::file::auto_save::{AutosaveRecovery, autosave_due};

/// 启动提示 → 恢复询问 → 关窗 → 正常退出的完整保留链
///
/// 关键不变式：只要用户还没对恢复做出决定，正常退出就不能清理自动保存文件。
#[test]
fn test_startup_prompt_to_exit_retention_flow() {
    let now = Instant::now();
    let mut startup = StartupState::default();
    let mut autosave = AutosaveState::default();

    // 启动：两项提示都排到首帧之后
    startup.schedule(now);
    assert!(startup.is_scheduled());
    let prompts = startup.take_due(now).expect("到点应执行启动提示");
    assert!(prompts.crash_notice, "崩溃日志提示应执行");
    assert!(prompts.autosave_prompt, "自动保存恢复提示应执行");
    assert!(!startup.is_scheduled(), "执行后不得重复排程");

    // 应用内恢复对话框已弹出、结果未回：退出必须保留
    autosave.mark_prompt_pending();
    assert!(
        autosave.has_unresolved_recovery(),
        "对话框未回复时退出必须保留自动保存"
    );

    // 用户直接关窗（未做决定）：清挂起，但本会话始终保留文件
    autosave.dismiss_prompt();
    assert!(!autosave.is_prompt_pending(), "关窗后不再等待选择");
    assert!(
        autosave.has_unresolved_recovery(),
        "关窗未决定时退出仍必须保留自动保存"
    );
}

/// 恢复候选被加载流程消费后，退出保留条件回到「无」
#[test]
fn test_autosave_recovery_consumed_after_load() {
    let mut autosave = AutosaveState::default();
    autosave.set_recovery(AutosaveRecovery {
        main: PathBuf::from("autosave.lmpj"),
        backup: PathBuf::from("autosave-backup.lmpj"),
        using_backup: true,
    });
    assert!(autosave.has_unresolved_recovery(), "恢复加载中退出必须保留");

    let recovery = autosave.take_recovery().expect("应取到恢复候选");
    assert!(recovery.using_backup, "候选来源应原样保留");
    assert!(
        !autosave.has_unresolved_recovery(),
        "加载结果消费后不再阻塞退出清理"
    );
}

/// 保存门与周期自动保存共享同一组真值
///
/// 本地保存或云上传进行中时，自动保存决策必须拒绝启动。
#[test]
fn test_save_gate_blocks_autosave_scheduling() {
    let gate = SaveGateState::default();
    let due = |gate: &SaveGateState| {
        autosave_due(true, true, false, gate.is_saving(), gate.is_cloud_saving())
    };
    assert!(due(&gate), "两道门都释放时应允许自动保存");

    gate.saving().store(true, Ordering::SeqCst);
    assert!(!due(&gate), "本地保存进行中不得启动自动保存");
    gate.saving().store(false, Ordering::SeqCst);

    gate.cloud_saving().store(true, Ordering::SeqCst);
    assert!(!due(&gate), "云上传进行中不得启动自动保存");
    gate.cloud_saving().store(false, Ordering::SeqCst);

    assert!(due(&gate), "两道门都释放后应恢复自动保存");
}

/// 关闭确认的保存 / 放弃 / 取消三条路径
#[test]
fn test_close_confirmation_paths() {
    let mut flow = CloseFlowState::default();

    // 保存：先武装，保存完成后取走并继续原动作
    flow.request(PendingCloseAction::Exit);
    flow.arm_after_save();
    assert!(flow.should_run_after_save(), "选择保存后应武装继续标志");
    assert_eq!(
        flow.take_pending(),
        Some(PendingCloseAction::Exit),
        "保存完成应取回原动作"
    );
    assert!(!flow.should_run_after_save(), "取走后继续标志必须归零");

    // 放弃：不武装，直接取走
    flow.request(PendingCloseAction::NewProject);
    assert!(!flow.should_run_after_save(), "放弃路径无需等待保存完成");
    assert_eq!(
        flow.take_pending(),
        Some(PendingCloseAction::NewProject),
        "放弃路径应立即取回原动作"
    );

    // 取消：挂起与武装一起归零
    flow.request(PendingCloseAction::CloseProject);
    flow.arm_after_save();
    flow.clear();
    assert!(!flow.is_pending(), "取消后不得残留挂起动作");
    assert!(!flow.should_run_after_save(), "取消后不得残留继续标志");
}
