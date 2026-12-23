//! 新建/恢复音轨后 document 同步与 PPQ 保存链路测试

use super::*;

/// 读取 document 当前音轨数（无 document 时为 0）
fn doc_track_count(root: &Root) -> usize {
    root.editor
        .editor_state
        .data
        .document
        .as_ref()
        .map(|d| d.track_count())
        .unwrap_or(0)
}

/// 核心 BUG 复现：新建音轨 → 切换到新轨 → 放置音符。
///
/// 修复前：`AddTrack` 只更新 sidebar.tracks（UI 列表），`MidiDocument.notes`
/// 未同步扩轨；新轨 `insert_note` 因 track_id 越界静默返回 false，音符被丢弃，
/// 表现为"只能在第一个音轨放置音符"。
#[test]
fn test_add_track_expands_document_for_note_placement() {
    let mut root = create_root();
    attach_test_document(&mut root); // document 2 轨，sidebar 默认 2 轨，current_track=1

    // 用户操作：新建音轨
    root.handle_sidebar_event(crate::sidebar::Event::AddTrack);

    // document 必须同步扩展为 3 轨
    assert_eq!(
        doc_track_count(&root),
        3,
        "AddTrack 后 document 应扩展为 3 轨"
    );

    // 新音轨（id=2）必须能插入音符——修复前此处静默失败
    let new_id = root
        .sidebar
        .tracks
        .last()
        .map(|t| t.id)
        .expect("AddTrack 后 sidebar 应包含新音轨");
    assert_eq!(new_id, 2, "新音轨 id 应为 2");
    let inserted = root
        .editor
        .editor_state
        .data
        .insert_note(new_id, crate::editor::note::Note::new(0.0, 60, 480.0));
    assert!(inserted, "新音轨应能插入音符");
    assert_eq!(
        root.editor.editor_state.data.track_notes(new_id).len(),
        1,
        "新音轨应包含 1 个音符"
    );
}

/// 同类路径：在指定音轨上方/下方添加音轨，document 同样需要扩轨
#[test]
fn test_track_add_above_below_expands_document() {
    let mut root = create_root();
    attach_test_document(&mut root);

    root.handle_sidebar_event(crate::sidebar::Event::TrackAddAbove(1));
    root.handle_sidebar_event(crate::sidebar::Event::TrackAddBelow(1));

    // 两次添加：sidebar 4 轨（0/1/2/3），document 必须覆盖到最大 id
    assert_eq!(
        doc_track_count(&root),
        4,
        "添加上/下方音轨后 document 应扩展为 4 轨"
    );

    let ids: Vec<usize> = root.sidebar.tracks.iter().map(|t| t.id).collect();
    for id in ids {
        let inserted = root
            .editor
            .editor_state
            .data
            .insert_note(id, crate::editor::note::Note::new(0.0, 60, 480.0));
        assert!(inserted, "音轨 id={} 应能插入音符", id);
    }
}

/// 同类路径：协作远程音轨加入后，document 必须扩轨（此前只 push sidebar.tracks）
#[test]
fn test_add_remote_track_expands_document() {
    let mut root = create_root();
    attach_test_document(&mut root);

    root.add_remote_track(5);

    assert_eq!(doc_track_count(&root), 6, "协作远程音轨应同步扩展 document");
    let inserted = root
        .editor
        .editor_state
        .data
        .insert_note(5, crate::editor::note::Note::new(0.0, 60, 480.0));
    assert!(inserted, "协作远程音轨应能插入音符");
}

/// 同类路径：恢复已删除音轨（track_id 可能大于当前 document 轨数）
#[test]
fn test_apply_track_restored_expands_document() {
    use lumino_message::events::window::track::{TrackDeletionNote, TrackDeletionPayload};

    let mut root = create_root();
    attach_test_document(&mut root);

    let payload = TrackDeletionPayload {
        track_id: 5,
        track_name: "Restored".to_string(),
        port: 0,
        channel: 0,
        is_drum: false,
        max_tick: 480,
        original_index: 1,
        notes: vec![TrackDeletionNote {
            start_tick: 0,
            end_tick: 480,
            key: 60,
            velocity: 100,
            channel: 0,
            port: 0,
        }],
    };
    root.apply_track_restored(payload);

    assert_eq!(
        doc_track_count(&root),
        6,
        "恢复音轨后 document 应扩展为 6 轨"
    );
    assert_eq!(
        root.editor.editor_state.data.track_notes(5).len(),
        1,
        "恢复的音符应写入 document"
    );
}

// ── PPQ 修改贯穿保存链路（BUG 回归：工程文件落盘旧值 480） ──────────────

