//! MIDI 文档事件流迭代器 — 将 MidiDocument 中的音符和控制事件合并为按 tick 排序的事件流
//!
//! 参考 OmniConverter 的 MIDIConverter 设计：
//! - 多轨道事件合并（跨轨最小 tick 优先）
//! - 相同 tick：NoteOff 最先、NoteOn 最后；控制事件（CC/PC/PB）保持文档
//!   （= MIDI 文件）内的相对顺序，不再按 kind 强制 CC→PC→PB

use lumino_midi_loader::MidiDocument;
use lumino_midi_model::sysex::{IgnoreCounts, SysExEntry, interpret_document_sys_ex};

/// 合并事件（8 字节对齐）
#[derive(Debug, Clone, Copy)]
#[repr(C)]
pub(crate) struct MergedEvent {
    pub(crate) tick: u32,
    /// 0=NoteOn, 1=NoteOff, 2=CC, 3=PC, 4=PB, 5=SysEx 指令（REND-007）
    pub(crate) kind: u8,
    pub(crate) channel: u8,
    /// 来源轨道的 MIDI 端口（FF 21，默认 0；REND-002 多端口映射）。
    ///
    /// 填补原结构体对齐 padding，不增加 `MergedEvent` 体积。
    pub(crate) port: u8,
    pub(crate) param1: u8,
    pub(crate) param2: u16,
}

/// SysEx 指令事件（REND-007）：`param1 << 16 | param2` = 侧表索引。
///
/// 变长 SysEx 字节装不进定长 `MergedEvent`，故指令条目存侧表、事件只带索引。
pub(crate) const KIND_SYSEX: u8 = 5;

/// 侧表索引上限（24 位：`param1` 8 位 + `param2` 16 位）。
const MAX_SYSEX_INDEX: u32 = 0x00FF_FFFF;

/// 从 SysEx 事件取出侧表索引。
pub(crate) fn sysex_index_of(event: &MergedEvent) -> u32 {
    (u32::from(event.param1) << 16) | u32::from(event.param2)
}

/// MidiDocEventStream — 流式迭代 MidiDocument 中的事件
///
/// 与文件回退分支的 `StreamingMidiPlayer`（`lumino-midi-loader`）构成导出链路的
/// **两套事件提取实现**；等价性由 `audio/event_stream/tests_parity.rs` 对拍锁定，
/// 改动本类的提取/排序逻辑前请先跑通该对拍（详见审计 §6.2 / §18.5）。
///
/// 将文档中所有 NoteOn/NoteOff 与控制事件展开为扁平列表后按 (tick, priority)
/// 排序，彻底解决旧游标实现中“同轨重叠音符屏蔽”问题：
/// 旧实现每轨仅跟踪一个 `(idx, bool)`，发射 `A On(0)` 后游标指向 `A Off(10)`，
/// 导致 `B On(5)` 被掩盖、推迟到 10 才触发（和弦变琶音）。新实现预排序保证
/// 时值精确，代价为一次 O(N log N) 排序（N=2*notes+controls，對 100K 音符约 200K 事件可接受）。
///
/// REND-007：SysEx 模态/复位指令以侧表 + 索引事件并入同一时间线（优先级最高）。
pub(crate) struct MidiDocEventStream {
    events: Vec<MergedEvent>,
    /// SysEx 指令侧表（只存**产出指令**的条目；被忽略的已在解释阶段计数）。
    sysex: Vec<SysExEntry>,
    /// 解释阶段忽略计数（可观测性，不静默）。
    sysex_ignored: IgnoreCounts,
    cursor: usize,
}

