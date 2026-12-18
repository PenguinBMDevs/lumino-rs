//! 导出链路基准：MIDI 导出（20M 音符）与工程文件夹导出（含瀑布流贴图）。
//!
//! MIDI 导出覆盖 `MidiExportData` 构建 + `export_midi`（SMF 构建/排序/写盘）；
//! 工程导出覆盖 `LuminoProject::from_midi_document` + `save_project_to_folder_with_entry`
//! （文件夹核心数据 + 贴图瀑布流缓存 + `.lmpj` 入口）。
//! 每轮使用独立临时子目录，避免瀑布流缓存命中导致后续轮次失真。

use std::time::Instant;

use lumino_export::midi::{
    MidiExportData, MidiExportOptions, MidiNoteEvent, MidiTempoEvent, MidiTimeSignatureEvent,
    MidiTrackData,
};
use lumino_midi_model::{MidiDocument, NoteEvent};

use crate::data;
use crate::stats::BenchStats;

/// 链路 5：MIDI + 工程文件导出。
pub fn run_export(stats: &mut BenchStats, notes: &[NoteEvent], total_ticks: u32, cycles: usize) {
    let doc = data::build_document(notes, total_ticks);
    let temp_root =
        std::env::temp_dir().join(format!("lumino_chains_bench_{}", std::process::id()));
    for cycle in 0..cycles {
        let cycle_dir = temp_root.join(format!("cycle_{cycle}"));
        let _ = std::fs::remove_dir_all(&cycle_dir);
        std::fs::create_dir_all(&cycle_dir).expect("创建基准临时目录失败");

        run_midi_export(stats, notes, &doc, &cycle_dir);
        run_project_export(stats, &doc, &cycle_dir);

        let _ = std::fs::remove_dir_all(&cycle_dir);
    }
    let _ = std::fs::remove_dir_all(&temp_root);
}

/// 构建导出数据并写出 MIDI 文件。
fn run_midi_export(
    stats: &mut BenchStats,
    notes: &[NoteEvent],
    doc: &MidiDocument,
    dir: &std::path::Path,
) {
    let t0 = Instant::now();
    let export_data = build_midi_export_data(doc);
    let build_ms = elapsed_ms(t0);
    stats.record_detail(
        "MIDI 导出：构建 MidiExportData",
        build_ms,
        format!("{} 条音符", notes.len()),
    );

    let midi_path = dir.join("export.mid");
    let t1 = Instant::now();
    lumino_export::export_midi(&midi_path, &export_data).expect("MIDI 导出失败");
    let export_ms = elapsed_ms(t1);
    let file_mb = std::fs::metadata(&midi_path)
        .map(|m| m.len() as f64 / (1024.0 * 1024.0))
        .unwrap_or(0.0);
    stats.record_detail(
        "MIDI 导出：export_midi（SMF+写盘）",
        export_ms,
        format!("文件 {file_mb:.1} MB"),
    );
    drop(export_data);
}

/// 构建 LuminoProject 并导出为文件夹工程（含入口与瀑布流缓存）。
fn run_project_export(stats: &mut BenchStats, doc: &MidiDocument, dir: &std::path::Path) {
    let t0 = Instant::now();
    let project = lumino_export::LuminoProject::from_midi_document(doc);
    let build_ms = elapsed_ms(t0);
    stats.record_detail(
        "工程导出：构建 LuminoProject",
        build_ms,
        format!("{} 轨", project.tracks.len()),
    );

    let entry_path = dir.join("project.lmpj");
    let t1 = Instant::now();
    lumino_export::save_project_to_folder_with_entry(&project, &entry_path, 128)
        .expect("工程文件夹导出失败");
    let export_ms = elapsed_ms(t1);
    assert!(entry_path.exists(), "工程入口文件应已写出");
    stats.record_detail(
        "工程导出：文件夹+入口（含瀑布流）",
        export_ms,
        format!("入口 {}", entry_path.display()),
    );
    drop(project);
}

/// 从文档构建 `MidiExportData`（与导出测试夹具同口径，含首轨 tempo/拍号）。
fn build_midi_export_data(doc: &MidiDocument) -> MidiExportData {
    let notes: Vec<MidiNoteEvent> = doc
        .track_notes(data::TRACK)
        .iter()
        .map(|n| MidiNoteEvent {
            tick: n.start_tick,
            channel: n.channel,
            key: n.key,
            velocity: n.velocity,
            release_velocity: n.release_velocity,
            duration: n.length(),
        })
        .collect();
    let tracks = vec![
        MidiTrackData {
            tempos: vec![MidiTempoEvent {
                tick: 0,
                tempo: 500_000,
            }],
            time_signatures: vec![MidiTimeSignatureEvent {
                tick: 0,
                numerator: 4,
                denominator: 2,
                clocks_per_tick: 24,
                notated_32nd_notes_per_beat: 8,
            }],
            ..Default::default()
        },
        MidiTrackData {
            notes,
            name: Some("Setup".to_string()),
            ..Default::default()
        },
    ];
    MidiExportData {
        options: MidiExportOptions {
            format: 1,
            ppqn: doc.division,
        },
        tracks,
    }
}

fn elapsed_ms(t0: Instant) -> f64 {
    t0.elapsed().as_secs_f64() * 1000.0
}
