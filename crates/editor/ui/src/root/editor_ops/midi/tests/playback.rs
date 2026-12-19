use super::common::*;
use crate::editor::note::Note;
use crate::message::Message;
use crate::playback::PlaybackState;
use crate::root::Root;
use crate::toolbar;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::thread;
use std::time::Duration;

/// 起播命令屏障 + 有界条件等待：确认 Play 已被播放线程处理，再泵帧直到 `ready` 成立。
///
/// `ready` 拿到 `&mut Root`，可查询管理器状态；计数器等外部状态由调用闭包自行捕获。
fn start_and_wait(root: &mut Root, mut ready: impl FnMut(&mut Root) -> bool) -> bool {
    assert!(
        root.playback
            .manager
            .as_mut()
            .is_some_and(|manager| manager.flush_commands()),
        "播放线程应在超时内处理完起播命令"
    );
    wait_until(Duration::from_secs(2), || {
        root.update_playback();
        ready(&mut *root)
    })
}

/// 读取引擎播放头位置；管理器缺失时用带上下文的断言报错。
fn engine_tick(root: &Root) -> f32 {
    root.playback
        .manager
        .as_ref()
        .expect("播放管理器应在 Play 后存在")
        .current_tick()
}

/// 端到端测试：验证引擎线程实际发送了 MIDI note_on 消息
#[test]
fn test_end_to_end_note_actually_plays() {
    let mut root = create_root();

    // 添加一个在 tick 0 的音符
    crate::root::editor_ops::midi::tests::common::attach_test_document(&mut root);
    root.editor.editor_state.data.insert_note(
        root.editor.editor_state.data.current_track,
        Note::new(0.0, 60, 480.0),
    );

    // 设置 MIDI 输出（使用可计数的 mock）
    let note_on_count = Arc::new(AtomicU32::new(0));
    let note_off_count = Arc::new(AtomicU32::new(0));

    let on_count = Arc::clone(&note_on_count);
    let off_count = Arc::clone(&note_off_count);

    let mock_output = Box::new(MockOutput::with_counters(on_count, off_count));

    root.set_midi_output(mock_output);
    assert!(root.playback.pending_midi_output.is_some());

    // 发送 Play 消息
    root.update(Message::Toolbar(toolbar::Event::Play));
    assert!(root.playback.manager.is_some(), "播放管理器应被创建");
    assert!(
        root.playback.pending_midi_output.is_none(),
        "pending_midi_output 应被消费"
    );
    assert!(root.toolbar.is_playing, "工具栏应标记为 playing");

    // 起播屏障 + 按 note_on 计数的有界等待，取代原来的固定 50ms + 100 帧空转。
    assert!(
        start_and_wait(&mut root, |_root| {
            note_on_count.load(Ordering::Relaxed) > 0
        }),
        "端到端播放：note_on > 0 的条件应在 2 秒内满足，实际 note_on={}, note_off={}",
        note_on_count.load(Ordering::Relaxed),
        note_off_count.load(Ordering::Relaxed)
    );

    let on_count = note_on_count.load(Ordering::Relaxed);
    let off_count = note_off_count.load(Ordering::Relaxed);

    tracing::info!("端到端测试: note_on={}, note_off={}", on_count, off_count);

    // 停止播放
    root.update(Message::Toolbar(toolbar::Event::Stop));

    // 断言：至少应该有一个 note_on 被发送
    assert!(
        on_count > 0,
        "端到端播放失败：引擎线程没有发送任何 note_on 消息。\
         这意味着 pending_midi_output 没有被正确传递到引擎线程，\
         或者引擎线程没有正确发送 MIDI 消息。\
         实际 note_on={}, note_off={}",
        on_count,
        off_count
    );
}