impl MidiDocEventStream {
    pub fn new(doc: &MidiDocument) -> Self {
        let total_notes: usize = doc.notes.iter().map(|v| v.len()).sum();
        let total = total_notes * 2 + doc.control_events.len() + doc.sys_ex.len();
        let mut events = Vec::with_capacity(total);

        // 展开所有音符为 NoteOn/NoteOff；端口取来源轨道（FF 21）
        for (track_idx, track_notes) in doc.notes.iter().enumerate() {
            let port = doc.track_port(track_idx as u16);
            for note in track_notes.iter() {
                events.push(MergedEvent {
                    tick: note.start_tick,
                    kind: 0,
                    channel: note.channel,
                    port,
                    param1: note.key,
                    param2: note.velocity as u16,
                });
                events.push(MergedEvent {
                    tick: note.end_tick,
                    kind: 1,
                    channel: note.channel,
                    port,
                    param1: note.key,
                    param2: 0,
                });
            }
        }
        // 展开控制事件（携带各自来源轨道的端口）
        for ctrl in doc.control_events.iter() {
            let port = doc.track_port(ctrl.track);
            match ctrl.kind {
                0 => {
                    let (c, v) = ctrl.as_control_change();
                    events.push(MergedEvent {
                        tick: ctrl.tick,
                        kind: 2,
                        channel: ctrl.channel,
                        port,
                        param1: c,
                        param2: v as u16,
                    });
                }
                1 => events.push(MergedEvent {
                    tick: ctrl.tick,
                    kind: 3,
                    channel: ctrl.channel,
                    port,
                    param1: ctrl.as_program_change(),
                    param2: 0,
                }),
                2 => events.push(MergedEvent {
                    tick: ctrl.tick,
                    kind: 4,
                    channel: ctrl.channel,
                    port,
                    param1: 0,
                    param2: ctrl.param,
                }),
                _ => {}
            }
        }

        // REND-007：SysEx 模态/复位指令并入时间线（只取产出指令的条目）。
        let timeline = interpret_document_sys_ex(&doc.sys_ex, |track| doc.track_port(track));
        let sysex_ignored = timeline.ignored;
        let mut sysex: Vec<SysExEntry> = Vec::new();
        for entry in timeline.entries {
            if entry.command.is_none() {
                // 被忽略的条目不进事件流（忽略原因已在解释阶段计数）。
                continue;
            }
            let Ok(index) = u32::try_from(sysex.len()) else {
                break;
            };
            if index > MAX_SYSEX_INDEX {
                break;
            }
            events.push(MergedEvent {
                tick: entry.tick,
                kind: KIND_SYSEX,
                channel: 0,
                port: entry.port,
                param1: (index >> 16) as u8,
                param2: (index & 0xFFFF) as u16,
            });
            sysex.push(entry);
        }

        // 按 (tick, 分组) 稳定排序：SysEx 指令(0) > NoteOff(1) > 控制事件(2) > NoteOn(3)。
        // 控制事件（CC/PC/PB）之间**保持文档（= MIDI 文件）序**：同一 tick 的
        // PB 与 RPN/DataEntry 的顺序由素材自身决定（2026-10-02 决策：遵循
        // MIDI 本身顺序）。此前按 CC < PC < PB 的 kind 优先级会把 PB 挪到同
        // tick 的 CC 之后，在"灵敏度变更 + PB"同 tick 时改变弯音结果（实测
        // 98k 个 PB 中有 7 个因此产生 >1 半音、最大 62 半音的偏差）。
        //
        // REND-007 统一规则：模态/复位指令先于同 tick 的 CC/NoteOn——与方案 B
        // 「先 SetPercussionMode 再转发触发 CC」的既有契约同源，避免 fork 在错误
        // 模态下消费同 tick 的控制器事件。
        events.sort_by(|a, b| {
            let pa = match a.kind {
                KIND_SYSEX => 0,
                1 => 1,
                2..=4 => 2,
                0 => 3,
                _ => 4,
            };
            let pb = match b.kind {
                KIND_SYSEX => 0,
                1 => 1,
                2..=4 => 2,
                0 => 3,
                _ => 4,
            };
            a.tick.cmp(&b.tick).then(pa.cmp(&pb))
        });

        Self {
            events,
            sysex,
            sysex_ignored,
            cursor: 0,
        }
    }

