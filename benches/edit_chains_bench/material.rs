//! 素材（`.lmmaterial`）单轨 / 多轨模式导出与加载全链路基准。
//!
//! 导出链路（生产 `handle_export_material` + `save_material`）：
//! 选区解析（走带全选 / 卷帘全选）→ 构建素材工程 → 保存归档（含工程克隆、
//! 分轨编码、归档压缩写盘）→ 释放工程；
//! 加载链路（生产 `load_material_project` + 打开文档后首帧）：
//! 读取归档 + 解码 + 重建 `MidiDocument` → 装入 `Root` → 下一帧 UI 线程消费
//! （重建整轨 `NoteInstance` 载荷，不含渲染线程 GPU）；
//! 素材库加载（生产 `MaterialEntry::resolve_user`）：扫描解析 + 放置预览构建。
//!
//! 单轨模式：全部 2000W 音符在一条音轨，选区来自钢琴卷帘；
//! 多轨模式：同一批 2000W 音符按轮转分摊到 N 条音轨，选区来自走带全选。

use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use lumino_core::storage::config::UiConfig;
use lumino_midi_model::{MidiDocument, NoteEvent};
use lumino_project::project::material::{build_material_project_from_selection, save_material};
use lumino_ui::editor::EditView;
use lumino_ui::right_sidebar::material::MaterialEntry;
use lumino_ui::{Root, selection_tracks_to_note_data};

use crate::consume::consume_next_frame;
use crate::data;
use crate::stats::BenchStats;

/// 单个模式的全部输出行名（统计表按名称累计样本）。
struct MaterialRows {
    export_build: &'static str,
    export_save: &'static str,
    export_full: &'static str,
    load_decode: &'static str,
    load_consume: &'static str,
    load_full: &'static str,
    library_load: &'static str,
}

/// 单轨素材输出行。
const SINGLE_ROWS: MaterialRows = MaterialRows {
    export_build: "素材导出（单轨·选区+构建）",
    export_save: "素材导出（单轨·保存归档）",
    export_full: "素材导出（单轨·完整链路）",
    load_decode: "素材加载（单轨·读取解码）",
    load_consume: "素材加载（单轨·装入消费）",
    load_full: "素材加载（单轨·完整链路）",
    library_load: "素材库加载（单轨·扫描预览）",
};

/// 多轨素材输出行。
const MULTI_ROWS: MaterialRows = MaterialRows {
    export_build: "素材导出（多轨·选区+构建）",
    export_save: "素材导出（多轨·保存归档）",
    export_full: "素材导出（多轨·完整链路）",
    load_decode: "素材加载（多轨·读取解码）",
    load_consume: "素材加载（多轨·装入消费）",
    load_full: "素材加载（多轨·完整链路）",
    library_load: "素材库加载（多轨·扫描预览）",
};

/// 单次运行的模式上下文。
struct ModeBench<'a> {
    rows: &'static MaterialRows,
    doc: &'a MidiDocument,
    expected_tracks: usize,
    current_track: usize,
    view: EditView,
    note_count: usize,
    file_tag: &'static str,
}

