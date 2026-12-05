//! 后台文件对话框 — Root 只排队，线程与结果通道由 Runner 持有（H-D1b）
//!
//! 同步 `lumino_platform::dialog::FileDialog` 会阻塞调用线程；UI 主线程直接调用会
//! 冻结窗口。原实现把对话框挪到 Root 起的后台线程并轮询；现在 Root 只保存
//! [`PathDialogJob`] 队列，Runner 每帧取走、起线程，完成后调用
//! [`Root::complete_path_dialog`] 注入结果（回传发起窗口）。
//!
//! 素材导入较特殊：对话框、格式校验与复制全部在后台线程完成，
//! 回传 [`MaterialImportOutcome`] 由主线程决定 toast 与重扫（D1c 迁移）。

use std::path::PathBuf;

use lumino_core::tr;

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

/// 素材导入后台任务的回传结果
#[derive(Debug)]
pub(crate) enum MaterialImportOutcome {
    /// 用户取消选择
    Cancelled,
    /// 所选文件不是有效素材
    Invalid,
    /// 已复制到用户素材目录
    Imported,
    /// 复制失败（附错误描述）
    CopyFailed(String),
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
        self.pending_path_dialog_jobs.retain(|job| job.task != task);
        self.pending_path_dialog_jobs.push(PathDialogJob {
            task,
            open: Box::new(open),
        });
    }

    /// 取走待执行的路径对话框任务（Runner 每帧调用一次）。
    pub fn take_path_dialog_jobs(&mut self) -> Vec<PathDialogJob> {
        std::mem::take(&mut self.pending_path_dialog_jobs)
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

    /// 启动素材导入后台任务（对话框、校验与复制均在后台线程完成）
    pub(crate) fn spawn_material_import(&mut self) {
        // 重复触发时丢弃旧任务（用户重新打开对话框）
        self.pending_material_import = None;
        let user_dir = crate::right_sidebar::user_materials_dir();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let outcome = match lumino_platform::dialog::FileDialog::new()
                .set_title(tr!("选择要导入的素材文件"))
                .add_filter(tr!("Lumino 素材"), &["lmmaterial"])
                .add_filter(tr!("所有文件"), &["*"])
                .pick_file()
            {
                Some(path) => {
                    // 校验素材格式（从 metadata 判断是否为素材文件）
                    let valid_material = lumino_project::project::load::load_project(&path)
                        .map(|p| p.metadata.is_material_file())
                        .unwrap_or(false);
                    if !valid_material {
                        MaterialImportOutcome::Invalid
                    } else {
                        match crate::right_sidebar::copy_material_to_user_dir(&path, &user_dir) {
                            Ok(dest) => {
                                tracing::info!("素材已导入并复制到用户素材目录: {dest:?}");
                                MaterialImportOutcome::Imported
                            }
                            Err(e) => {
                                tracing::error!("素材复制失败: {e}");
                                MaterialImportOutcome::CopyFailed(e.to_string())
                            }
                        }
                    }
                }
                None => MaterialImportOutcome::Cancelled,
            };
            let _ = tx.send(outcome);
        });
        self.pending_material_import = Some(rx);
    }

    /// 轮询素材导入结果（每帧消息路由时调用）
    pub(crate) fn poll_material_import(&mut self) {
        let Some(rx) = self.pending_material_import.as_ref() else {
            return;
        };
        let outcome = match rx.try_recv() {
            Ok(outcome) => outcome,
            Err(_) => return, // Empty / Disconnected
        };
        self.pending_material_import = None;
        match outcome {
            MaterialImportOutcome::Cancelled => {}
            MaterialImportOutcome::Invalid => {
                tracing::error!("导入失败：所选文件不是素材文件（.lmmaterial）");
                self.toast.push(
                    crate::toast::ToastLevel::Error,
                    tr!("素材导入失败：不是有效的素材文件"),
                );
            }
            MaterialImportOutcome::Imported => {
                self.toast
                    .push(crate::toast::ToastLevel::Success, tr!("素材已导入"));
                // 重新扫描列表
                self.start_material_scan();
            }
            MaterialImportOutcome::CopyFailed(e) => {
                tracing::error!("素材导入失败：{e}");
                self.toast.push(
                    crate::toast::ToastLevel::Error,
                    tr!("素材导入失败：复制文件出错"),
                );
            }
        }
    }
}

/// 将对话框结果写回对应状态字段
fn apply_path_dialog(root: &mut Root, task: PathDialogTask, path: PathBuf) {
    match task {
        PathDialogTask::ImageToMidiSource => {
            tracing::info!("已选择图片转 MIDI 源文件: {}", path.display());
            root.right_sidebar.set_selected_image_path(path);
        }
        PathDialogTask::AudioExportOutput => {
            root.state.audio_export_dialog.output_path = path.to_string_lossy().to_string();
        }
        PathDialogTask::AudioExportMidi => {
            root.state.audio_export_dialog.midi_path = path.to_string_lossy().to_string();
        }
        PathDialogTask::AudioExportSoundfont => {
            root.state.audio_export_dialog.soundfont_path = path.to_string_lossy().to_string();
        }
        PathDialogTask::PortSoundfonts(port) => {
            root.state
                .port_soundfonts_dialog
                .set_path(port, path.to_string_lossy().to_string());
        }
        PathDialogTask::VideoCounterFont => {
            root.state.video_export_dialog.counter.font_path = path.to_string_lossy().to_string();
        }
        PathDialogTask::VideoCounterCsv => {
            root.state.video_export_dialog.counter.csv_output = path.to_string_lossy().to_string();
        }
        PathDialogTask::VideoDataCurveFont => {
            root.state.video_export_dialog.data_curve.font_path =
                path.to_string_lossy().to_string();
        }
        PathDialogTask::VideoExportOutput => {
            root.state.video_export_dialog.basic.output_path = path.to_string_lossy().to_string();
        }
        PathDialogTask::VideoExportMidi => {
            root.state.video_export_dialog.basic.midi_path = path.to_string_lossy().to_string();
        }
    }
}

#[cfg(test)]
mod tests;
