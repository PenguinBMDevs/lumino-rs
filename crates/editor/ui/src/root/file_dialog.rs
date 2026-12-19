//! 后台文件对话框 — Root 只排队，线程与结果通道由 Runner 持有（H-D1b）
//!
//! 同步 `lumino_platform::dialog::FileDialog` 会阻塞调用线程；UI 主线程直接调用会
//! 冻结窗口。原实现把对话框挪到 Root 起的后台线程并轮询；现在 Root 只保存
//! [`PathDialogJob`] 队列，Runner 每帧取走、起线程，完成后调用
//! [`Root::complete_path_dialog`] 注入结果（回传发起窗口）。
//!
//! 素材扫描 / 导入已迁到 Runner（H-D1c），本文件只保留路径选择类任务。

use std::path::PathBuf;

use super::Root;

/// 路径选择类对话框任务标识（决定结果写回哪个字段）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PathDialogTask {
    /// 右侧栏「图片转 MIDI」源图片
    ImageToMidiSource,
    /// 音频导出：输出文件
    AudioExportOutput,
    /// 音频导出：MIDI 输入文件
    AudioExportMidi,
    /// 音频导出：音色库文件
    AudioExportSoundfont,
    /// 端口音色库对话框：指定端口选择音色库（REND-005）
    PortSoundfonts(u8),
    /// 视频导出：计数器字体
    VideoCounterFont,
    /// 视频导出：计数器 CSV 输出
    VideoCounterCsv,
    /// 视频导出：数据曲线字体
    VideoDataCurveFont,
    /// 视频导出：输出文件
    VideoExportOutput,
    /// 视频导出：MIDI 输入文件
    VideoExportMidi,
    /// 设置页：音色库路径（后台对话框）
    SettingsSoundfont,
    /// 设置页：程序字体路径（后台对话框）
    SettingsProgramFont,
}

/// 路径对话框后台任务：Root 只排队，Runner 起线程执行 `open` 并把结果注入回来。
///
/// 闭包在 UI 线程构造（捕获初始目录等界面状态），但**不在 UI 线程执行**；
/// `Send` 保证它可以交给 Runner 的后台线程。
pub struct PathDialogJob {
    /// 结果写回的目标
    pub task: PathDialogTask,
    /// 打开原生对话框并等待用户选择
    pub open: Box<dyn FnOnce() -> Option<PathBuf> + Send>,
}

impl Root {
    /// 请求打开后台文件对话框（同一任务重复触发时丢弃旧任务）。
    ///
    /// 只入队、不起线程：Runner 每帧取走队列并在后台线程执行 `open`，
    /// 完成后调用 [`Root::complete_path_dialog`] 注入结果。
    pub fn request_path_dialog(
        &mut self,
        task: PathDialogTask,
        open: impl FnOnce() -> Option<PathBuf> + Send + 'static,
    ) {
        self.jobs
            .pending_path_dialog_jobs
            .retain(|job| job.task != task);
        self.jobs.pending_path_dialog_jobs.push(PathDialogJob {
            task,
            open: Box::new(open),
        });
    }

    /// 取走待执行的路径对话框任务（Runner 每帧调用一次）。
    pub fn take_path_dialog_jobs(&mut self) -> Vec<PathDialogJob> {
        std::mem::take(&mut self.jobs.pending_path_dialog_jobs)
    }

    /// 注入路径对话框结果（Runner 在后台线程完成后调用）。
    ///
    /// `None` 表示用户取消或线程异常断开，保持原值不变。返回是否写回了路径
    /// （供 Host 判断是否需要置脏重绘）。
    pub fn complete_path_dialog(&mut self, task: PathDialogTask, path: Option<PathBuf>) -> bool {
        let Some(path) = path else {
            return false;
        };
        apply_path_dialog(self, task, path);
        true
    }
}

/// 将对话框结果写回对应状态字段
fn apply_path_dialog(root: &mut Root, task: PathDialogTask, path: PathBuf) {
    match task {
        PathDialogTask::ImageToMidiSource => {
            tracing::info!("已选择图片转 MIDI 源文件: {}", path.display());
            // 换图即作废旧任务，避免旧结果写进新图对应的编辑状态。
            root.cancel_i2m_conversion();
            root.right_sidebar.set_selected_image_path(path);
        }
        PathDialogTask::AudioExportOutput => {
            root.state.dialogs.audio_export_dialog.output_path = path.to_string_lossy().to_string();
        }
        PathDialogTask::AudioExportMidi => {
            root.state.dialogs.audio_export_dialog.midi_path = path.to_string_lossy().to_string();
        }
        PathDialogTask::AudioExportSoundfont => {
            root.state.dialogs.audio_export_dialog.soundfont_path =
                path.to_string_lossy().to_string();
        }
        PathDialogTask::PortSoundfonts(port) => {
            root.state
                .dialogs
                .port_soundfonts_dialog
                .set_path(port, path.to_string_lossy().to_string());
        }
        PathDialogTask::VideoCounterFont => {
            root.state.dialogs.video_export_dialog.counter.font_path =
                path.to_string_lossy().to_string();
        }
        PathDialogTask::VideoCounterCsv => {
            root.state.dialogs.video_export_dialog.counter.csv_output =
                path.to_string_lossy().to_string();
        }
        PathDialogTask::VideoDataCurveFont => {
            root.state.dialogs.video_export_dialog.data_curve.font_path =
                path.to_string_lossy().to_string();
        }
        PathDialogTask::VideoExportOutput => {
            root.state.dialogs.video_export_dialog.basic.output_path =
                path.to_string_lossy().to_string();
        }
        PathDialogTask::VideoExportMidi => {
            root.state.dialogs.video_export_dialog.basic.midi_path =
                path.to_string_lossy().to_string();
        }
        PathDialogTask::SettingsSoundfont => {
            root.settings.synth.soundfont_path = path.to_string_lossy().into_owned();
        }
        PathDialogTask::SettingsProgramFont => {
            root.settings.editing.program_font_path = path.to_string_lossy().into_owned();
            // UI-001：选择字体文件后清空系统字体名，保持互斥语义。
            root.settings.editing.program_font_name.clear();
        }
    }
}

#[cfg(test)]
mod tests;
