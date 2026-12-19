//! H-D1b：路径对话框任务队列与结果注入（Root 侧纯状态行为）。

use super::{PathDialogJob, PathDialogTask};
use crate::root::Root;
use lumino_core::storage::config::UiConfig;
use std::path::PathBuf;

fn create_root() -> Root {
    Root::new(&UiConfig::default())
}

/// 模拟 Runner：执行任务闭包并把结果注入 Root。
fn run_job(root: &mut Root, job: PathDialogJob) {
    let path = (job.open)();
    root.complete_path_dialog(job.task, path);
}

/// 请求入队 → 取走 → 注入路径：写回对应字段。
#[test]
fn request_queues_job_and_complete_writes_path() {
    let mut root = create_root();
    root.state.dialogs.audio_export_dialog.output_path = "old.wav".to_string();

    root.request_path_dialog(PathDialogTask::AudioExportOutput, || {
        Some(PathBuf::from("new.wav"))
    });
    assert_eq!(root.jobs.pending_path_dialog_jobs.len(), 1);

    let jobs = root.take_path_dialog_jobs();
    assert!(root.take_path_dialog_jobs().is_empty(), "取走后队列应清空");
    assert_eq!(jobs.len(), 1);
    for job in jobs {
        run_job(&mut root, job);
    }

    assert_eq!(
        root.state.dialogs.audio_export_dialog.output_path,
        "new.wav"
    );
}

/// 同一任务重复请求：旧任务被丢弃，只保留最新一个。
#[test]
fn duplicate_request_keeps_only_latest() {
    let mut root = create_root();
    root.request_path_dialog(PathDialogTask::AudioExportMidi, || None);
    root.request_path_dialog(PathDialogTask::AudioExportMidi, || {
        Some(PathBuf::from("latest.mid"))
    });

    assert_eq!(root.jobs.pending_path_dialog_jobs.len(), 1);
    let jobs = root.take_path_dialog_jobs();
    run_job(&mut root, jobs.into_iter().next().expect("应保留一个任务"));
    assert_eq!(
        root.state.dialogs.audio_export_dialog.midi_path,
        "latest.mid"
    );
}

/// 用户取消（None）：不写回，保持原值。
#[test]
fn cancelled_result_keeps_previous_value() {
    let mut root = create_root();
    root.state.dialogs.audio_export_dialog.midi_path = "old.mid".to_string();

    assert!(
        !root.complete_path_dialog(PathDialogTask::AudioExportMidi, None),
        "取消不应报告写回"
    );
    assert_eq!(root.state.dialogs.audio_export_dialog.midi_path, "old.mid");
}

/// 不同任务互不覆盖，可同时在飞（音频 / 视频 / 端口音色库）。
#[test]
fn different_tasks_queue_independently() {
    let mut root = create_root();
    root.request_path_dialog(PathDialogTask::AudioExportOutput, || None);
    root.request_path_dialog(PathDialogTask::VideoExportOutput, || None);
    root.request_path_dialog(PathDialogTask::PortSoundfonts(2), || None);

    assert_eq!(root.take_path_dialog_jobs().len(), 3);
}

/// 设置页后台文件选择器：结果写回 synth / editing，字体选择清空系统字体名（UI-001）。
#[test]
fn settings_dialog_results_write_back() {
    let mut root = create_root();

    assert!(root.complete_path_dialog(
        PathDialogTask::SettingsSoundfont,
        Some(PathBuf::from("x.sf2"))
    ));
    assert_eq!(root.settings.synth.soundfont_path, "x.sf2");

    root.settings.editing.program_font_name = "旧字体".to_string();
    assert!(root.complete_path_dialog(
        PathDialogTask::SettingsProgramFont,
        Some(PathBuf::from("f.ttf"))
    ));
    assert_eq!(root.settings.editing.program_font_path, "f.ttf");
    assert!(
        root.settings.editing.program_font_name.is_empty(),
        "选择字体文件后必须清空系统字体名（UI-001 互斥）"
    );
}
