//! 编辑链路基准的数据集：确定性随机的 2000W 音符与编辑器装配。
//!
//! 随机字段：start_tick（在 `TICK_BASE..TICK_BASE+TICK_SPAN` 内均匀分布后排序）、
//! 长度（1..=1920）、key（0..127）、velocity（1..=127，NoteOn 力度 0 按 MIDI 语义
//! 等同 NoteOff，故随机音符不产生 0）、release_velocity（0..127）、channel（0..15）。
//! 所有链路共享同一份确定性种子数据，便于 A/B 对比。

use lumino_midi_model::{MidiDocument, NoteEvent};
use lumino_ui::editor::Editor;
use lumino_ui::editor::message::Tool;

/// 与生产编辑器默认一致的 PPQ。
pub const PPQ: u16 = 960;
/// 音轨 1（Setup）承载全部音符；轨道 0 为 Conductor（空白）。
pub const TRACK: usize = 1;
/// 文档轨道数（与新建工程一致：Conductor + Setup）。
pub const NUM_TRACKS: u16 = 2;
/// 首个音符的最小 tick，保证框选按下点可以落在音符之前的空白区。
pub const TICK_BASE: u32 = 10_000;
/// 随机 start_tick 的跨度（20M 音符 / 1M tick = 高密度黑乐谱分布）。
pub const TICK_SPAN: u32 = 1_000_000;
/// 最大音符长度（tick）。
pub const MAX_NOTE_LEN: u32 = 1_920;

/// 随机音符数据集。
pub struct Dataset {
    /// 已按 `start_tick` 升序排列的随机音符（其余链路装配用）。
    pub notes: Vec<NoteEvent>,
    /// 保持随机生成顺序的同一批音符（20M 乱序批量插入基准用）。
    pub random_insert_notes: Vec<NoteEvent>,
    /// 文档总 tick（最后一个音符结束位置 + 1）。
    pub total_ticks: u32,
}

/// xorshift64* 伪随机数（固定种子可复现，不引入额外依赖）。
struct XorShift64 {
    state: u64,
}

impl XorShift64 {
    fn new(seed: u64) -> Self {
        Self {
            state: if seed == 0 {
                0x9E37_79B9_7F4A_7C15
            } else {
                seed
            },
        }
    }

