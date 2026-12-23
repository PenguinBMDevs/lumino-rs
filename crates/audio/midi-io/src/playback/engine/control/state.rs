//! 状态管理（update 管线）

use lumino_midi_model::multi_port::{CHANNELS_PER_PORT, PercussionTracker};
use lumino_midi_model::sysex::ModalityCommand;

use super::super::MidiMessage;
use super::core::PlaybackEngine;
use crate::playback::PlaybackState;
use crate::playback::engine::types::global_channel_for_track;

/// 迟到跳过阈值（秒）：进度条已领先该音符这么久时，直接不处理（而不是延后补发）。
///
/// 播放线程若因任何原因停顿/跳变（seek、回绕、系统调度、洪峰），
/// `current_tick - last_processed_tick` 会变大；旧实现会把区间内所有音符一次性补发，
/// 造成"爆破点 + 噼里啪啦"的过时音符洪水。实时播放语义下应当丢弃：
/// 一个音符一旦迟到超过该阈值，就永远不会被处理。
const LATE_NOTE_SKIP_SECS: f64 = 0.15;

impl PlaybackEngine {
    /// 获取播放状态
    pub fn state(&self) -> PlaybackState {
        self.lock_playback()
            .map_or(PlaybackState::Stopped, |playback| playback.state())
    }

    /// 处理播放更新
    ///
    /// 返回：需要发送的MIDI消息列表
    /// 全部音轨（含当前轨）从 document 流式读取（PREF-006 A1 统一范式）；
    /// 当前轨的 CC/PC/PB 由 `process_midi_events` 从 automation 路径处理。
    pub fn update(&mut self) -> &mut Vec<MidiMessage> {
        self.reused_messages.clear();

        let (current_tick, is_playing) = {
            let Some(playback) = self.lock_playback() else {
                return &mut self.reused_messages;
            };
            (
                playback.current_tick(),
                playback.state() == PlaybackState::Playing,
            )
        };

        if !is_playing {
            self.last_processed_tick = current_tick;
            return &mut self.reused_messages;
        }

        // 迟到边界（tick）：进度条已领先该值之前的音符一律跳过。
        let ticks_per_sec = self
            .lock_playback()
            .map_or(120.0 / 60.0 * 960.0, |p| p.ticks_per_second());
        let late_bound =
            (current_tick as f64 - ticks_per_sec * LATE_NOTE_SKIP_SECS).max(0.0) as f32;

        // 临时取出 messages 避免 &mut self + &mut self.reused_messages 双重借用
        let mut messages = std::mem::take(&mut self.reused_messages);
        // REND-007：SysEx 指令最先派发——模态/复位必须先于同 tick 的音符与控制事件
        // （统一排序规则，与导出链同口径）。
        self.process_sysex(current_tick, &mut messages);
        self.process_streaming_tracks(current_tick, late_bound, &mut messages);
        self.process_midi_events(current_tick, &mut messages);
        self.last_processed_tick = current_tick;
        self.handle_loop_wrap(current_tick, &mut messages);
        self.reused_messages = messages;

        // 轨尾标自动停止：未开启循环且播放头越过（时间）最靠后音符的结束 tick 时，
        // 播放停止在轨尾标处。与编辑/走带视图共用同一权威值 `tracks_max_end_tick()`，
        // 编辑期间在最后音符后追加音符会扩展该值，播放停止点随之后移。
        // 注意：循环播放（looping）由 `handle_loop_wrap` 处理回绕，此处不介入。
        if !self.looping {
            let end_tick = self.document_end_tick;
            if end_tick > 0 && current_tick >= end_tick as f32 {
                // 播到尾自动停止必须走引擎级 `stop()`（重置全部游标/队列/进度），
                // 只停时钟（`playback.stop()`）会留下尾部游标：UI 指示线回到 0，
                // 但音频引擎进度仍在尾部，下次起播无声。
                self.stop();
            }
        }

        &mut self.reused_messages
    }

