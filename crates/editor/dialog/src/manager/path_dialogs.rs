//! 路径对话框任务的跨窗口收集（H-D1b）。
//!
//! 音频 / 视频 / 端口音色库对话框都有独立 `Root`；任务队列必须带着发起窗口
//! 身份交给 Runner，结果才能注回原窗口（窗口关闭则丢弃）。

use lumino_ui::root::PathDialogJob;
use winit::window::WindowId;

use super::DialogManager;

impl DialogManager {
    /// 取走所有已就绪对话框排队的路径对话框任务。
    ///
    /// 返回值带 `WindowId`：Runner 用它把结果注回发起窗口。
    pub fn take_path_dialog_jobs(&mut self) -> Vec<(WindowId, PathDialogJob)> {
        let mut jobs = Vec::new();
        for dialog in self.dialogs.values_mut() {
            let window_id = dialog.window_id();
            if let Some(ui) = dialog.ui_mut() {
                jobs.extend(
                    ui.root_mut()
                        .take_path_dialog_jobs()
                        .into_iter()
                        .map(|job| (window_id, job)),
                );
            }
        }
        jobs
    }
}