    #[inline]
    fn next_u64(&mut self) -> u64 {
        let mut x = self.state;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.state = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    #[inline]
    fn next_u32(&mut self) -> u32 {
        (self.next_u64() >> 32) as u32
    }
}

/// 生成 `count` 条确定性随机音符。
///
/// `notes` 为按 `start_tick` 排序后的版本（供其余链路装配）；
/// `random_insert_notes` 保留生成时的乱序，供批量插入基准使用。
pub fn generate_random_notes(count: usize, seed: u64) -> Dataset {
    let mut rng = XorShift64::new(seed);
    let mut notes = Vec::with_capacity(count);
    let mut max_end = 0u32;
    for _ in 0..count {
        let start = TICK_BASE + rng.next_u32() % TICK_SPAN;
        let length = 1 + rng.next_u32() % MAX_NOTE_LEN;
        let end = start.saturating_add(length);
        max_end = max_end.max(end);
        let key = (rng.next_u32() % 128) as u8;
        let velocity = (1 + rng.next_u32() % 127) as u8;
        let release_velocity = (rng.next_u32() % 128) as u8;
        let channel = (rng.next_u32() % 16) as u8;
        notes.push(NoteEvent::new_with_release(
            start,
            end,
            key,
            velocity,
            release_velocity,
            channel,
        ));
    }
    let random_insert_notes = notes.clone();
    notes.sort_unstable_by_key(|n| n.start_tick);
    Dataset {
        notes,
        random_insert_notes,
        total_ticks: max_end.saturating_add(1),
    }
}

/// 从随机音符构建文档（生产 `batch_insert_sorted_notes_with_ids` 路径）。
pub fn build_document(notes: &[NoteEvent], total_ticks: u32) -> MidiDocument {
    let mut doc = MidiDocument::empty_with_tracks(NUM_TRACKS, PPQ);
    doc.total_ticks = total_ticks;
    doc.batch_insert_sorted_notes_with_ids(TRACK, notes.to_vec());
    doc
}

/// 把已排序音符按轮转分摊到 `track_count` 条音轨（消费输入，不复制整批数据）。
///
/// 轮转分配保证每条轨道仍按 `start_tick` 升序（输入已排序），且各轨都覆盖
/// 完整的 tick 区间；总音符数不变（多轨 2000W 测试数据）。
pub fn split_notes_into_tracks(notes: Vec<NoteEvent>, track_count: usize) -> Vec<Vec<NoteEvent>> {
    let track_count = track_count.max(1);
    let total = notes.len();
    let mut tracks: Vec<Vec<NoteEvent>> = (0..track_count)
        .map(|idx| Vec::with_capacity((total + track_count - 1 - idx) / track_count))
        .collect();
    for (idx, note) in notes.into_iter().enumerate() {
        tracks[idx % track_count].push(note);
    }
    tracks
}

/// 把已排序音符按轮转分摊到 `track_count` 条音轨（克隆输入版本，供不消费原数据的链路使用）。
pub fn split_notes_round_robin(notes: &[NoteEvent], track_count: usize) -> Vec<Vec<NoteEvent>> {
    split_notes_into_tracks(notes.to_vec(), track_count)
}

/// 从各轨已排序音符构建多轨文档（轨道 0 为空白 Conductor，音符落在 1..=N）。
pub fn build_multi_track_document(tracks: Vec<Vec<NoteEvent>>, total_ticks: u32) -> MidiDocument {
    debug_assert!(!tracks.is_empty(), "多轨文档至少需要一条音符轨");
    let mut doc = MidiDocument::empty_with_tracks((tracks.len() + 1) as u16, PPQ);
    doc.total_ticks = total_ticks;
    for (idx, notes) in tracks.into_iter().enumerate() {
        let track_id = idx + 1;
        doc.batch_insert_notes_sorted(track_id, notes);
    }
    doc
}

/// 用给定文档装配编辑器（当前轨、视图与关闭协作同步；与生产未连接协作一致）。
pub fn editor_with_document(document: MidiDocument, current_track: usize) -> Editor {
    let mut editor = Editor::new();
    editor.editor_state.data.document = Some(document);
    editor.editor_state.data.current_track = current_track;
    editor.editor_state.data.set_collab_sync_enabled(false);
    editor
}

/// 装配多轨文档编辑器：轨道 0 为 Conductor，1..=N 为音符轨，当前轨落在首条音符轨。
pub fn build_multi_track_editor_from_tracks(
    tracks: Vec<Vec<NoteEvent>>,
    total_ticks: u32,
) -> Editor {
    let doc = build_multi_track_document(tracks, total_ticks);
    let mut editor = editor_with_document(doc, 1);
    configure_editor_view(&mut editor, total_ticks);
    editor
}

/// 装配空的多轨编辑器（多轨批量插入基准的初始状态）。
pub fn build_empty_multi_track_editor(track_count: usize, total_ticks: u32) -> Editor {
    let track_count = track_count.max(1);
    let mut doc = MidiDocument::empty_with_tracks((track_count + 1) as u16, PPQ);
    doc.total_ticks = total_ticks;
    let mut editor = editor_with_document(doc, 1);
    configure_editor_view(&mut editor, total_ticks);
    editor
}

/// 文档内全部音轨的音符总数。
pub fn total_note_count(editor: &Editor) -> usize {
    editor
        .editor_state
        .data
        .document
        .as_ref()
        .map(|doc| doc.notes.iter().map(|track| track.len()).sum())
        .unwrap_or(0)
}

/// 装配编辑器：文档、当前轨、视图参数与本地编辑开关。
pub fn build_editor(notes: &[NoteEvent], total_ticks: u32) -> Editor {
    let mut editor = Editor::new();
    editor.editor_state.data.document = Some(build_document(notes, total_ticks));
    editor.editor_state.data.current_track = TRACK;
    // 与生产「未连接协作」路径一致：关闭同步载荷构建。
    editor.editor_state.data.set_collab_sync_enabled(false);
    configure_editor_view(&mut editor, total_ticks);
    editor
}

/// 装配空文档编辑器（批量插入基准的初始状态）。
pub fn build_empty_editor(total_ticks: u32) -> Editor {
    let mut doc = MidiDocument::empty_with_tracks(NUM_TRACKS, PPQ);
    doc.total_ticks = total_ticks;
    let mut editor = Editor::new();
    editor.editor_state.data.document = Some(doc);
    editor.editor_state.data.current_track = TRACK;
    editor.editor_state.data.set_collab_sync_enabled(false);
    configure_editor_view(&mut editor, total_ticks);
    editor
}

fn configure_editor_view(editor: &mut Editor, total_ticks: u32) {
    let view = &mut editor.editor_state.view;
    view.ppq = PPQ;
    view.key_count = 128;
    view.visible_key_count = 128;
    view.total_ticks = total_ticks;
}

/// 框选全链路所需视图配置（zoom=1/scroll=0 → x=tick、y=127-key）。
pub fn configure_marquee(editor: &mut Editor, total_ticks: u32) {
    editor.editor_state.tool = Tool::Pointer;
    let view = &mut editor.editor_state.view;
    view.visible_key_count = 128;
    view.zoom_x = 1.0;
    view.scroll_x = 0.0;
    view.keyboard_width = 0.0;
    view.zoom_y = 1.0;
    view.scroll_y = 0.0;
    view.ruler_height = 0.0;
    view.set_snap_precision(1.0);
    editor.editor_state.canvas.size_x = total_ticks as f32 + 4_000.0;
    editor.editor_state.canvas.size_y = 200.0;
}