/// 回归测试：播放中按空格暂停后，工具栏按钮状态应始终保持「暂停」，
/// 不被仍在流动的 Playing 帧翻回「播放中」——这是修复「需再按一次空格才更新」竞态的护栏。
///
/// 旧实现会在 `update_playback` 里用 `frame.state == Playing` 反写 `is_playing`，
/// 而暂停命令异步生效、引擎尚未翻态前的 Playing 帧会把刚置 false 的标志翻回 true，
/// 导致按钮卡在播放中。本测试用「暂停后持续 pump update_playback」复现并封锁该竞态。
#[test]
fn test_pause_button_state_not_overridden_by_playing_frame() {
    let mut root = create_root();
    crate::root::editor_ops::midi::tests::common::attach_test_document(&mut root);
    root.editor.editor_state.data.insert_note(
        root.editor.editor_state.data.current_track,
        Note::new(0.0, 60, 480.0),
    );
    root.set_midi_output(create_mock_output());
    assert!(root.playback.pending_midi_output.is_some());

    // 播放
    root.update(Message::Toolbar(toolbar::Event::Play));
    assert!(root.toolbar.is_playing, "播放后工具栏应标记为 playing");

    // 起播屏障 + 按「引擎已推送首个播放帧」的有界等待，取代固定 50ms 启动等待。
    // 用帧是否到达而非「仍为 Playing」作条件：即便测试机很慢导致轨尾自动停止，
    // 也不会把「起播已完成」误判为失败。
    assert!(
        start_and_wait(&mut root, |root| {
            root.playback
                .manager
                .as_ref()
                .expect("播放管理器应在 Play 后存在")
                .last_frame()
                .is_some()
        }),
        "引擎推送首个播放帧的条件应在 2 秒内满足（起播命令未被处理）"
    );

    // 暂停（等价于播放中按下空格：handle_space_shortcut -> Pause）
    root.update(Message::Toolbar(toolbar::Event::Pause));
    assert!(
        !root.toolbar.is_playing,
        "暂停后工具栏应立即标记为未播放（同步意图）"
    );

    // 等待引擎真正处理完 Pause 命令（命令队列屏障代替原来的 `sleep(20ms)`）。
    // 在此之前不调用 update_playback：`frame_rx` 有界通道（容量 8）在播放期已被
    // 每秒上千帧 Playing 灌满、此刻依旧饱和——Pause 推送的 Paused 帧在 `try_send`
    // 满时**被丢弃**，只写入 `last_frame` 缓存。这正是生产环境 bug 的复现条件。
    // 屏障回执即证明 Pause 已执行（帧已推送或按上述规则被丢弃），不依赖墙钟调度。
    assert!(
        root.playback
            .manager
            .as_mut()
            .is_some_and(|manager| manager.flush_commands()),
        "播放线程应在超时内处理完暂停命令"
    );

    // 持续驱动 update_playback。
    // - 旧实现读有界通道，先排干的 8 个陈旧 Playing 帧会把 `is_playing` 翻回 true，
    //   之后通道空、再无纠错帧，按钮永久卡在「播放中」→ 本断言失败。
    // - 修复后读 `last_frame`（永不丢帧），且只在 Stopped 时复位，恒为 false → 通过。
    // 随时间反复采样的回归护栏：改为 500ms 截止时间驱动，1ms 仅为采样节拍。
    let sample_deadline = std::time::Instant::now() + Duration::from_millis(500);
    let mut sample_index = 0u32;
    while std::time::Instant::now() < sample_deadline {
        root.update_playback();
        assert!(
            !root.toolbar.is_playing,
            "暂停后第 {sample_index} 次采样不应把按钮翻回「播放中」\
             （修复丢帧 + 消除 Playing 帧竞态翻写）"
        );
        sample_index += 1;
        // 采样节拍，不是固定等待长度；截止时间由上方 deadline 控制。
        thread::sleep(Duration::from_millis(1));
    }

    // 屏障已确认 Pause 命令执行完毕，引擎状态不再是 Playing。
    if let Some(ref manager) = root.playback.manager {
        assert_ne!(
            manager.state(),
            PlaybackState::Playing,
            "暂停后引擎不应仍处于 Playing"
        );
    }

    // 收尾停止，清理可能悬挂的 note
    root.update(Message::Toolbar(toolbar::Event::Stop));
}