    /// 处理 SysEx 指令时间线（REND-007）。
    ///
    /// 游标推进到 `current_tick`；产出指令的条目派生
    /// [`MidiMessage::ChannelReset`] / [`MidiMessage::PercussionMode`]，
    /// 被解释器忽略的条目不派生任何消息（忽略原因已在解释阶段计数）。
    pub(super) fn process_sysex(&mut self, current_tick: f32, messages: &mut Vec<MidiMessage>) {
        while self.sysex_cursor < self.sys_ex.len() {
            let entry = &self.sys_ex[self.sysex_cursor];
            if entry.tick as f32 > current_tick {
                break;
            }
            if entry.tick as f32 >= self.last_processed_tick {
                if let Some(command) = entry.command {
                    Self::push_sysex_command(command, &mut self.percussion, messages);
                }
                // REND-007 透传：所有条目都派生（含被解释器忽略的），外部设备可能原生支持。
                messages.push(MidiMessage::SysEx {
                    port: entry.port,
                    bytes: entry.raw.clone(),
                });
            }
            self.sysex_cursor += 1;
        }
    }

    /// 展开一条 SysEx 指令为派生消息并同步模态跟踪器。
    ///
    /// - `Reset`：端口块逐通道派生复位 + **显式重发默认模态**（每端口 ch9 为鼓），
    ///   不赌合成器的复位是否清模态；
    /// - `SetPercussion`：派生目标通道的模态切换。
    #[inline]
    fn push_sysex_command(
        command: ModalityCommand,
        percussion: &mut PercussionTracker,
        messages: &mut Vec<MidiMessage>,
    ) {
        match command {
            ModalityCommand::Reset { port } => {
                // CHANNELS_PER_PORT 为 u16 常量 16，转 u8 迭代范围远小于上限。
                for channel in 0..CHANNELS_PER_PORT as u8 {
                    let global = global_channel_for_track(port, channel);
                    messages.push(MidiMessage::ChannelReset { channel: global });
                    messages.push(MidiMessage::PercussionMode {
                        channel: global,
                        on: channel == 9,
                    });
                }
            }
            ModalityCommand::SetPercussion { port, channel, on } => {
                let global = global_channel_for_track(port, channel);
                messages.push(MidiMessage::PercussionMode {
                    channel: global,
                    on,
                });
            }
        }
        percussion.apply_command(command);
    }

    /// 处理全部音轨的事件（直接从 `MidiDocument` 音符切片流式读取）
    ///
    /// 每轨（含当前轨，PREF-006 A1 统一范式）维护一个 `note_cursor` 指向下一颗
    /// 待触发 NoteOn 的音符，并用最小堆保存已触发 NoteOn、等待 NoteOff 的音符。
    /// 播放时按时间顺序合并 NoteOn/NoteOff，避免预先把整轨事件拷贝排序。
    pub(super) fn process_streaming_tracks(
        &mut self,
        current_tick: f32,
        late_bound: f32,
        messages: &mut Vec<MidiMessage>,
    ) {
        self.process_streaming_notes(current_tick, late_bound, messages);
        self.process_streaming_controls(current_tick, messages);
    }

    /// 合并本区间内全部音轨的 NoteOn/NoteOff（游标 + 最小堆，契约见方法级说明）。
    fn process_streaming_notes(
        &mut self,
        current_tick: f32,
        late_bound: f32,
        messages: &mut Vec<MidiMessage>,
    ) {
        let Some(doc) = &self.document else { return };
        let tick_start_u = self.last_processed_tick as u32;
        let tick_end_u = current_tick as u32;
        // 迟到边界与"上次处理位置"取大：区间内过旧的 NoteOn 直接丢弃（不发声、
        // 不登记 NoteOff），确保迟到的音符永远不会被延后补发。
        let note_floor_u = tick_start_u.max(late_bound.max(0.0) as u32);

        for track_idx in 0..self.track_states.len() {
            // 静音/独奏过滤：被静音或未被独奏的音轨不发声。
            if !self.track_should_play(track_idx) {
                continue;
            }
            let notes = doc.track_notes(track_idx);
            if notes.is_empty() {
                continue;
            }
            // REND-002：本轨事件映射到该轨端口对应的全局通道。
            let port = doc.track_port(track_idx as u16);
            let state = &mut self.track_states[track_idx];
            if state.note_cursor < notes.len() {
                let stale = notes
                    .get(state.note_cursor)
                    .is_some_and(|note| note.start_tick < note_floor_u);
                if stale {
                    // 迟到窗口已把这段前缀全部判丢弃；直接二分跳过，避免逐音符空转
                    // （密集黑乐谱被引擎追上落后时，前缀可达数十万音符）。
                    state.note_cursor = notes.partition_point(note_floor_u).max(state.note_cursor);
                }
            }
            while state
                .pending_offs
                .peek()
                .is_some_and(|off| off.end_tick < tick_start_u)
            {
                state.pending_offs.pop();
            }

            loop {
                let next_on_tick = notes
                    .get(state.note_cursor)
                    .map(|note| note.start_tick)
                    .unwrap_or(u32::MAX);
                let next_off_tick = state
                    .pending_offs
                    .peek()
                    .map(|off| off.end_tick)
                    .unwrap_or(u32::MAX);

                let next_tick = next_on_tick.min(next_off_tick);
                if next_tick > tick_end_u {
                    break;
                }

                if next_tick == next_on_tick {
                    let note = &notes[state.note_cursor];
                    if note.start_tick >= note_floor_u
                        && note.velocity > self.velocity_filter_threshold
                    {
                        messages.push(MidiMessage::NoteOn {
                            channel: global_channel_for_track(port, note.channel),
                            key: note.key,
                            velocity: note.velocity,
                        });
                        state.pending_offs.push(super::core::PendingNoteOff {
                            end_tick: note.end_tick,
                            note_index: state.note_cursor,
                        });
                    }
                    state.note_cursor += 1;
                } else {
                    let Some(off) = state.pending_offs.pop() else {
                        break;
                    };
                    if off.end_tick >= tick_start_u {
                        let note = &notes[off.note_index];
                        messages.push(MidiMessage::NoteOff {
                            channel: global_channel_for_track(port, note.channel),
                            key: note.key,
                        });
                    }
                }
            }
        }
    }

