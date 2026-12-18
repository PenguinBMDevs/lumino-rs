//! 编辑器交互链路基准：音符插入 / 批量选中 / 复制粘贴 / 删除 / 撤销重做。
//!
//! 每条链路每轮都从同一份随机音符集重新装配编辑器（装配不计时），
//! 保证各轮从同一基态出发、结果可校验。

use std::time::Instant;

use lumino_ui::editor::message::{EditorAction, Point2};

use crate::data;
use crate::stats::BenchStats;

/// 链路 1：音符插入（20M 随机顺序音符一次批量插入，生产编辑器批量插入路径）。
pub fn run_insert(
    stats: &mut BenchStats,
    random_notes: &[lumino_midi_model::NoteEvent],
    total_ticks: u32,
    cycles: usize,
) {
    for _ in 0..cycles {
        let mut editor = data::build_empty_editor(total_ticks);
        // 乱序输入由调用方持有，拷贝不计时（真实批量插入直接交出 Vec 所有权）；
        // 内部排序与分块建轨全部计入插入耗时。
        let input = random_notes.to_vec();
        let t0 = Instant::now();
        editor
            .editor_state
            .data
            .batch_insert_events_to_track(data::TRACK, input);
        let ms = elapsed_ms(t0);
        assert_eq!(
            editor.editor_state.data.current_track_note_count(),
            random_notes.len(),
            "批量插入后音符数应等于插入数"
        );
        stats.record_detail(
            "音符插入（20M 乱序一次批量插入）",
            ms,
            format!("插入 {} 条", random_notes.len()),
        );
    }
}

/// 链路 2a：批量选中（全选 20M：`Editor::select_all_notes`）。
pub fn run_select_all(
    stats: &mut BenchStats,
    notes: &[lumino_midi_model::NoteEvent],
    total_ticks: u32,
    cycles: usize,
) {
    for _ in 0..cycles {
        let mut editor = data::build_editor(notes, total_ticks);
        let t0 = Instant::now();
        editor.select_all_notes();
        let ms = elapsed_ms(t0);
        assert_eq!(
            editor.selected_notes_count(),
            notes.len(),
            "全选后选中数应等于轨道音符数"
        );
        stats.record_detail(
            "批量选中（全选 select_all_notes）",
            ms,
            format!("选中 {} 条", editor.selected_notes_count()),
        );
    }
}

/// 链路 2b：批量选中（框选全链路：Pressed → Moved → Released）。
pub fn run_marquee_select(
    stats: &mut BenchStats,
    notes: &[lumino_midi_model::NoteEvent],
    total_ticks: u32,
    cycles: usize,
) {
    let x0 = data::TICK_BASE as f32 - 500.0;
    let x1 = total_ticks as f32 + 500.0;
    for _ in 0..cycles {
        let mut editor = data::build_editor(notes, total_ticks);
        data::configure_marquee(&mut editor, total_ticks);

        let t0 = Instant::now();
        editor.handle_action(EditorAction::Pressed {
            pos: Point2::new(x0, 127.0),
            shift: false,
            ctrl: false,
        });
        let press_ms = elapsed_ms(t0);

        let t1 = Instant::now();
        editor.handle_action(EditorAction::Moved(Point2::new(x1, 0.0)));
        let move_ms = elapsed_ms(t1);

        let t2 = Instant::now();
        editor.handle_action(EditorAction::Released);
        let release_ms = elapsed_ms(t2);

        let selected = editor.selected_notes_count();
        assert_eq!(selected, notes.len(), "框选应覆盖全部音符");
        stats.record("批量选中（框选·按下）", press_ms);
        stats.record_detail(
            "批量选中（框选·移动全量重建）",
            move_ms,
            format!("选中 {selected} 条"),
        );
        stats.record("批量选中（框选·释放）", release_ms);
    }
}