/// 模拟真实用户场景：先画音符，再点击播放
#[test]
fn test_draw_note_then_play() {
    let mut root = create_root();

    // 步骤1：设置 MIDI 输出（模拟启动时的初始化）
    let note_on_count = Arc::new(AtomicU32::new(0));
    let note_off_count = Arc::new(AtomicU32::new(0));

    let mock_output = Box::new(MockOutput::with_counters(
        Arc::clone(&note_on_count),
        Arc::clone(&note_off_count),
    ));

    root.set_midi_output(mock_output);
    assert!(
        root.playback.pending_midi_output.is_some(),
        "启动后 pending_midi_output 应有值"
    );

    // 步骤2：用户画一个音符
    crate::root::editor_ops::midi::tests::common::attach_test_document(&mut root);
    root.editor.editor_state.data.insert_note(
        root.editor.editor_state.data.current_track,
        Note::new(0.0, 60, 480.0),
    );
    root.editor.mark_notes_changed();

    if root.editor.notes_changed() {
        root.update_playback_notes();
        root.editor.clear_notes_changed();
    }

    // 此时 playback_manager 应该还不存在
    assert!(
        root.playback.manager.is_none(),
        "画音符后不应创建播放管理器"
    );

    // 步骤3：用户点击播放按钮
    root.update(Message::Toolbar(toolbar::Event::Play));

    assert!(
        root.playback.manager.is_some(),
        "点击播放后应创建播放管理器"
    );
    assert!(
        root.playback.pending_midi_output.is_none(),
        "pending_midi_output 应被消费"
    );

    // 起播屏障 + 按 note_on 计数的有界等待，取代原来的固定 50ms + 100 帧空转。
    assert!(
        start_and_wait(&mut root, |_root| {
            note_on_count.load(Ordering::Relaxed) > 0
        }),
        "画音符后播放：note_on > 0 的条件应在 2 秒内满足，实际 note_on={}, note_off={}",
        note_on_count.load(Ordering::Relaxed),
        note_off_count.load(Ordering::Relaxed)
    );

    let on_count = note_on_count.load(Ordering::Relaxed);
    let off_count = note_off_count.load(Ordering::Relaxed);

    tracing::info!(
        "画音符后播放测试: note_on={}, note_off={}",
        on_count,
        off_count
    );

    root.update(Message::Toolbar(toolbar::Event::Stop));

    assert!(
        on_count > 0,
        "画音符后播放失败：没有发送 note_on。实际 note_on={}, note_off={}",
        on_count,
        off_count
    );
}

/// Root 级胶水测试：经卷帘面板（sidebar）设置独奏，验证最终经默认输出链路过滤播放。
///
/// 覆盖 `update_playback_track_states` 适配器：sidebar.tracks（id 与 document 音轨索引对齐）
/// → 播放状态向量 → 引擎过滤。这是引擎/管理器单测之外唯一尚未端到端覆盖的环节。
#[test]
fn test_solo_via_sidebar_filters_root_playback() {
    let mut root = create_root();

    // 挂载 2 轨 document（当前轨 = 1）
    attach_test_document(&mut root);

    // 用真实路径填充 sidebar.tracks（id 与 document 音轨索引对齐）
    root.sidebar.update_tracks_from_midi(&[
        (0usize, Some("Track 0".to_string()), 0u64, 0u8, 0u8),
        (1usize, Some("Track 1".to_string()), 0u64, 0u8, 0u8),
    ]);

    // 两条轨各写一个 tick=0 的音符（不同键，便于计数区分）
    root.editor
        .editor_state
        .data
        .insert_note(0, Note::new(0.0, 60, 480.0));
    root.editor
        .editor_state
        .data
        .insert_note(1, Note::new(0.0, 64, 480.0));

    // 设置可计数 mock 输出
    let note_on_count = Arc::new(AtomicU32::new(0));
    let note_off_count = Arc::new(AtomicU32::new(0));
    root.set_midi_output(Box::new(MockOutput::with_counters(
        Arc::clone(&note_on_count),
        Arc::clone(&note_off_count),
    )));

    // 先无独奏播放一次（驱动管理器创建），随后停止。
    root.update(Message::Toolbar(toolbar::Event::Play));
    assert!(root.playback.manager.is_some(), "播放应创建管理器");
    // 起播屏障 + 按引擎推进位置的有界等待，取代固定 50ms + 30 帧空转。
    assert!(
        start_and_wait(&mut root, |root| engine_tick(root) > 100.0),
        "首次播放：引擎 tick > 100 的条件应在 2 秒内满足，实际 tick={}",
        engine_tick(&root)
    );
    root.update(Message::Toolbar(toolbar::Event::Stop));

    // 经卷帘面板独奏轨道 0（当前轨 = 1 不在独奏内）
    root.sidebar.tracks[0].is_soloed = true;
    root.update_playback_track_states();

    // 重新计数并再次播放
    note_on_count.store(0, Ordering::Relaxed);
    note_off_count.store(0, Ordering::Relaxed);
    root.update(Message::Toolbar(toolbar::Event::Play));
    // 该测试断言精确值 == 1，不能只等「>= 1」就停：改等引擎推进到覆盖两个 tick=0 音符，
    // 再补一帧消费最后到达的播放帧后读取计数。
    assert!(
        start_and_wait(&mut root, |root| engine_tick(root) > 100.0),
        "再次播放：引擎 tick > 100 的条件应在 2 秒内满足，实际 tick={}",
        engine_tick(&root)
    );
    root.update_playback();
    let on_count = note_on_count.load(Ordering::Relaxed);
    let off_count = note_off_count.load(Ordering::Relaxed);
    root.update(Message::Toolbar(toolbar::Event::Stop));

    tracing::info!(
        "独奏过滤 Root 测试: note_on={}, note_off={}",
        on_count,
        off_count
    );

    assert_eq!(
        on_count, 1,
        "独奏轨道0后，默认输出应仅收到轨道0的 1 个 note_on，轨道1应被过滤。实际 note_on={}, note_off={}",
        on_count, off_count
    );
}