    pub fn total_events(&self) -> usize {
        self.events.len()
    }

    /// 按索引取回 SysEx 指令条目（索引来自 [`sysex_index_of`]）。
    pub fn sysex_entry(&self, index: u32) -> Option<&SysExEntry> {
        self.sysex.get(index as usize)
    }

    /// SysEx 解释阶段的忽略计数（不静默丢弃）。
    pub fn sysex_ignored(&self) -> IgnoreCounts {
        self.sysex_ignored
    }

    /// 获取下一个事件
    pub fn next_event(&mut self) -> Option<MergedEvent> {
        let ev = *self.events.get(self.cursor)?;
        self.cursor += 1;
        Some(ev)
    }
}

#[cfg(test)]
#[path = "event_stream/tests/parity.rs"]
mod parity;

#[cfg(test)]
mod tests {
    use super::*;
    use lumino_midi_model::{NoteEvent, track::TrackManager};

    fn make_doc(notes: Vec<Vec<NoteEvent>>, total_ticks: u32) -> MidiDocument {
        let track_count = notes.len() as u16;
        MidiDocument {
            notes: notes
                .into_iter()
                .map(lumino_midi_model::ChunkedList::from_sorted)
                .collect(),
            time_signatures: vec![(0, 4, 4)],
            tempo_changes: vec![(0, 120.0)],
            key_signatures: vec![(0, 0, false)],
            control_events: lumino_midi_model::ChunkedList::new(),
            lyrics: vec![],
            markers: vec![],
            text_events: vec![],
            sys_ex: vec![],
            track_names: (0..track_count).map(|_| None).collect(),
            total_ticks,
            track_count,
            tracks: TrackManager::new(track_count),
            division: 480,
            track_ports: vec![],

            track_max_end_ticks: vec![],
        }
    }

    #[test]
    fn test_next_event_single_note_order() {
        let doc = make_doc(vec![vec![NoteEvent::new(0, 10, 60, 100, 0)]], 10);
        let mut stream = MidiDocEventStream::new(&doc);
        assert_eq!(stream.total_events(), 2, "1 note = 2 events (on+off)");

        let e1 = stream.next_event().expect("first event");
        assert_eq!(e1.kind, 0, "first should be NoteOn (kind=0)");
        assert_eq!(e1.tick, 0, "note-on at start tick");
        assert_eq!(e1.channel, 0);
        assert_eq!(e1.param1, 60, "param1 = note key");

        let e2 = stream.next_event().expect("second event");
        assert_eq!(e2.kind, 1, "second should be NoteOff (kind=1)");
        assert_eq!(e2.tick, 10, "note-off at end tick");
        assert_eq!(e2.channel, 0);
        assert_eq!(e2.param1, 60, "param1 = note key");

        assert!(stream.next_event().is_none(), "stream should be exhausted");
    }

    #[test]
    fn test_next_event_cross_track_min_tick() {
        let doc = make_doc(
            vec![
                vec![NoteEvent::new(10, 20, 60, 100, 0)],
                vec![NoteEvent::new(0, 5, 64, 100, 1)],
            ],
            20,
        );
        let mut stream = MidiDocEventStream::new(&doc);
        let e = stream.next_event().expect("first event");
        assert_eq!(e.tick, 0, "first event should be at earliest tick");
        assert_eq!(e.kind, 0, "first event should be NoteOn (kind=0)");
        assert_eq!(e.channel, 1, "track 1 has the earlier note");
        assert_eq!(e.param1, 64, "key from track 1");
    }

    #[test]
    fn test_next_event_tie_same_tick_first_track() {
        let doc = make_doc(
            vec![
                vec![NoteEvent::new(0, 10, 60, 100, 0)],
                vec![NoteEvent::new(0, 10, 64, 100, 1)],
            ],
            10,
        );
        let mut stream = MidiDocEventStream::new(&doc);
        let e = stream.next_event().expect("first event");
        assert_eq!(e.channel, 0, "track 0 wins tie (iteration order)");
        let e = stream.next_event().expect("second event");
        assert_eq!(e.kind, 0, "second event should also be NoteOn (kind=0)");
        assert_eq!(e.channel, 1, "track 1 second");
    }