/// 链路 3：复制粘贴（`build_clipboard_binary` + `paste_binary_payload`）。
pub fn run_copy_paste(
    stats: &mut BenchStats,
    notes: &[lumino_midi_model::NoteEvent],
    total_ticks: u32,
    cycles: usize,
) {
    for _ in 0..cycles {
        let mut editor = data::build_editor(notes, total_ticks);
        editor.select_all_notes();

        let t0 = Instant::now();
        let payload = editor
            .build_clipboard_binary(data::TRACK, data::PPQ)
            .expect("全选复制应产生二进制载荷");
        let copy_ms = elapsed_ms(t0);
        let payload_mb = payload.len() as f64 / (1024.0 * 1024.0);
        stats.record_detail(
            "音符复制（build_clipboard_binary）",
            copy_ms,
            format!("载荷 {payload_mb:.1} MB"),
        );

        let before = editor.editor_state.data.current_track_note_count();
        // 追加锚点：粘贴落在原轨末尾之后（真实「复制→粘贴到后面」交互）。
        editor.playback_position = total_ticks as f32 + 100.0;
        let t1 = Instant::now();
        let ok = editor.paste_binary_payload(&payload);
        let paste_ms = elapsed_ms(t1);
        assert!(ok, "二进制粘贴应成功");
        let after = editor.editor_state.data.current_track_note_count();
        assert_eq!(after, before * 2, "粘贴后音符数应翻倍");
        stats.record_detail(
            "音符粘贴（paste_binary_payload）",
            paste_ms,
            format!("插入 {} 条", after - before),
        );
    }
}

/// 链路 4：音符删除（全选批量删除 + 中部 50% 连续区间删除）。
pub fn run_delete(
    stats: &mut BenchStats,
    notes: &[lumino_midi_model::NoteEvent],
    total_ticks: u32,
    cycles: usize,
) {
    for _ in 0..cycles {
        // 全选删除
        let mut editor = data::build_editor(notes, total_ticks);
        editor.select_all_notes();
        let t0 = Instant::now();
        editor.delete_selected_notes();
        let full_ms = elapsed_ms(t0);
        assert_eq!(
            editor.editor_state.data.current_track_note_count(),
            0,
            "全选删除后轨道应为空"
        );
        stats.record_detail(
            "音符删除（全选批量删除）",
            full_ms,
            format!("删除 {} 条", notes.len()),
        );

        // 中部 10% 连续区间删除（跨块局部压缩 + COW 块复制）
        let mut editor = data::build_editor(notes, total_ticks);
        let start = notes.len() / 2 - notes.len() / 20;
        let end = start + notes.len() / 10;
        {
            let set = &mut editor.editor_state.interaction.selected_notes;
            set.clear();
            set.reserve(end - start);
            for i in start..end {
                set.insert(i);
            }
        }
        let expected_left = notes.len() - (end - start);
        let t1 = Instant::now();
        editor.delete_selected_notes();
        let partial_ms = elapsed_ms(t1);
        assert_eq!(
            editor.editor_state.data.current_track_note_count(),
            expected_left,
            "区间删除后剩余音符数不符"
        );
        stats.record_detail(
            "音符删除（中部 10% 连续区间）",
            partial_ms,
            format!("删除 {} 条", end - start),
        );
    }
}

/// 链路 6：撤销重做（对全选删除的 Snapshot 历史回退 / 重放）。
pub fn run_undo_redo(
    stats: &mut BenchStats,
    notes: &[lumino_midi_model::NoteEvent],
    total_ticks: u32,
    cycles: usize,
) {
    for _ in 0..cycles {
        let mut editor = data::build_editor(notes, total_ticks);
        editor.select_all_notes();
        editor.delete_selected_notes();
        assert_eq!(editor.editor_state.data.current_track_note_count(), 0);

        let t0 = Instant::now();
        let undone = editor.undo();
        let undo_ms = elapsed_ms(t0);
        assert!(undone, "撤销应成功");
        assert_eq!(
            editor.editor_state.data.current_track_note_count(),
            notes.len(),
            "撤销后应恢复全部音符"
        );
        stats.record_detail(
            "撤销（删除回退）",
            undo_ms,
            format!("恢复 {} 条", notes.len()),
        );

        let t1 = Instant::now();
        let redone = editor.redo();
        let redo_ms = elapsed_ms(t1);
        assert!(redone, "重做应成功");
        assert_eq!(
            editor.editor_state.data.current_track_note_count(),
            0,
            "重做后应再次删除全部音符"
        );
        stats.record("重做（删除重放）", redo_ms);
    }
}

fn elapsed_ms(t0: Instant) -> f64 {
    t0.elapsed().as_secs_f64() * 1000.0
}
