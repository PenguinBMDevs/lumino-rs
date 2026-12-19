//! H-D1b：路径对话框的请求-注入路由。
//!
//! `Root` 只入队 [`lumino_ui::root::PathDialogJob`]，本模块每帧把主窗与所有对话框的
//! 任务交给 [`PathDialogService`](crate::runner::path_dialog::PathDialogService)
//! 起线程，完成后按发起窗口注入结果。对话框关闭时目标查不到，结果直接丢弃
//! （与迁移前 Root 随窗口 drop 一致）。

use super::RunnerInner;
use crate::runner::path_dialog::{PathDialogOutcome, PathDialogTarget};

impl RunnerInner {
    /// 每帧一步：先收割结果并注入，再取走各窗口新排队的任务。
    ///
    /// 顺序不能反：先注入可让「对话框关闭后重新请求」在同一帧被看见。
    pub(crate) fn step_path_dialogs(&mut self) {
        self.drain_path_dialog_results();

        let jobs = self
            .window_state
            .window
            .ui_mut()
            .root_mut()
            .take_path_dialog_jobs();
        for job in jobs {
            self.file_state
                .path_dialogs
                .start(PathDialogTarget::Main, job);
        }

        for (window_id, job) in self.window_state.dialog_manager.take_path_dialog_jobs() {
            self.file_state
                .path_dialogs
                .start(PathDialogTarget::Dialog(window_id), job);
        }
    }

    /// 收割一轮结果并按窗口身份注入。
    fn drain_path_dialog_results(&mut self) {
        for outcome in self.file_state.path_dialogs.try_finish() {
            let PathDialogOutcome { target, task, path } = outcome;
            match target {
                PathDialogTarget::Main => {
                    self.window_state
                        .window
                        .ui_mut()
                        .complete_path_dialog(task, path);
                }
                PathDialogTarget::Dialog(window_id) => {
                    let Some(dialog) = self.window_state.dialog_manager.get_dialog_mut(window_id)
                    else {
                        tracing::debug!(
                            "路径对话框结果：发起窗口已关闭，丢弃 {task:?}（path={path:?}）"
                        );
                        continue;
                    };
                    if let Some(ui) = dialog.ui_mut() {
                        ui.complete_path_dialog(task, path);
                    }
                }
            }
        }
    }
}
