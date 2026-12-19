use crate::editor::note::Note;
use crate::root::Root;
use lumino_core::storage::config::UiConfig;
use std::sync::Arc;
use std::sync::atomic::AtomicU32;
use std::time::{Duration, Instant};

/// 模拟 MIDI 输出连接，用于测试 playback 流程
pub struct MockOutput {
    note_on_count: Option<Arc<AtomicU32>>,
    note_off_count: Option<Arc<AtomicU32>>,
    cc_count: Option<Arc<AtomicU32>>,
    pb_count: Option<Arc<AtomicU32>>,
    /// 记录最后收到的 CC 参数（通道为 REND-002 全局通道 u16）
    pub last_cc: std::sync::Mutex<Option<(u16, u8, u8)>>,
    /// 记录最后收到的 PitchBend 参数（通道为 REND-002 全局通道 u16）
    pub last_pb: std::sync::Mutex<Option<(u16, f32)>>,
}

impl MockOutput {
    /// 创建一个不计数的 Mock 输出
    pub fn new() -> Self {
        Self {
            note_on_count: None,
            note_off_count: None,
            cc_count: None,
            pb_count: None,
            last_cc: std::sync::Mutex::new(None),
            last_pb: std::sync::Mutex::new(None),
        }
    }

    /// 创建带计数器的 Mock 输出
    pub fn with_counters(note_on_count: Arc<AtomicU32>, note_off_count: Arc<AtomicU32>) -> Self {
        Self {
            note_on_count: Some(note_on_count),
            note_off_count: Some(note_off_count),
            cc_count: None,
            pb_count: None,
            last_cc: std::sync::Mutex::new(None),
            last_pb: std::sync::Mutex::new(None),
        }
    }

    /// 创建带完整计数器的 Mock 输出（含 CC 和 PB）
    pub fn with_all_counters(
        note_on_count: Arc<AtomicU32>,
        note_off_count: Arc<AtomicU32>,
        cc_count: Arc<AtomicU32>,
        pb_count: Arc<AtomicU32>,
    ) -> Self {
        Self {
            note_on_count: Some(note_on_count),
            note_off_count: Some(note_off_count),
            cc_count: Some(cc_count),
            pb_count: Some(pb_count),
            last_cc: std::sync::Mutex::new(None),
            last_pb: std::sync::Mutex::new(None),
        }
    }
}

impl Default for MockOutput {
    fn default() -> Self {
        Self::new()
    }
}

impl lumino_midi_io::OutputConnection for MockOutput {
    fn note_on(
        &mut self,
        _ch: u16,
        _key: u8,
        _vel: u8,
    ) -> std::result::Result<(), lumino_midi_io::Error> {
        if let Some(counter) = &self.note_on_count {
            counter.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
        Ok(())
    }
    fn note_off(
        &mut self,
        _ch: u16,
        _key: u8,
        _vel: u8,
    ) -> std::result::Result<(), lumino_midi_io::Error> {
        if let Some(counter) = &self.note_off_count {
            counter.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
        Ok(())
    }
    fn control_change(
        &mut self,
        ch: u16,
        controller: u8,
        value: u8,
    ) -> std::result::Result<(), lumino_midi_io::Error> {
        // REND-002：接口为 u16 全局通道，测试按原样记录（不截断）。
        if let Some(counter) = &self.cc_count {
            counter.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
        if let Ok(mut last) = self.last_cc.lock() {
            *last = Some((ch, controller, value));
        }
        tracing::debug!(
            "MockOutput::control_change ch={} cc={} val={}",
            ch,
            controller,
            value
        );
        Ok(())
    }
    fn program_change(
        &mut self,
        _ch: u16,
        _program: u8,
    ) -> std::result::Result<(), lumino_midi_io::Error> {
        Ok(())
    }
    fn pitch_bend(
        &mut self,
        ch: u16,
        value: f32,
    ) -> std::result::Result<(), lumino_midi_io::Error> {
        // REND-002：接口为 u16 全局通道，测试按原样记录（不截断）。
        if let Some(counter) = &self.pb_count {
            counter.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
        if let Ok(mut last) = self.last_pb.lock() {
            *last = Some((ch, value));
        }
        Ok(())
    }
    fn channel_pressure(
        &mut self,
        _ch: u16,
        _pressure: u8,
    ) -> std::result::Result<(), lumino_midi_io::Error> {
        Ok(())
    }
    fn poly_pressure(
        &mut self,
        _ch: u16,
        _key: u8,
        _pressure: u8,
    ) -> std::result::Result<(), lumino_midi_io::Error> {
        Ok(())
    }
    fn send_raw(&mut self, _data: [u8; 3]) -> std::result::Result<(), lumino_midi_io::Error> {
        Ok(())
    }
    fn close(self: Box<Self>) {}
}

/// REND-002：显式加入播放能力扩展（测试用默认实现）。
impl lumino_midi_io::PlaybackOutput for MockOutput {}

/// 辅助函数：创建带默认配置的 Root
pub fn create_root() -> Root {
    Root::new(&UiConfig::default())
}

/// 辅助函数：创建 MockOutput
pub fn create_mock_output() -> Box<MockOutput> {
    Box::new(MockOutput::new())
}

/// 构造最小 2 轨 MidiDocument（音符写入 document，单一权威源）
fn make_test_document() -> lumino_midi_loader::MidiDocument {
    lumino_midi_loader::MidiDocument {
        notes: vec![
            lumino_midi_loader::ChunkedList::new(),
            lumino_midi_loader::ChunkedList::new(),
        ],
        tempo_changes: vec![(0, 120.0)],
        time_signatures: vec![(0, 4, 4)],
        key_signatures: vec![],
        control_events: lumino_midi_loader::ChunkedList::new(),
        lyrics: vec![],
        markers: vec![],
        text_events: vec![],
        sys_ex: vec![],
        track_names: vec![Some("Track 0".into()), Some("Track 1".into())],
        total_ticks: 0,
        track_count: 2,
        tracks: lumino_midi_loader::TrackManager::new(2),
        division: 480,
        track_ports: vec![0, 0],

        track_max_end_ticks: lumino_midi_loader::MidiDocument::new_track_max_ticks(2),
    }
}

/// 挂载测试 document 到 Root（当前轨 = 1）
pub fn attach_test_document(root: &mut Root) {
    let doc = make_test_document();
    root.set_midi_document(doc);
    root.editor.editor_state.data.current_track = 1;
}

/// 添加两个测试音符（写入 document 当前轨，单一权威源）
pub fn add_two_test_notes(root: &mut Root) {
    root.editor.editor_state.data.insert_note(
        root.editor.editor_state.data.current_track,
        Note::new(0.0, 60, 480.0),
    );
    root.editor.editor_state.data.insert_note(
        root.editor.editor_state.data.current_track,
        Note::new(480.0, 64, 480.0),
    );
}

/// 有界轮询：反复执行 `step`（内部负责泵帧 / 查询状态），直到返回 true 或超时。
///
/// 1ms 是轮询节拍，不是固定等待；超时由调用方用带上下文的断言报错。
pub(crate) fn wait_until(timeout: Duration, mut step: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        if step() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        // 1ms 只是轮询节拍：条件满足即提前返回，绝不按固定时长空等。
        std::thread::sleep(Duration::from_millis(1));
    }
}