    #[test]
    fn test_overlapping_notes_same_track() {
        // 同轨重叠：A(0,10) B(5,15) — 旧游标实现会把 B On 推迟到 10，此测试回归该 bug
        let doc = make_doc(
            vec![vec![
                NoteEvent::new(0, 10, 60, 100, 0),
                NoteEvent::new(5, 15, 64, 100, 0),
            ]],
            15,
        );
        let mut stream = MidiDocEventStream::new(&doc);
        assert_eq!(stream.total_events(), 4);
        let e1 = stream.next_event().expect("第 1 个事件应存在");
        assert_eq!((e1.tick, e1.kind, e1.param1), (0, 0, 60));
        let e2 = stream.next_event().expect("第 2 个事件应存在");
        assert_eq!(
            (e2.tick, e2.kind, e2.param1),
            (5, 0, 64),
            "B On 应在 5 而非 10"
        );
        let e3 = stream.next_event().expect("第 3 个事件应存在");
        assert_eq!((e3.tick, e3.kind, e3.param1), (10, 1, 60));
        let e4 = stream.next_event().expect("第 4 个事件应存在");
        assert_eq!((e4.tick, e4.kind, e4.param1), (15, 1, 64));
        assert!(stream.next_event().is_none());
    }

    #[test]
    fn test_overlapping_notes_same_tick_priority() {
        // 同 tick：NoteOff 优先于 NoteOn
        let doc = make_doc(
            vec![vec![
                NoteEvent::new(0, 10, 60, 100, 0),
                NoteEvent::new(10, 20, 62, 100, 0),
            ]],
            20,
        );
        let mut stream = MidiDocEventStream::new(&doc);
        // tick 10 同时有 A Off 和 B On，Off 应先
        let mut events = Vec::new();
        while let Some(e) = stream.next_event() {
            events.push((e.tick, e.kind));
        }
        assert_eq!(events, vec![(0, 0), (10, 1), (10, 0), (20, 1)]);
    }

    /// REND-002：音符事件携带来源轨道的 MIDI 端口（FF 21）。
    #[test]
    fn test_merged_event_carries_track_port() {
        let mut doc = make_doc(
            vec![
                vec![NoteEvent::new(0, 10, 60, 100, 0)],
                vec![NoteEvent::new(0, 10, 64, 100, 1)],
            ],
            10,
        );
        doc.track_ports = vec![0, 1];
        let mut stream = MidiDocEventStream::new(&doc);
        let e1 = stream.next_event().expect("第 1 个事件应存在");
        assert_eq!((e1.kind, e1.channel, e1.port), (0, 0, 0), "轨 0 端口应为 0");
        let e2 = stream.next_event().expect("第 2 个事件应存在");
        assert_eq!((e2.kind, e2.channel, e2.port), (0, 1, 1), "轨 1 端口应为 1");
    }

    /// REND-002：控制事件按各自来源轨道 (`ctrl.track`) 携带端口。
    #[test]
    fn test_control_event_carries_track_port() {
        use midly::loader::PackedControlEvent;

        let mut doc = make_doc(vec![vec![NoteEvent::new(5, 10, 60, 100, 0)]], 10);
        doc.track_ports = vec![3];
        doc.control_events =
            lumino_midi_model::ChunkedList::from_sorted(vec![PackedControlEvent::control_change(
                0, 0, 5, 7, 100,
            )]);
        let mut stream = MidiDocEventStream::new(&doc);
        let e = stream.next_event().expect("控制事件应存在");
        assert_eq!(
            (e.kind, e.channel, e.port),
            (2, 5, 3),
            "CC 应携带来源轨道端口"
        );
    }