/// 测试场景：先播放（创建管理器），再画音符，再播放
#[test]
fn test_play_then_draw_then_play() {
    let mut root = create_root();

    // 设置 MIDI 输出
    let note_on_count = Arc::new(AtomicU32::new(0));
    let note_off_count = Arc::new(AtomicU32::new(0));

    let mock_output = Box::new(MockOutput::with_counters(
        Arc::clone(&note_on_count),
        Arc::clone(&note_off_count),
    ));

    root.set_midi_output(mock_output);

    // 步骤1：先添加一个音符并播放（创建播放管理器）
    crate::root::editor_ops::midi::tests::common::attach_test_document(&mut root);
    root.editor.editor_state.data.insert_note(
        root.editor.editor_state.data.current_track,
        Note::new(0.0, 60, 480.0),
    );
    root.update(Message::Toolbar(toolbar::Event::Play));
    assert!(root.playback.manager.is_some(), "第一次播放应创建管理器");

    // 停止：命令屏障确认 Stop 已执行，取代固定 50ms 等待。
    root.update(Message::Toolbar(toolbar::Event::Stop));
    assert!(
        root.playback
            .manager
            .as_mut()
            .is_some_and(|manager| manager.flush_commands()),
        "播放线程应在超时内处理完停止命令"
    );

    // 步骤2：再画一个音符（document 已挂载，直接插入）
    root.editor.editor_state.data.insert_note(
        root.editor.editor_state.data.current_track,
        Note::new(480.0, 64, 480.0),
    );
    root.editor.mark_notes_changed();

    if root.editor.notes_changed() {
        root.update_playback_notes();
        root.editor.clear_notes_changed();
    }

    // 步骤3：再次播放
    root.update(Message::Toolbar(toolbar::Event::Play));

    // 起播屏障 + 按 note_on>=2 的有界等待，取代固定 50ms + 100 帧空转。
    assert!(
        start_and_wait(&mut root, |_root| {
            note_on_count.load(Ordering::Relaxed) >= 2
        }),
        "先播再画再播：note_on >= 2 的条件应在 2 秒内满足，实际 note_on={}, note_off={}",
        note_on_count.load(Ordering::Relaxed),
        note_off_count.load(Ordering::Relaxed)
    );

    let on_count = note_on_count.load(Ordering::Relaxed);
    let off_count = note_off_count.load(Ordering::Relaxed);

    tracing::info!(
        "先播再画再播测试: note_on={}, note_off={}",
        on_count,
        off_count
    );

    root.update(Message::Toolbar(toolbar::Event::Stop));

    assert!(
        on_count >= 2,
        "先播再画再播失败：期望至少2个 note_on，实际 note_on={}, note_off={}",
        on_count,
        off_count
    );
}

/// REND-018：加载工程后拖动演奏指示线 → 惰性创建播放管理器 → 应从拖动位置起播。
#[test]
fn test_first_play_starts_from_dragged_playhead() {
    let mut root = create_root();
    attach_test_document(&mut root);
    add_two_test_notes(&mut root);
    root.set_midi_output(create_mock_output());
    assert!(root.playback.manager.is_none(), "加载后管理器应惰性未创建");

    // 拖动指示线到 240 tick，随后播放
    root.editor.playback_position = 240.0;
    root.update(Message::Toolbar(toolbar::Event::Play));
    let manager = root
        .playback
        .manager
        .as_ref()
        .expect("播放消息后管理器应被创建");

    // 等待引擎处理命令后的**第一个非零位置**：修复后应≈240（seek 先于 play 入队）；
    // 未修复时从 0 播起、首个非零位置远小于 240（该断言可区分两种实现）。
    // 已是「截止时间 + 状态条件」的有界轮询，2ms 仅为轮询节拍，不是固定等待。
    let deadline = std::time::Instant::now() + Duration::from_millis(500);
    let mut tick = manager.current_tick();
    while tick <= 0.5 && std::time::Instant::now() < deadline {
        thread::sleep(Duration::from_millis(2));
        tick = manager.current_tick();
    }
    assert!(
        tick >= 240.0 - 1.0,
        "首播应从拖动位置起播（期望≈240，实际 {tick}）"
    );

    root.update(Message::Toolbar(toolbar::Event::Stop));
}
