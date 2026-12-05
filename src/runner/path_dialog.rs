//! 路径对话框后台任务服务（H-D1b）。
//!
//! `Root` 只入队 [`PathDialogJob`]；本服务在后台线程执行原生对话框并回传结果，
//! 由 `RunnerInner::step_path_dialogs` 按发起窗口注入。保留在飞列表而不是
//! 单个槽位：音频 / 视频 / 端口音色库可能同时各开一个对话框。
//!
//! 不设定时唤醒：原生对话框关闭后窗口会收到焦点 / 重绘事件，`about_to_wait`
//! 随即收割——与迁移前「每帧消息路由轮询」的时机一致。

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, TryRecvError};

use lumino_ui::root::{PathDialogJob, PathDialogTask};
use winit::window::WindowId;

/// 结果注入目标：主窗或某个对话框窗口。
///
/// 对话框关闭后查不到目标，结果直接丢弃——与迁移前「Root 随窗口 drop、
/// 接收端一起消失」的语义一致。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PathDialogTarget {
    Main,
    Dialog(WindowId),
}

/// 一个在飞的路径对话框任务。
#[derive(Debug)]
struct PendingPathDialog {
    target: PathDialogTarget,
    task: PathDialogTask,
    result: Receiver<Option<PathBuf>>,
}

/// 已完成的一轮结果。
#[derive(Debug)]
pub(crate) struct PathDialogOutcome {
    pub(crate) target: PathDialogTarget,
    pub(crate) task: PathDialogTask,
    pub(crate) path: Option<PathBuf>,
}

/// 路径对话框在飞状态（Runner 唯一持有）。
#[derive(Debug, Default)]
pub(crate) struct PathDialogService {
    pending: Vec<PendingPathDialog>,
}

impl PathDialogService {
    /// 启动任务；同一窗口同一任务重复请求时丢弃旧任务（与迁移前 retain 一致）。
    pub(crate) fn start(&mut self, target: PathDialogTarget, job: PathDialogJob) {
        self.pending
            .retain(|pending| !(pending.target == target && pending.task == job.task));

        let (tx, rx) = mpsc::channel();
        let PathDialogJob { task, open } = job;
        std::thread::spawn(move || {
            let _ = tx.send(open());
        });
        self.pending.push(PendingPathDialog {
            target,
            task,
            result: rx,
        });
    }

    /// 收割所有已完成任务；线程断开按取消（`None`）收尾。
    pub(crate) fn try_finish(&mut self) -> Vec<PathDialogOutcome> {
        if self.pending.is_empty() {
            return Vec::new();
        }
        let mut outcomes = Vec::new();
        self.pending
            .retain(|pending| match pending.result.try_recv() {
                Ok(path) => {
                    outcomes.push(PathDialogOutcome {
                        target: pending.target,
                        task: pending.task,
                        path,
                    });
                    false
                }
                Err(TryRecvError::Empty) => true,
                Err(TryRecvError::Disconnected) => {
                    // 发送端已退出（后台线程异常）：按取消处理，清理槽位
                    outcomes.push(PathDialogOutcome {
                        target: pending.target,
                        task: pending.task,
                        path: None,
                    });
                    false
                }
            });
        outcomes
    }
}

#[cfg(test)]
mod tests {
    use super::{PathDialogOutcome, PathDialogService, PathDialogTarget};
    use lumino_ui::root::{PathDialogJob, PathDialogTask};
    use std::path::PathBuf;
    use std::time::{Duration, Instant};

    /// 等待至少一轮结果（后台线程调度有延迟）。
    fn wait_outcomes(service: &mut PathDialogService) -> Vec<PathDialogOutcome> {
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            let outcomes = service.try_finish();
            if !outcomes.is_empty() || Instant::now() >= deadline {
                return outcomes;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn job(task: PathDialogTask, path: Option<&str>) -> PathDialogJob {
        let path = path.map(PathBuf::from);
        PathDialogJob {
            task,
            open: Box::new(move || path),
        }
    }

    /// 任务完成后回传路径与目标。
    #[test]
    fn start_then_finish_reports_path() {
        let mut service = PathDialogService::default();
        assert!(service.pending.is_empty());

        service.start(
            PathDialogTarget::Main,
            job(PathDialogTask::AudioExportOutput, Some("out.wav")),
        );
        assert_eq!(service.pending.len(), 1);

        let outcomes = wait_outcomes(&mut service);
        assert_eq!(outcomes.len(), 1);
        assert_eq!(outcomes[0].target, PathDialogTarget::Main);
        assert_eq!(outcomes[0].task, PathDialogTask::AudioExportOutput);
        assert_eq!(outcomes[0].path, Some(PathBuf::from("out.wav")));
        assert!(service.pending.is_empty());
    }

    /// 用户取消：结果仍回传，但 path 为 None（调用方保持原值）。
    #[test]
    fn cancelled_dialog_reports_none() {
        let mut service = PathDialogService::default();
        service.start(
            PathDialogTarget::Main,
            job(PathDialogTask::VideoExportMidi, None),
        );

        let outcomes = wait_outcomes(&mut service);
        assert_eq!(outcomes.len(), 1);
        assert_eq!(outcomes[0].path, None);
    }

    /// 同一窗口同一任务重复请求：丢弃旧任务，只保留一个在飞槽位。
    #[test]
    fn duplicate_request_replaces_previous_slot() {
        let mut service = PathDialogService::default();
        service.start(
            PathDialogTarget::Main,
            job(PathDialogTask::AudioExportMidi, None),
        );
        service.start(
            PathDialogTarget::Main,
            job(PathDialogTask::AudioExportMidi, Some("new.mid")),
        );
        assert_eq!(service.pending.len(), 1, "重复任务应只保留一个槽位");

        let outcomes = wait_outcomes(&mut service);
        assert_eq!(outcomes.len(), 1);
        assert_eq!(outcomes[0].path, Some(PathBuf::from("new.mid")));
    }
}