    /// 2026-10-02 决策：控制事件（CC/PC/PB）保持文档（= MIDI 文件）序。
    /// 同一 tick 文件序为 PB → CC38 → CC6 时，PB 不得被挪到 CC 之后
    /// （否则"灵敏度变更 + PB"同 tick 时 PB 会用上新灵敏度，改变弯音结果）。
    #[test]
    fn test_same_tick_control_order_follows_document() {
        use midly::loader::PackedControlEvent;

        let mut doc = make_doc(vec![vec![NoteEvent::new(0, 10, 60, 100, 0)]], 10);
        doc.control_events = lumino_midi_model::ChunkedList::from_sorted(vec![
            PackedControlEvent::pitch_bend(10, 0, 0, 4096),
            PackedControlEvent::control_change(10, 0, 0, 38, 0),
            PackedControlEvent::control_change(10, 0, 0, 6, 116),
        ]);
        let mut stream = MidiDocEventStream::new(&doc);
        // tick 10 的 NoteOff（kind=1）按音符包夹仍最先；控制事件保持文件序。
        let events: Vec<(u8, u8)> = std::iter::from_fn(|| stream.next_event())
            .filter(|e| e.kind >= 2)
            .map(|e| (e.kind, e.param1))
            .collect();
        assert_eq!(
            events,
            vec![(4, 0), (2, 38), (2, 6)],
            "同 tick 控制事件必须保持文件序（PB 在 CC 之前）"
        );
    }

    /// **REND-002 残留（锁现状，不代表"正确行为"）**：同 tick 内 RPN 的
    /// 「选择（CC101/100）→ 数据（CC6/38）」次序**不被重排**，一律按文件序输出。
    ///
    /// 素材若把 DataEntry 写在选择之前（审计发现 803 组），合并流会原样保留，
    /// 合成器就把数据落到**上一次选中的参数**上。
    ///
    /// **已决策 2026-10-03：保持文件序（不引入二级序）**。理由：
    /// - MIDI 是顺序流，按文件序处理才是规范语义，与参考实现一致；素材把 DataEntry
    ///   写在选择之前属素材侧问题，不在解析/合并层「修复」；
    /// - 上一条决策要求控制事件保持文件序，正是为了让「灵敏度变更 + PB」同 tick 时的
    ///   PB 不被挪动；引入「选择 < 数据」二级序必须同时保证 PB 的相对次序不变，
    ///   否则回归 `426d5b2d` 修好的弯音偏差（98k PB 中 7 个偏差 >1 半音、最大 62 半音）。
    ///
    /// 与 `chase.rs` 追齐路径用「选择→其他→DataEntry」rank 的差异是**有意为之**：
    /// 追齐不是重放文件流，而是把「某 tick 的最终状态」重新下发，那批消息的次序是代码
    /// 语义问题（选择必须先于数据）；本路径只负责忠实还原文件顺序。
    ///
    /// 本用例把该决策钉住：谁要改语义，必须先让这条变红、并更新决策记录。
    #[test]
    fn test_same_tick_rpn_data_before_select_is_preserved_as_is() {
        use midly::loader::PackedControlEvent;

        let mut doc = make_doc(vec![vec![NoteEvent::new(0, 10, 60, 100, 0)]], 10);
        doc.control_events = lumino_midi_model::ChunkedList::from_sorted(vec![
            // 文件序刻意「数据在前、选择在后」：病态但真实存在
            PackedControlEvent::control_change(10, 0, 0, 6, 116),
            PackedControlEvent::control_change(10, 0, 0, 101, 0),
            PackedControlEvent::control_change(10, 0, 0, 100, 0),
        ]);
        let mut stream = MidiDocEventStream::new(&doc);
        let controls: Vec<u8> = std::iter::from_fn(|| stream.next_event())
            .filter(|e| e.kind == 2)
            .map(|e| e.param1)
            .collect();
        assert_eq!(
            controls,
            vec![6, 101, 100],
            "同 tick 控制事件按文件序输出：当前**不**做 RPN 选择/数据的二级重排"
        );
    }