/// BUG 复现：工具栏修改 PPQ 只更新视图状态，`document.division`（单一权威源）
/// 保持旧值 480；保存工程时 `from_midi_document` 读取 document.division，
/// 导致新工程 PPQ 丢失、工程文件永远落盘 480。
#[test]
fn test_set_ppq_syncs_document_division() {
    let mut root = create_root();
    attach_test_document(&mut root);

    // 初始：视图默认 1920，测试文档构造为 480（真实场景下新工程空文档
    // 与视图同源，此处故意制造不一致以验证 set_ppq 能把 document 拉齐）
    assert_eq!(root.editor.editor_state.view.ppq, 1920);
    assert_eq!(
        root.editor
            .editor_state
            .data
            .document
            .as_ref()
            .expect("测试文档应已挂载")
            .division,
        480
    );

    // 用户经工具栏把 PPQ 改为 960
    root.set_ppq(960);

    // 视图状态同步
    assert_eq!(root.editor.editor_state.view.ppq, 960);
    // 保存链路权威源必须同步——修复前此处保持 480，工程文件落盘错误
    assert_eq!(
        root.editor
            .editor_state
            .data
            .document
            .as_ref()
            .expect("测试文档应已挂载")
            .division,
        960,
        "document.division 应随 PPQ 修改同步，保证工程文件保存新 PPQ"
    );
}

/// 无 document 时（编辑器已重置、空白工程未初始化）set_ppq 不应 panic
#[test]
fn test_set_ppq_without_document_no_panic() {
    let mut root = create_root();

    root.set_ppq(960);

    assert_eq!(root.editor.editor_state.view.ppq, 960);
    assert!(root.editor.editor_state.data.document.is_none());
}

// ── PPQ 变更后框选精度跟随工具栏「音符精度」 ──────────────────────────

/// PPQ 变更后 `snap_precision` 必须按工具栏当前「音符精度」重算，
/// 而不是停留在旧 PPQ 的 tick 值。
///
/// 机制：`Root::set_ppq` 在非 `Custom` 精度下以
/// `snap_spec.ticks(new_ppq)` 覆盖 `snap_precision`；框选 X 向量化
/// （`ViewState::snap_marquee_edges`）直接消费该值，因此自动跟随。
#[test]
fn test_set_ppq_rescales_marquee_snap_precision() {
    let mut root = create_root();
    attach_test_document(&mut root);

    // 工具栏选 1/4 音符
    root.toolbar.snap_spec = lumino_core::SnapSpec::QUARTER;

    root.set_ppq(1920);
    assert_eq!(
        root.editor.editor_state.view.snap_precision, 1920.0,
        "PPQ=1920 时 1/4 精度 = 1920 tick"
    );

    root.set_ppq(960);
    assert_eq!(
        root.editor.editor_state.view.snap_precision, 960.0,
        "PPQ 减半后 1/4 精度必须同步减半——框选量化才跟随工具栏设置"
    );

    root.set_ppq(480);
    assert_eq!(root.editor.editor_state.view.snap_precision, 480.0);

    // 切换到 1/8 精度后继续跟随 PPQ
    root.toolbar.snap_spec = lumino_core::SnapSpec::Note {
        notes: 8,
        dots: 0,
        div: 1,
    };
    root.set_ppq(960);
    assert_eq!(
        root.editor.editor_state.view.snap_precision, 480.0,
        "1/8 精度 @PPQ=960 → 480 tick"
    );
}

/// `Custom` 精度是用户指定的**绝对 tick 值**，PPQ 变更时不得被悄悄改写
/// （既有契约守卫：历史 bug 是每次改 PPQ 都硬编码回四分音符）。
#[test]
fn test_set_ppq_keeps_custom_snap_precision() {
    let mut root = create_root();
    attach_test_document(&mut root);

    root.toolbar.snap_spec = lumino_core::SnapSpec::Custom { ticks: 777 };
    root.editor.set_snap_precision(777.0);

    root.set_ppq(960);

    assert_eq!(
        root.editor.editor_state.view.snap_precision, 777.0,
        "Custom 精度为绝对 tick 值，PPQ 变更时必须保持不变"
    );
}