    /// 流式下发非当前音轨的控制事件（CC/PC/PB）。
    fn process_streaming_controls(&mut self, current_tick: f32, messages: &mut Vec<MidiMessage>) {
        let Some(doc) = &self.document else { return };

        // ── 控制事件（CC/PC/PB）从 document 流式读取 ──
        //
        // 仅处理非当前音轨的控制事件。当前音轨的控制事件由 `process_midi_events`
        // 从 automation_lanes / midi_events 路径处理（支持实时编辑）。
        // 这样避免与 process_midi_events 重复发射同一事件（double-firing），
        // 同时确保编辑后的 CC 值不会被 doc.control_events 中的原始值覆盖。
        let ctrl_events = &doc.control_events;
        while self.control_event_cursor < ctrl_events.len() {
            let ctrl_event = &ctrl_events[self.control_event_cursor];
            let ctrl_tick = ctrl_event.tick as f32;
            if ctrl_tick > current_tick {
                break;
            }
            if ctrl_tick >= self.last_processed_tick && ctrl_event.track != self.current_track {
                // 静音/独奏过滤：被静音或未被独奏的音轨其控制事件也不发送。
                if self.track_should_play(ctrl_event.track as usize) {
                    if ctrl_event.kind == 0 {
                        // 复制 packed 字段到局部变量，避免未对齐引用
                        let cc_tick = ctrl_event.tick;
                        let cc_track = ctrl_event.track;
                        let cc_ch = ctrl_event.channel;
                        let cc_param = ctrl_event.param;
                        tracing::debug!(
                            "process_other_tracks: CC 事件 (其他音轨) tick={} track={} ch={} param={}",
                            cc_tick,
                            cc_track,
                            cc_ch,
                            cc_param,
                        );
                    }
                    // REND-002：控制事件按来源轨道端口映射全局通道。
                    let port = doc.track_port(ctrl_event.track);
                    Self::push_control_event(ctrl_event, port, &mut self.percussion, messages);
                }
            }
            self.control_event_cursor += 1;
        }
    }

    /// 处理额外 MIDI 控制事件
    ///
    /// 使用游标推进，避免每次 update 线性扫描全部事件。
    /// 假设 midi_events 已按 tick 排序。
    fn process_midi_events(&mut self, current_tick: f32, messages: &mut Vec<MidiMessage>) {
        while self.midi_event_cursor < self.midi_events.len() {
            let midi_event = &self.midi_events[self.midi_event_cursor];
            if midi_event.tick > current_tick {
                break;
            }
            if midi_event.tick >= self.last_processed_tick {
                if matches!(midi_event.message, MidiMessage::ControlChange { .. }) {
                    tracing::debug!(
                        "process_midi_events: CC 事件触发 tick={} cursor={} cc={:?}",
                        midi_event.tick,
                        self.midi_event_cursor,
                        midi_event.message,
                    );
                }
                // REND-002 方案 B：当前轨 automation/PC 中的 Bank Select 同样驱动
                // 模态切换（消息通道已是全局通道，由 UI 侧映射）。
                if let MidiMessage::ControlChange {
                    channel,
                    controller,
                    value,
                } = &midi_event.message
                    && let Some(on) = self.percussion.observe_cc(*channel, *controller, *value)
                {
                    messages.push(MidiMessage::PercussionMode {
                        channel: *channel,
                        on,
                    });
                }
                Self::push_midi_message_from_event(&midi_event.message, messages);
            }
            self.midi_event_cursor += 1;
        }
    }