    // ── REND-007 S2：SysEx 侧表与同 tick 排序 ────────────────────────

    /// GS Reset 字节样本（Roland 校验和 41）。
    const GS_RESET: &[u8] = &[
        0xF0, 0x41, 0x10, 0x42, 0x12, 0x40, 0x00, 0x7F, 0x00, 0x41, 0xF7,
    ];
    /// GM System On 字节样本。
    const GM_ON: &[u8] = &[0xF0, 0x7E, 0x7F, 0x09, 0x01, 0xF7];
    /// XG Drum Setup（整体不支持，应落忽略桶）。
    const XG_DRUM_SETUP: &[u8] = &[0xF0, 0x43, 0x10, 0x4C, 0x30, 0x0A, 0x00, 0x40, 0xF7];

    /// 单音符文档（tick 0 起、10 止）+ 指定 SysEx。
    fn doc_with_sys_ex(sys_ex: Vec<(u32, u16, Vec<u8>)>) -> MidiDocument {
        let mut doc = make_doc(vec![vec![NoteEvent::new(0, 10, 60, 100, 0)]], 10);
        doc.sys_ex = sys_ex;
        doc
    }

    #[test]
    fn sysex_event_precedes_same_tick_note() {
        let doc = doc_with_sys_ex(vec![(0, 0, GS_RESET.to_vec())]);
        let mut stream = MidiDocEventStream::new(&doc);

        let kinds: Vec<u8> = std::iter::from_fn(|| stream.next_event())
            .map(|event| event.kind)
            .collect();

        assert_eq!(
            kinds,
            vec![KIND_SYSEX, 0, 1],
            "同 tick 的模态/复位事件必须先于 NoteOn（统一排序规则）"
        );
    }

    #[test]
    fn sysex_entries_keep_file_order_within_tick() {
        let doc = doc_with_sys_ex(vec![(0, 0, GS_RESET.to_vec()), (0, 0, GM_ON.to_vec())]);
        let mut stream = MidiDocEventStream::new(&doc);

        let first = stream.next_event().expect("首条 SysEx");
        let second = stream.next_event().expect("次条 SysEx");
        let first_raw = stream
            .sysex_entry(sysex_index_of(&first))
            .map(|e| e.raw.clone());
        let second_raw = stream
            .sysex_entry(sysex_index_of(&second))
            .map(|e| e.raw.clone());

        assert_eq!(first_raw, Some(GS_RESET.to_vec()), "同 tick 保持文件序");
        assert_eq!(second_raw, Some(GM_ON.to_vec()), "同 tick 保持文件序");
    }

    #[test]
    fn ignored_sysex_does_not_enter_stream() {
        let doc = doc_with_sys_ex(vec![(0, 0, XG_DRUM_SETUP.to_vec())]);
        let stream = MidiDocEventStream::new(&doc);

        assert_eq!(
            stream.total_events(),
            2,
            "被忽略的 SysEx 不进事件流（只有音符 on/off）"
        );
        assert_eq!(
            stream.sysex_ignored().unknown_message,
            1,
            "忽略原因必须计数，不静默"
        );
    }

    #[test]
    fn sysex_index_roundtrips_for_large_tables() {
        let sys_ex: Vec<(u32, u16, Vec<u8>)> = (0_u32..300)
            .map(|i| (i * 10, 0, GS_RESET.to_vec()))
            .collect();
        let doc = doc_with_sys_ex(sys_ex);
        let mut stream = MidiDocEventStream::new(&doc);

        let mut seen = 0_u32;
        while let Some(event) = stream.next_event() {
            if event.kind != KIND_SYSEX {
                continue;
            }
            let entry = stream
                .sysex_entry(sysex_index_of(&event))
                .expect("索引应可取回条目");
            assert_eq!(entry.tick, event.tick, "第 {seen} 条 tick 应一致");
            seen += 1;
        }
        assert_eq!(seen, 300, "全部指令条目都应可按索引取回");
    }
}