/// 协作回归：两方音轨数量不一致时，远端音符操作不应落到缺失/错误音轨。
///
/// 复现：对端 A 有 6 条音轨并在 track 5 创建音符，本地 B 只有 2 条音轨。
/// 修复前 `apply_remote_note_operation` 直接 `insert_note(5, ...)` 因越界静默
/// 返回 false，音符被丢弃（表现为"音轨错位/丢失"）。
/// 修复后：应用远端操作前按 `track_index` 补齐本地音轨，音符成功写入 track 5，
/// 且 document 与侧边栏同步扩展到 6 轨，无缺漏。
#[test]
fn test_remote_note_add_on_missing_track_expands_and_inserts() {
    let mut root = create_root();
    attach_test_document(&mut root); // document 2 轨，sidebar 2 轨
    assert_eq!(doc_track_count(&root), 2);

    // 对端 A（6 轨）在 track 5 创建音符并广播
    let operation = lumino_collaboration::types::NoteBatchOperation {
        action: lumino_collaboration::types::NoteAction::Add,
        notes: vec![lumino_collaboration::types::SyncNote {
            tick: 0.0,
            key: 60,
            length: 480.0,
            velocity: 100,
            channel: 0,
            track_index: 5,
        }],
        source_track: None,
        target_track: None,
        tick_offset: None,
        key_offset: None,
        timestamp: 0,
    };

    root.apply_remote_note_operation(&operation);

    // 应补齐到对端音轨数量，且音符成功写入 track 5
    assert_eq!(doc_track_count(&root), 6, "应补齐到对端音轨数量");
    assert_eq!(
        root.editor.editor_state.data.track_notes(5).len(),
        1,
        "远程音符应写入补齐后的 track 5（不再静默丢失）"
    );
    assert_eq!(
        root.sidebar.tracks.len(),
        6,
        "侧边栏也应补齐到 6 轨（无错位）"
    );
}

/// 协作回归：远程添加音轨（索引 > 本地数量）应补齐中间缺失音轨，保持连续无错位。
///
/// 复现：对端在 track 4 添加音轨，本地只有 2 轨。修复前 `add_remote_track`
/// 只在 `track_idx >= len` 时 push 单个 `id=track_idx` 的音轨，导致侧边栏出现
/// 缺漏（[0,1,4]），后续音符/渲染落到错误视觉行。
/// 修复后：按 `track_idx` 连续补齐 document 与侧边栏。
#[test]
fn test_add_remote_track_fills_gaps_without_misalignment() {
    let mut root = create_root();
    attach_test_document(&mut root); // document 2 轨，sidebar 2 轨

    root.add_remote_track(4); // 对端在 index 4 添加音轨

    assert_eq!(doc_track_count(&root), 5, "document 应补齐到 5 轨");
    let ids: Vec<usize> = root.sidebar.tracks.iter().map(|t| t.id).collect();
    assert_eq!(ids, vec![0, 1, 2, 3, 4], "侧边栏音轨应连续无缺漏");

    // 补齐后的每一条音轨都能正常插入音符（无错位）
    for id in ids {
        assert!(
            root.editor
                .editor_state
                .data
                .insert_note(id, crate::editor::note::Note::new(0.0, 60, 480.0)),
            "track {id} 应可插入音符"
        );
    }
}

/// 🔴 回归：画刷默认分配（未指定音轨）粗细超过现有轨数时，√ 应向后自动
/// 创建需要的音轨，且 **document 与 sidebar 两侧同步**——只扩 document
/// 会让新轨音符落在侧栏看不见的轨上（侧栏看不到、选不到，也无法导出
/// 对齐）；`next_track_id` 必须同步抬高，否则下一次手动加轨会复用刚
/// 建好的 id 撞号。
#[test]
fn test_brush_confirm_auto_created_tracks_sync_to_sidebar() {
    let mut root = create_root();
    attach_test_document(&mut root); // document 2 轨，sidebar 2 轨，当前轨 1

    root.editor.brush.set_thickness(3);
    root.editor
        .editor_state
        .brush_tool
        .begin_stroke((0.0, 60.0), 1);
    root.editor.editor_state.brush_tool.finish_stroke();
    let _changed = root.handle_editor_action(crate::message::EditorAction::BrushConfirm);

    assert_eq!(doc_track_count(&root), 4, "document 应向后扩到 4 轨");
    let ids: Vec<usize> = root.sidebar.tracks.iter().map(|t| t.id).collect();
    assert_eq!(
        ids,
        vec![0, 1, 2, 3],
        "sidebar 应同步补建轨 2、3（向后追加）"
    );
    assert!(
        root.sidebar.next_track_id >= 4,
        "next_track_id 应抬高到 4，避免手动加轨复用新轨 id，实际 {}",
        root.sidebar.next_track_id
    );
    assert_eq!(
        root.editor.editor_state.data.track_notes(3).len(),
        1,
        "顶层音符应落在新建轨 3"
    );
    // 视觉映射同步：新建轨出现在映射尾部，后续按视觉行选轨不错位
    assert_eq!(
        root.editor.editor_state.data.track_visual_order,
        vec![0, 1, 2, 3],
        "track_visual_order 应与 sidebar 新顺序一致"
    );
}
