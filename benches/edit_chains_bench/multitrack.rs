//! 多轨 2000W 音符编辑链路基准：多轨批量插入与走带跨轨全选删除。
//!
//! 数据集与单轨基准共用同一批 20,000,000 随机音符：按轮转分摊到 N 条音轨
//! （文档保留轨道 0 为空白 Conductor，音符落在 1..=N，各轨按 tick 有序）。
//! 每条链路与单轨口径一致，拆三行：文档提交 / 下一帧消费 / 完整链路。

use std::collections::HashSet;
use std::time::Instant;

use crate::data;
use crate::ops::record_phases;
use crate::stats::BenchStats;

/// 多轨批量插入：每条音轨走生产 `batch_insert_events_to_track`。
///
/// 输入在计时前按轮转分摊（与单轨基准的输入拷贝不计时同口径）；计时包含
/// 逐轨批量排序/分块写入与生产素材放置路径同款的受影响轨标脏。
pub fn run_multitrack_insert(
    stats: &mut BenchStats,
    random_notes: &[lumino_midi_model::NoteEvent],
    total_ticks: u32,
    track_count: usize,
    cycles: usize,
) {
    let track_count = track_count.max(1);
    for _ in 0..cycles {
        let mut editor = data::build_empty_multi_track_editor(track_count, total_ticks);
        // 轮转分摊到各轨；每轨内部保持随机输入顺序（覆盖排序/分块构建成本）。
        let tracks = data::split_notes_round_robin(random_notes, track_count);
        let total_notes: usize = tracks.iter().map(Vec::len).sum();

        let t0 = Instant::now();
        let batches: Vec<(usize, Vec<lumino_midi_model::NoteEvent>)> = tracks
            .into_iter()
            .enumerate()
            .map(|(idx, track_notes)| (idx + 1, track_notes))
            .collect();
        let results = editor
            .editor_state
            .data
            .batch_insert_events_to_tracks(batches);
        let inserted_total: usize = results.iter().map(|(_, inserted, _)| *inserted).sum();
        // 与生产素材放置（write_placement_tracks/commit_placement_history）一致：
        // 批量写入后显式标脏全部受影响轨，当前轨由插入路径自身标主轨段重建。
        let affected: HashSet<usize> = results
            .iter()
            .filter(|(_, inserted, _)| *inserted > 0)
            .map(|(track_id, _, _)| *track_id)
            .collect();
        editor
            .editor_state
            .data
            .mark_track_notes_changed_for(Some(affected));
        let submit_ms = elapsed_ms(t0);

        assert_eq!(
            data::total_note_count(&editor),
            total_notes,
            "多轨批量插入后音符总数应等于输入数"
        );
        assert_eq!(inserted_total, total_notes, "多轨批量插入返回计数不符");
        record_phases(
            stats,
            (
                "多轨音符插入（提交）",
                "多轨音符插入（下一帧消费）",
                "多轨音符插入（完整链路）",
            ),
            submit_ms,
            &mut editor,
            format!("{track_count} 轨 | 插入 {total_notes} 条"),
        );
    }
}

/// 多轨走带全选删除：`arrange_select_all_notes` 建立跨轨选区（用户动作不计时），
/// 删除走生产 `arrange_delete_selected_notes` 跨轨扫描与区间归并删除。
pub fn run_multitrack_delete(
    stats: &mut BenchStats,
    notes: &[lumino_midi_model::NoteEvent],
    total_ticks: u32,
    track_count: usize,
    cycles: usize,
) {
    let track_count = track_count.max(1);
    for _ in 0..cycles {
        let tracks = data::split_notes_round_robin(notes, track_count);
        let mut editor = data::build_multi_track_editor_from_tracks(tracks, total_ticks);
        let before = data::total_note_count(&editor);
        assert!(
            editor.arrange_select_all_notes(),
            "多轨走带全选应建立跨轨选区"
        );

        let t0 = Instant::now();
        let deleted = editor.arrange_delete_selected_notes();
        let submit_ms = elapsed_ms(t0);
        assert_eq!(deleted, before, "跨轨全选删除应删除全部音符");
        assert_eq!(
            data::total_note_count(&editor),
            0,
            "跨轨全选删除后所有音轨应为空"
        );
        record_phases(
            stats,
            (
                "多轨删除（走带全选·提交）",
                "多轨删除（走带全选·消费）",
                "多轨删除（走带全选·完整链路）",
            ),
            submit_ms,
            &mut editor,
            format!("{track_count} 轨 | 删除 {deleted} 条"),
        );
    }
}

fn elapsed_ms(t0: Instant) -> f64 {
    t0.elapsed().as_secs_f64() * 1000.0
}
