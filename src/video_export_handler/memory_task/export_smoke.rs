//! 无头 CPU 导出冒烟测试：真实编码流水线 → ffmpeg → 输出文件。
//!
//! 不启动窗口/GUI；用空命令接收端模拟渲染线程，只验证导出线程自产的
//! CPU 帧（MidiConsole CPU 后端）能走完编码、收尾并落盘。
//!
//! ffmpeg 是运行时外部依赖（不在 Rust 工具链内），缺失时本测试**跳过而不是失败**：
//! CI runner 与开发者机器未必安装 ffmpeg，缺它属于环境不具备，不是回归。
//! ci.yml 的 Ubuntu test job 显式安装 ffmpeg，保留至少一个平台的端到端覆盖。

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use lumino_export::video::{Container, EncoderBackend, QualityPreset, VideoCodec};
use lumino_message::events::window::video::{
    MidiConsoleBackend, MidiConsoleConfig, NoteCounterConfig, RenderMode,
};

use super::super::{EventRenderConfigs, resolve_style_runtime};
use super::*;

fn make_doc() -> lumino_midi_loader::MidiDocument {
    let notes = vec![lumino_midi_loader::NoteEvent::new(0, 480, 60, 100, 0)];
    lumino_midi_loader::MidiDocument {
        notes: vec![lumino_midi_loader::ChunkedList::from_sorted(notes)],
        tempo_changes: vec![(0, 120.0)],
        time_signatures: vec![(0, 4, 4)],
        key_signatures: vec![(0, 0, false)],
        control_events: lumino_midi_loader::ChunkedList::new(),
        lyrics: vec![],
        markers: vec![],
        text_events: vec![],
        sys_ex: vec![],
        track_names: vec![Some("T1".into())],
        total_ticks: 480,
        track_count: 1,
        tracks: lumino_midi_loader::TrackManager::new(1),
        division: 480,
        track_ports: vec![],
        track_max_end_ticks: vec![],
    }
}

#[test]
fn cpu_midi_console_export_writes_mp4() {
    if !lumino_export::video::is_ffmpeg_available() {
        eprintln!(
            "跳过 cpu_midi_console_export_writes_mp4：未找到 ffmpeg（PATH 或程序目录）。\
             需要真实编码覆盖时请安装 ffmpeg；缺失不作为测试失败。"
        );
        return;
    }

    let output =
        std::env::temp_dir().join(format!("lumino_export_smoke_{}.mp4", std::process::id()));
    let _ = std::fs::remove_file(&output);

    // 空渲染线程：只接收 Start/Finish 命令，不产帧；CPU 路径自己发帧。
    let (cmd_sender, cmd_rx) = std::sync::mpsc::channel::<RenderCommand>();
    let drain = std::thread::spawn(move || for _command in cmd_rx {});

    let (progress_tx, mut progress_rx) = tokio::sync::mpsc::unbounded_channel();
    let (preview_tx, mut preview_rx) = tokio::sync::mpsc::unbounded_channel();

    let midi_console = MidiConsoleConfig {
        render_backend: MidiConsoleBackend::Cpu,
        ..Default::default()
    };
    let style = resolve_style_runtime(
        RenderMode::MidiConsole,
        "bgra",
        EventRenderConfigs {
            note_counter: NoteCounterConfig::default(),
            data_curve: lumino_message::events::window::video::DataCurveConfig::default(),
            midi_console,
        },
    );

    run_video_export_task(RunVideoExportTaskInput {
        config: VideoExportConfig {
            width: 296,
            height: 160,
            fps: 10.0,
            container: Container::Mp4,
            codec: VideoCodec::H264,
            backend: EncoderBackend::Software,
            output_path: output.clone(),
            quality: QualityPreset::Low,
        },
        cmd_sender,
        progress_tx,
        preview_tx,
        document: Arc::new(make_doc()),
        ppq: 480,
        fps_f64: 10.0,
        key_count: 128,
        width: 296,
        height: 160,
        cancel_flag: Arc::new(AtomicBool::new(false)),
        tdr_cancel_flag: Arc::new(AtomicBool::new(false)),
        style,
        waterfall_scroll_speed: 0.0,
        miditrail_z_far: 0.0,
        miditrail_view_mode: MiditrailViewMode::Normal,
        miditrail_normal_speed: 0.0,
        miditrail_top_speed: 0.0,
        miditrail_3d_notes: false,
    });

    drain.join().expect("命令接收线程应正常退出");
    while preview_rx.try_recv().is_ok() {}

    let mut finished = false;
    while let Ok((message, progress, ..)) = progress_rx.try_recv() {
        eprintln!("导出进度: {message} ({progress:.2})");
        if progress >= 1.0 {
            finished = true;
        }
    }

    let metadata = std::fs::metadata(&output).expect("导出应生成 mp4 文件");
    assert!(metadata.len() > 0, "导出 mp4 不应为空");
    assert!(finished, "导出应上报完成进度");
    let _ = std::fs::remove_file(&output);
}