    /// 无输出模式（`midi_output == None`）下的轻量时钟推进。
    ///
    /// 不生成、不发送任何 MIDI 消息，只读取墙钟、处理循环回绕与轨尾自动停止。
    /// 挂接真实输出时由 [`Self::resync_output`] 将游标与控制状态追齐到当前 tick。
    pub(crate) fn update_clock_only(&mut self) {
        let (current_tick, is_playing) = {
            let Some(playback) = self.lock_playback() else {
                return;
            };
            (
                playback.current_tick(),
                playback.state() == PlaybackState::Playing,
            )
        };
        if !is_playing {
            self.last_processed_tick = current_tick;
            return;
        }
        self.last_processed_tick = current_tick;
        if self.looping
            && let Some((_, loop_end)) = self.loop_range
            && current_tick >= loop_end
        {
            let loop_start = self.loop_range.map_or(0.0, |(start, _)| start);
            if let Some(mut playback) = self.lock_playback() {
                playback.seek(loop_start);
            }
            self.last_processed_tick = loop_start;
            return;
        }
        if !self.looping {
            let end_tick = self.document_end_tick;
            if end_tick > 0 && current_tick >= end_tick as f32 {
                self.stop();
            }
        }
    }

    /// 处理循环回绕
    fn handle_loop_wrap(&mut self, current_tick: f32, messages: &mut Vec<MidiMessage>) {
        if self.looping
            && let Some((_loop_start, loop_end)) = self.loop_range
            && current_tick >= loop_end
        {
            let loop_start = self.loop_range.map_or(0.0, |(start, _)| start);
            if let Some(mut playback) = self.lock_playback() {
                playback.seek(loop_start);
            }
            // PREF-006 A2：回绕缓存——循环配置不变时，「loop_start 处仍在发声」的
            // 悬挂 NoteOff 与各游标是常量：首次构建 O(N) 一次，此后每次回绕只做
            // O(K) 克隆（K = 该时刻在响的音符数），替代每轨 O(N) 全扫。
            self.ensure_loop_wrap_cache(loop_start);
            self.apply_loop_wrap_cache();
            self.last_processed_tick = loop_start;
            // 循环回绕：追齐 loop_start 之前的模态状态（CC/RPN/PB/打击乐模态等），
            // 否则回绕后一段会保留回绕前的旧值。
            let (chase_messages, chase_percussion) = self.compute_chase(loop_start);
            messages.extend(chase_messages);
            self.percussion = chase_percussion;
        }
    }

    #[inline]
    fn push_control_event(
        event: &midly::loader::PackedControlEvent,
        port: u8,
        percussion: &mut PercussionTracker,
        messages: &mut Vec<MidiMessage>,
    ) {
        // REND-002：按来源轨道端口映射到合成层全局通道。
        let channel = global_channel_for_track(port, event.channel);
        match event.kind {
            0 => {
                let (controller, value) = event.as_control_change();
                // 方案 B：Bank Select（CC0/CC32）先推导模态，切换消息必须前置于 CC。
                if let Some(on) = percussion.observe_cc(channel, controller, value) {
                    messages.push(MidiMessage::PercussionMode { channel, on });
                }
                messages.push(MidiMessage::ControlChange {
                    channel,
                    controller,
                    value,
                });
            }
            1 => {
                let program = event.as_program_change();
                messages.push(MidiMessage::ProgramChange { channel, program });
            }
            2 => {
                let value = event.as_pitch_bend();
                messages.push(MidiMessage::PitchBend { channel, value });
            }
            _ => {}
        }
    }

    #[inline]
    fn push_midi_message_from_event(msg: &MidiMessage, messages: &mut Vec<MidiMessage>) {
        messages.push(msg.clone());
    }
}