/// 链路 7：素材单轨 / 多轨导出 + 加载（含素材库扫描预览），同样全链路。
///
/// 消费传入的 `notes`（多轨模式在其上按轮转拆分，不保留第二份完整副本）。
pub fn run_material(
    stats: &mut BenchStats,
    notes: Vec<NoteEvent>,
    total_ticks: u32,
    multi_track_count: usize,
    cycles: usize,
) {
    let note_count = notes.len();
    let temp_root =
        std::env::temp_dir().join(format!("lumino_material_bench_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&temp_root);
    std::fs::create_dir_all(&temp_root).expect("创建素材基准临时目录失败");

    // 加载消费阶段复用同一 Root（生产主窗口长期存活），其编辑状态会替换文档。
    let mut root = Root::new(&UiConfig::default());

    // 单轨模式：全部音符落在 Track 1（轨道 0 为空白 Conductor），选区来自卷帘全选。
    {
        let doc = data::build_document(&notes, total_ticks);
        let mode = ModeBench {
            rows: &SINGLE_ROWS,
            doc: &doc,
            expected_tracks: 1,
            current_track: data::TRACK,
            view: EditView::PianoRoll,
            note_count,
            file_tag: "single",
        };
        run_mode(stats, &mut root, &mode, &temp_root, cycles);
    }

    // 多轨模式：消费原音符集按轮转分摊到 N 轨（文档轨道 0 保留 Conductor）。
    {
        let multi_tracks = multi_track_count.max(1);
        let track_notes = data::split_notes_into_tracks(notes, multi_tracks);
        let doc = data::build_multi_track_document(track_notes, total_ticks);
        let mode = ModeBench {
            rows: &MULTI_ROWS,
            doc: &doc,
            expected_tracks: multi_tracks,
            current_track: 1,
            view: EditView::Arrangement,
            note_count,
            file_tag: "multi",
        };
        run_mode(stats, &mut root, &mode, &temp_root, cycles);
    }

    drop(root);
    let _ = std::fs::remove_dir_all(&temp_root);
}

/// 运行某一模式的导出、加载、素材库预览若干轮。
fn run_mode(
    stats: &mut BenchStats,
    root: &mut Root,
    mode: &ModeBench<'_>,
    temp_root: &Path,
    cycles: usize,
) {
    for cycle in 0..cycles {
        let cycle_dir = temp_root.join(format!("{}_{cycle}", mode.file_tag));
        let _ = std::fs::remove_dir_all(&cycle_dir);
        std::fs::create_dir_all(&cycle_dir).expect("创建素材基准轮次目录失败");
        let path = cycle_dir.join("bench.lmmaterial");

        let file_mb = export_once(stats, mode, &path);
        load_once(stats, root, mode, &path, file_mb);
        preview_once(stats, mode, &path);

        let _ = std::fs::remove_dir_all(&cycle_dir);
    }
}

/// 导出一次素材文件：选区解析 + 构建工程 + 保存归档 + 释放，返回文件大小（MB）。
fn export_once(stats: &mut BenchStats, mode: &ModeBench<'_>, path: &Path) -> f64 {
    let mut editor = data::editor_with_document(mode.doc.clone(), mode.current_track);
    match mode.view {
        EditView::PianoRoll => editor.select_all_notes(),
        EditView::Arrangement => {
            assert!(
                editor.arrange_select_all_notes(),
                "多轨素材导出应能建立走带全选选区"
            );
        }
    }

    // 生产 Host::get_selected_notes 的解析 + NoteEvent→NoteData 映射（共用 helper）。
    let t_select = Instant::now();
    let selected = selection_tracks_to_note_data(editor.resolve_selection(mode.view).into_tracks());
    let select_ms = elapsed_ms(t_select);
    // 选区缓存（走带命中扁平表）只是 UI 派生缓存；构建前释放以降低峰值内存。
    drop(editor);
    assert_eq!(
        selected.len(),
        mode.expected_tracks,
        "素材选区轨道数不符（{} 模式）",
        mode.file_tag
    );
    let selected_notes: usize = selected.iter().map(|(_, notes)| notes.len()).sum();
    assert_eq!(
        selected_notes, mode.note_count,
        "素材选区音符数应等于输入总数"
    );

    let t_build = Instant::now();
    let project = build_material_project_from_selection(mode.doc, &selected);
    let build_ms = elapsed_ms(t_build);
    assert_eq!(
        project.tracks.len(),
        mode.expected_tracks,
        "素材工程轨道数应等于选区轨道数"
    );
    assert_eq!(
        project.metadata.audio.total_notes as usize, mode.note_count,
        "素材工程音符总数应保持不变"
    );
    let t_drop_selected = Instant::now();
    drop(selected);
    let drop_selected_ms = elapsed_ms(t_drop_selected);

    let t_save = Instant::now();
    save_material(&project, "BenchMaterial", path).expect("保存素材失败");
    let save_ms = elapsed_ms(t_save);
    let file_mb = std::fs::metadata(path)
        .map(|meta| meta.len() as f64 / (1024.0 * 1024.0))
        .unwrap_or(0.0);
    assert!(file_mb > 0.0, "素材文件应已写出且非空");

    let t_drop = Instant::now();
    drop(project);
    let drop_ms = elapsed_ms(t_drop);

    let build_phase_ms = select_ms + build_ms + drop_selected_ms;
    stats.record_detail(
        mode.rows.export_build,
        build_phase_ms,
        format!(
            "{} 轨 | {} 音符 | 选区 {select_ms:.2} ms",
            mode.expected_tracks, mode.note_count
        ),
    );
    stats.record_detail(
        mode.rows.export_save,
        save_ms,
        format!("文件 {file_mb:.1} MB"),
    );
    stats.record_detail(
        mode.rows.export_full,
        build_phase_ms + save_ms + drop_ms,
        format!(
            "{} 轨 | 文件 {file_mb:.1} MB | 释放工程 {drop_ms:.2} ms",
            mode.expected_tracks
        ),
    );
    file_mb
}

/// 加载一次素材：读取解码 + 重建文档 → 装入 Root → 下一帧消费。
fn load_once(
    stats: &mut BenchStats,
    root: &mut Root,
    mode: &ModeBench<'_>,
    path: &Path,
    file_mb: f64,
) {
    let t_decode = Instant::now();
    let loaded = lumino_export::load_project(path).expect("加载素材归档失败");
    assert!(
        loaded.metadata.is_material_file(),
        "素材归档应带 material 元数据标记"
    );
    assert_eq!(
        loaded.metadata.material_track_count(),
        mode.expected_tracks,
        "素材元数据模式/轨数不符"
    );
    assert_eq!(
        loaded.metadata.audio.track_count as usize, mode.expected_tracks,
        "素材归档音轨数不符"
    );
    let parsed =
        lumino_export::project_to_parsed_midi(&loaded, path).expect("素材归档重建文档失败");
    let loaded_notes: usize = parsed
        .document
        .as_ref()
        .map(|doc| doc.notes.iter().map(|track| track.len()).sum())
        .unwrap_or(0);
    assert_eq!(loaded_notes, mode.note_count, "素材加载音符总数不符");
    drop(loaded);
    let decode_ms = elapsed_ms(t_decode);

    let document = Arc::try_unwrap(parsed.document.expect("素材解析结果应包含文档"))
        .unwrap_or_else(|arc| (*arc).clone());
    let t_consume = Instant::now();
    root.set_midi_document(document);
    let consumed = consume_next_frame(&mut root.editor);
    let consume_ms = elapsed_ms(t_consume);
    assert_eq!(
        consumed.instances, mode.note_count,
        "素材加载首帧应重建全部音符实例"
    );
    assert_eq!(consumed.events, 0, "无增量事件应保持 0");
    assert_eq!(consumed.remove_ranges, 0, "无区间删除项应保持 0");

    stats.record_detail(
        mode.rows.load_decode,
        decode_ms,
        format!(
            "文件 {file_mb:.1} MB | 重建 {} 音符 | {} 轨",
            mode.note_count, mode.expected_tracks
        ),
    );
    stats.record_detail(mode.rows.load_consume, consume_ms, consumed.detail());
    stats.record_detail(
        mode.rows.load_full,
        decode_ms + consume_ms,
        format!(
            "{} 轨 | 重建实例 {} 条",
            mode.expected_tracks, consumed.instances
        ),
    );
}

/// 素材库扫描一次（生产 `MaterialEntry::resolve_user`）：解析工程 + 放置预览。
fn preview_once(stats: &mut BenchStats, mode: &ModeBench<'_>, path: &Path) {
    let t0 = Instant::now();
    let mut entry = MaterialEntry::user(path.to_path_buf());
    entry.resolve_user();
    let preview_ms = elapsed_ms(t0);
    assert!(entry.valid, "素材库扫描应判定素材有效");
    assert_eq!(
        entry.track_count, mode.expected_tracks,
        "素材库扫描音轨数不符"
    );
    assert_eq!(
        entry.multi_track,
        mode.expected_tracks > 1,
        "素材库扫描单/多轨标记不符"
    );
    let preview_notes: usize = entry
        .preview
        .as_ref()
        .map(|preview| preview.tracks.iter().map(Vec::len).sum())
        .unwrap_or(0);
    assert_eq!(preview_notes, mode.note_count, "素材预览音符总数不符");
    stats.record_detail(
        mode.rows.library_load,
        preview_ms,
        format!("{} 轨 | 预览 {} 音符", mode.expected_tracks, preview_notes),
    );
    drop(entry);
}

fn elapsed_ms(t0: Instant) -> f64 {
    t0.elapsed().as_secs_f64() * 1000.0
}
