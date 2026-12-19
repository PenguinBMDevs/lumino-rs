//! 编辑器交互链路基准：音符插入 / 批量选中 / 复制粘贴 / 删除 / 撤销重做。
//!
//! 每条链路每轮都从同一份随机音符集重新装配编辑器（装配不计时），
//! 保证各轮从同一基态出发、结果可校验。
//!
//! 数据层写入是「延迟消费」的：提交阶段只改分块结构 / 记录增量事件 / 置脏标记，
//! 真正的渲染实例重建发生在下一帧 UI 线程。因此每条修改链路口径统一拆为三行：
//! - `文档提交`：数据层操作本身；
//! - `下一帧消费`：生产渲染脏状态消费（`consume::consume_next_frame`，含
//!   `TrackDelta` 实例重建，不含渲染线程 GPU 上传/绘制）；
//! - `完整链路`：提交 + 消费。

use std::time::Instant;

use lumino_ui::editor::Editor;
use lumino_ui::editor::message::{EditorAction, Point2};

use crate::consume::{ConsumeStats, consume_next_frame};
use crate::data;
use crate::stats::BenchStats;

/// 记录「文档提交 / 下一帧消费 / 完整链路」三行，返回消费统计。
pub(super) fn record_phases(
    stats: &mut BenchStats,
    names: (&'static str, &'static str, &'static str),
    submit_ms: f64,
    editor: &mut Editor,
    submit_detail: String,
) -> ConsumeStats {
    let consumed = consume_next_frame(editor);
    stats.record_detail(names.0, submit_ms, submit_detail);
    stats.record_detail(names.1, consumed.ms, consumed.detail());
    stats.record_detail(
        names.2,
        submit_ms + consumed.ms,
        format!(
            "消费实例 {} 条 | 事件 {} 条",
            consumed.instances, consumed.events
        ),
    );
    consumed
}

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
        let submit_ms = elapsed_ms(t0);
        assert_eq!(
            editor.editor_state.data.current_track_note_count(),
            random_notes.len(),
            "批量插入后音符数应等于插入数"
        );
        record_phases(
            stats,
            (
                "音符插入（文档提交）",
                "音符插入（下一帧消费）",
                "音符插入（完整链路）",
            ),
            submit_ms,
            &mut editor,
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
        record_phases(
            stats,
            (
                "音符粘贴（文档提交）",
                "音符粘贴（下一帧消费）",
                "音符粘贴（完整链路）",
            ),
            paste_ms,
            &mut editor,
            format!("插入 {} 条", after - before),
        );
    }
}

/// 链路 4：音符删除（全选批量删除 + 中部 10% 连续区间对照删除）。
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
        record_phases(
            stats,
            (
                "音符删除（全选·提交）",
                "音符删除（全选·消费）",
                "音符删除（全选·完整）",
            ),
            full_ms,
            &mut editor,
            format!("删除 {} 条", notes.len()),
        );
        // 删除后旧音符块由撤销快照持有（COW 共享），真正释放发生在清空历史时。
        let t_release = Instant::now();
        editor.editor_state.data.history.clear();
        let release_ms = elapsed_ms(t_release);
        stats.record_detail(
            "音符删除（全选·释放撤销快照）",
            release_ms,
            format!("释放 {} 条旧音符块", notes.len()),
        );

        // 中部 10%：整块对齐（旧口径对照）与错块（覆盖 COW 边界块复制 + 块内压缩）
        run_mid_delete(stats, notes, total_ticks, false);
        run_mid_delete(stats, notes, total_ticks, true);
    }
}

/// 中部 10% 连续区间删除；`misaligned = true` 时故意错开 500k 分块边界，
/// 覆盖跨块局部压缩与 COW 边界块复制（旧基准对齐到整块，只走整块丢弃）。
fn run_mid_delete(
    stats: &mut BenchStats,
    notes: &[lumino_midi_model::NoteEvent],
    total_ticks: u32,
    misaligned: bool,
) {
    const BLOCK: usize = 500_000;
    let total = notes.len();
    let span = (total / 10).max(1);
    let aligned_start = total / 2 - span / 2;
    let start = if misaligned && aligned_start.is_multiple_of(BLOCK) {
        (aligned_start + (span / 4).clamp(1, 123_457)).min(total.saturating_sub(span))
    } else {
        aligned_start
    };
    let end = (start + span).min(total);
    assert!(start < end, "中部删除区间应非空");
    let mut editor = data::build_editor(notes, total_ticks);
    {
        let set = &mut editor.editor_state.interaction.selected_notes;
        set.clear();
        set.reserve(end - start);
        for i in start..end {
            set.insert(i);
        }
    }
    let expected_left = total - (end - start);
    let t = Instant::now();
    editor.delete_selected_notes();
    let submit_ms = elapsed_ms(t);
    assert_eq!(
        editor.editor_state.data.current_track_note_count(),
        expected_left,
        "区间删除后剩余音符数不符"
    );
    let names = if misaligned {
        (
            "音符删除（中部10%错块·提交）",
            "音符删除（中部10%错块·消费）",
            "音符删除（中部10%错块·完整）",
        )
    } else {
        (
            "音符删除（中部10%整块·提交）",
            "音符删除（中部10%整块·消费）",
            "音符删除（中部10%整块·完整）",
        )
    };
    record_phases(
        stats,
        names,
        submit_ms,
        &mut editor,
        format!(
            "删除 {} 条 | 区间 [{}..{}) | 尾段 {} 条",
            end - start,
            start,
            end,
            total - end
        ),
    );
    // 撤销快照持有删除前的整轨块；清空历史时释放（错块删除会多释放两份 COW 边界原块）。
    let release_name = if misaligned {
        "音符删除（中部10%错块·释放快照）"
    } else {
        "音符删除（中部10%整块·释放快照）"
    };
    let t_release = Instant::now();
    editor.editor_state.data.history.clear();
    let release_ms = elapsed_ms(t_release);
    stats.record_detail(
        release_name,
        release_ms,
        format!("释放旧轨快照 {} 条", total),
    );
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
        // 删除后的下一帧消费不计入撤销测量：真实交互里撤销发生在前序脏区消费之后。
        let _ = consume_next_frame(&mut editor);

        let t0 = Instant::now();
        let undone = editor.undo();
        let undo_ms = elapsed_ms(t0);
        assert!(undone, "撤销应成功");
        assert_eq!(
            editor.editor_state.data.current_track_note_count(),
            notes.len(),
            "撤销后应恢复全部音符"
        );
        record_phases(
            stats,
            (
                "撤销（删除回退·提交）",
                "撤销（删除回退·消费）",
                "撤销（删除回退·完整）",
            ),
            undo_ms,
            &mut editor,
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
        record_phases(
            stats,
            (
                "重做（删除重放·提交）",
                "重做（删除重放·消费）",
                "重做（删除重放·完整）",
            ),
            redo_ms,
            &mut editor,
            format!("重放删除 {} 条", notes.len()),
        );
    }
}

fn elapsed_ms(t0: Instant) -> f64 {
    t0.elapsed().as_secs_f64() * 1000.0
}
