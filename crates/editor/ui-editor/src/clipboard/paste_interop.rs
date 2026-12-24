//! 剪贴板跨视图互通粘贴（钢琴卷帘 ⇄ 工程走带）
//!
//! 从 `paste.rs` 拆出，单独承载「载荷子格式判别 + 多轨路由」职责。
//! 拆分原因：`paste.rs` 加入互通逻辑后超过 600 行红线，本模块与其是
//! 正交的关注点（前者 = 载荷落地与选区，后者 = 载荷解码与跨轨映射）。
//!
//! # 子格式判别（唯一的分叉点）
//!
//! | 载荷 | 二进制 `track_hint` | JSON `type` | per-note track 语义 | 落点 |
//! |---|---|---|---|---|
//! | 钢琴卷帘 | 真实轨号 | 无 | 偏移，恒 0 | 当前轨（单轨快路径） |
//! | 工程走带 | `ARRANGEMENT_BINARY_MARK` | `"arrangement"` | 相对锚点的视觉轨偏移 | `锚点视觉轨 + 偏移` |
//!
//! # P0 修复（互通前的两个静默/静错缺陷）
//!
//! 1. 走带粘贴硬拒非哨兵二进制 + 非 `type=arrangement` JSON → 「卷帘复制 →
//!    走带粘贴」**静默失败**（仅一条 warn 日志，用户看不到任何提示）。
//! 2. 卷帘粘贴把 per-note track 字段命名 `_track_hint` **直接丢弃** → 「走带
//!    复制 → 卷帘粘贴」把所有音轨音符**叠进当前轨**：看似成功、结果全错，
//!    比静默失败更危险（用户会以为粘贴对了）。

use super::*;
use crate::clipboard::ARRANGEMENT_BINARY_MARK;
use std::collections::HashMap;

impl Editor {
    /// 二进制载荷粘贴（纯函数，不触碰系统剪贴板，便于单元测试）。
    ///
    /// # 跨视图互通（2026-09）
    ///
    /// 原实现把 `decode_clipboard_records` 回调的 per-note track 字段命名为
    /// `_track_hint` **直接丢弃**，所有音符一律插入当前轨——走带复制的多轨内容
    /// 粘贴后会全部叠进当前轨（**看似成功、结果全错**，比静默失败更危险）。
    ///
    /// 现在按 [`ARRANGEMENT_BINARY_MARK`] 判别子格式：
    /// - 走带子格式：按 per-note 视觉偏移做**多轨路由**（`dest_visual = 锚点视觉轨 +
    ///   偏移`，再经 `document_track_at` 映射回文档轨），与走带粘贴逐字节一致；
    /// - 卷帘子格式：偏移恒 0（见 [`Self::build_clipboard_binary`]），走原单轨快路径，
    ///   **行为完全不变**（零回归）。
    ///
    /// # 平台无关（2026-09 修复）
    ///
    /// 本函数此前挂着 `#[cfg(windows)]`，但它是**纯函数**——只收 `&[u8]`、不触碰系统
    /// 剪贴板，依赖（`parse_clipboard_header` / `decode_clipboard_records` 在
    /// `midi-model` 纯逻辑层，`snap_tick` / `commit_pasted_notes` /
    /// `insert_grouped_notes` 均无 cfg）也全部平台无关。
    ///
    /// 那个多余的 cfg 导致非 Windows 构建**整条二进制粘贴路径编译失败**：2 个 import
    /// 变 unused（`ARRANGEMENT_BINARY_MARK`、`decode_clipboard_records`、
    /// `parse_clipboard_header`），2 个调用点找不到方法（`paste.rs` 的
    /// `paste_from_clipboard`、以及本模块的跨视图互通测试）。CI 跑 Linux 才暴露。
    ///
    /// 与 [`insert_grouped_notes`] 同一处理原则：**只碰系统剪贴板的部分才需要
    /// cfg，纯逻辑部分不得加 cfg**——加了会让非 Windows 平台的测试覆盖率恒为 0，
    /// 且把编译期错误伪装成平台差异。
    ///
    /// # 为何非 Windows 下 `allow(dead_code)`（2026-09 二次修复）
    ///
    /// 去掉 cfg 后本函数跨平台存在、测试在各平台都能跑；但它的**正式调用点**
    /// `try_paste_from_binary` 要读系统剪贴板，仍是 `#[cfg(windows)]`，因此在非 Windows
    /// 的 **lib（非 test）构建**里本函数只被 `#[cfg(test)]` 引用，触发
    /// `-D dead_code`（CI Linux 报 `method is never used`）。
    ///
    /// 这与走带侧 [`Self::arrange_paste_from_binary_bytes`] 的处理**逐字一致**：
    /// 函数保持跨平台（测试可调），仅在非 Windows 下允许死代码。二选一里「cfg 裁掉」
    /// 会让测试在非 Windows 平台无法编译，「保持跨平台 + allow(dead_code)」两者兼得。
    /// 基准（benches）与跨视图粘贴复用生产解码/插入路径，避免基准重写实现漂移。
    pub fn paste_binary_payload(&mut self, bytes: &[u8]) -> bool {
        let anchor_tick = self.snap_tick(self.playback_position);
        self.paste_binary_payload_at(bytes, anchor_tick)
    }

    /// 显式锚点版二进制粘贴：片段原点对齐 `anchor_tick`（不吸附）。
    /// 旧签名 [`Self::paste_binary_payload`] 为包装（锚点 = 演奏指示线吸附位）。
    pub fn paste_binary_payload_at(&mut self, bytes: &[u8], anchor_tick: f32) -> bool {
        crate::profiling::tracy_span!("edit.clipboard.paste_binary");
        let meta = match parse_clipboard_header(bytes) {
            Ok(m) => m,
            Err(e) => {
                tracing::warn!("Editor: 二进制剪贴板头解析失败: {e}");
                return false;
            }
        };
        let multi_track = meta.track_hint == ARRANGEMENT_BINARY_MARK;
        let target_div = self
            .editor_state
            .data
            .document
            .as_ref()
            .map(|d| d.division)
            .unwrap_or(480);
        // PPQN 一致性：源/目标不一致才重采样（ratio=1 时逐字节一致）
        let ratio = if meta.division != 0 && meta.division != target_div {
            target_div as f64 / meta.division as f64
        } else {
            1.0
        };
        let max_key = self.editor_state.view.visible_key_count.saturating_sub(1);
        let current_track = self.editor_state.data.current_track;
        let anchor_visual = self
            .editor_state
            .data
            .visual_position_of(current_track)
            .unwrap_or(current_track);
        let max_visual = self
            .editor_state
            .data
            .document
            .as_ref()
            .map(|d| d.track_count())
            .unwrap_or(0);

        // 单轨（钢琴卷帘）快速路径：v2 分块并行解码为 NoteEvent 分块；
        // 目标轨为空或粘贴片段整体落在轨尾之后时零拷贝追加 + 连续区间选区。
        if !multi_track
            && let Some(result) =
                self.try_paste_binary_single_track_fast(bytes, anchor_tick, max_key, ratio)
        {
            return result;
        }

        // 走带子格式：多轨路由（按目标轨分组）
        // 卷帘子格式：单轨快路径
        let mut by_track: HashMap<usize, Vec<Note>> = HashMap::new();
        let mut single: Vec<Note> = Vec::new();
        let mut total = 0usize;
        let decode_res = decode_clipboard_records(
            bytes,
            |tick_offset, length, key_offset, velocity, channel, track_offset| {
                let to = if ratio == 1.0 {
                    tick_offset as f64
                } else {
                    (tick_offset as f64 * ratio).round()
                };
                let le = if ratio == 1.0 {
                    length as f64
                } else {
                    (length as f64 * ratio).round()
                };
                let tick = (anchor_tick + to as f32).max(0.0);
                let key =
                    (meta.origin_key as i32 + key_offset as i32).clamp(0, max_key as i32) as u8;
                let note = Note::from_raw(tick, key as u16, le as f32, velocity, channel);
                total += 1;
                if multi_track {
                    let dest_visual = (anchor_visual as i64 + track_offset as i64).max(0) as usize;
                    if dest_visual >= max_visual {
                        return;
                    }
                    let dest_doc = self.editor_state.data.document_track_at(dest_visual);
                    by_track.entry(dest_doc).or_default().push(note);
                } else {
                    single.push(note);
                }
            },
        );
        if decode_res.is_err() || total == 0 {
            return false;
        }

        self.push_history();
        self.selection_clear();

        if multi_track {
            insert_grouped_notes(self, by_track);
            self.mark_notes_changed();
            tracing::info!(
                "Editor: 已从二进制剪贴板多轨粘贴 {} 个音符（走带子格式）",
                total
            );
            return true;
        }

        let inserted = single.len();
        self.commit_pasted_notes((anchor_tick, 0), single);
        tracing::info!("Editor: 已从二进制剪贴板粘贴 {} 个音符", inserted);
        true
    }

    /// 尝试走单轨尾部追加快速路径：不满足条件返回 `None` 回退旧路径。
    fn try_paste_binary_single_track_fast(
        &mut self,
        bytes: &[u8],
        anchor_tick: f32,
        max_key: u16,
        ratio: f64,
    ) -> Option<bool> {
        let decoded = decode_clipboard_note_chunks(bytes, anchor_tick, max_key, ratio).ok()?;
        if decoded.count == 0 || !decoded.sorted {
            return None;
        }
        let current_track = self.editor_state.data.current_track;
        let can_append = self.editor_state.data.document.is_some() && {
            let track_notes = self.editor_state.data.track_notes(current_track);
            track_notes.is_empty()
                || track_notes
                    .last()
                    .is_some_and(|last| decoded.min_start_tick > last.start_tick)
        };
        if !can_append {
            return None;
        }
        Some(self.commit_decoded_note_chunks_fast(current_track, decoded))
    }

    /// 粘贴快速提交：已解码的 `NoteEvent` 分块零拷贝追加到目标轨并批量设置选区。
    fn commit_decoded_note_chunks_fast(
        &mut self,
        track: usize,
        decoded: DecodedClipboardNotes,
    ) -> bool {
        crate::profiling::tracy_span!("edit.clipboard.commit_decoded_chunks");
        let DecodedClipboardNotes {
            chunks,
            count,
            min_start_tick,
            max_end_tick,
            range_end_tick,
            min_key,
            max_key,
            ..
        } = decoded;
        let collab_sync = self.editor_state.data.collab_sync_enabled();
        let batch = if collab_sync {
            let mut batch = Vec::with_capacity(count);
            for chunk in &chunks {
                for note in chunk {
                    batch.push((
                        note.start_tick as f32,
                        note.key as u16,
                        (note.end_tick - note.start_tick) as f32,
                        note.velocity,
                        note.channel,
                        track,
                    ));
                }
            }
            Some(batch)
        } else {
            None
        };
        let before = self.editor_state.data.track_notes(track).len();
        self.push_history();
        self.selection_clear();
        let inserted = self.editor_state.data.batch_insert_note_chunks_to_track(
            track,
            chunks,
            max_end_tick,
            (min_start_tick, range_end_tick),
        );
        if inserted == 0 {
            self.editor_state.data.discard_last_history();
            return false;
        }
        if let Some(batch) = batch
            && !batch.is_empty()
        {
            lumino_message::events::emit(lumino_message::events::Event::Window(
                lumino_message::events::window::Event::local_notes_added_batch(batch),
            ));
        }
        let bounds = Some((
            min_start_tick as f32,
            max_end_tick as f32,
            max_key as u16,
            min_key as u16,
        ));
        self.selection_set_range(before, inserted, bounds);
        self.mark_notes_changed();
        tracing::info!("Editor: 已从二进制剪贴板粘贴 {} 个音符", inserted);
        true
    }

    /// JSON 载荷粘贴（纯函数，不触碰系统剪贴板，便于单元测试）。
    ///
    /// 走带格式（`type="arrangement"`）按 per-note `"track"` 视觉偏移多轨路由；
    /// 卷帘格式（无 `type`）偏移恒 0，走原单轨快路径，行为完全不变。
    /// JSON 粘贴（纯函数，不触碰系统剪贴板，便于单元测试）。
    ///
    /// `anchor_tick` 为片段原点对齐的精确 tick（普通粘贴传演奏指示线吸附位，
    /// 事件列表粘贴传右键行音符结束 tick）。
    pub(crate) fn paste_json_payload_at(&mut self, text: &str, anchor_tick: f32) -> bool {
        crate::profiling::tracy_span!("edit.clipboard.paste_json");
        let Some((origin_key, source_division, notes_value)) = self.parse_json_payload(text) else {
            return false;
        };
        let multi_track = self
            .parse_json_payload_is_arrangement(text)
            .unwrap_or(false);

        if !multi_track {
            // 卷帘子格式：原单轨路径（行为零变化）
            if let Some((anchor, pasted)) =
                self.parse_clipboard_notes(origin_key, source_division, &notes_value, anchor_tick)
                && !pasted.is_empty()
            {
                self.commit_pasted_notes(anchor, pasted);
                return true;
            }
            return false;
        }

        // 走带子格式：多轨路由
        let target_div = self
            .editor_state
            .data
            .document
            .as_ref()
            .map(|d| d.division)
            .unwrap_or(480);
        let ratio = match source_division {
            Some(src) if src != 0 && src != target_div => target_div as f64 / src as f64,
            _ => 1.0,
        };
        let max_key = self.editor_state.view.visible_key_count.saturating_sub(1);
        let current_track = self.editor_state.data.current_track;
        let anchor_visual = self
            .editor_state
            .data
            .visual_position_of(current_track)
            .unwrap_or(current_track);
        let max_visual = self
            .editor_state
            .data
            .document
            .as_ref()
            .map(|d| d.track_count())
            .unwrap_or(0);

        let mut by_track: HashMap<usize, Vec<Note>> = HashMap::new();
        for item in &notes_value {
            let (Some(raw_tick), Some(raw_length), Some(key_offset)) = (
                item.get("tick").and_then(|v| v.as_f64()),
                item.get("length").and_then(|v| v.as_f64()),
                item.get("key").and_then(|v| v.as_u64()),
            ) else {
                continue;
            };
            let velocity = item.get("velocity").and_then(|v| v.as_u64()).unwrap_or(100) as u8;
            let channel = item.get("channel").and_then(|c| c.as_u64()).unwrap_or(0) as u8;
            let track_offset = item
                .get("track")
                .and_then(|t| t.as_i64())
                .unwrap_or(0)
                .max(0) as usize;
            let dest_visual = anchor_visual + track_offset;
            if dest_visual >= max_visual {
                continue;
            }
            let dest_doc = self.editor_state.data.document_track_at(dest_visual);
            let tick_offset = if ratio == 1.0 {
                raw_tick as f32
            } else {
                (raw_tick * ratio).round() as f32
            };
            let length = if ratio == 1.0 {
                raw_length as f32
            } else {
                (raw_length * ratio).round() as f32
            };
            let key = origin_key.saturating_add(key_offset as u16).min(max_key);
            by_track.entry(dest_doc).or_default().push(Note::from_raw(
                (anchor_tick + tick_offset).max(0.0),
                key,
                length,
                velocity,
                channel,
            ));
        }
        if by_track.is_empty() {
            return false;
        }
        self.push_history();
        self.selection_clear();
        insert_grouped_notes(self, by_track);
        self.mark_notes_changed();
        tracing::info!("Editor: 已从 JSON 剪贴板多轨粘贴音符");
        true
    }

    /// 二进制载荷是否含有可粘贴的音符（右键菜单「粘贴」置灰判据的二进制路径）。
    ///
    /// 只看载荷头：`parse_clipboard_header` 对 v2 还会校验分块表（`count` 与表长
    /// 必须自洽），`count == 0` 的空载荷（本程序全选为空时的编码产物）视为
    /// 没有可粘贴内容。载荷体深处损坏时头仍可能合法，此时菜单会亮起而点击落空
    /// ——与深解码校验之间取舍的理由：菜单探测只在打开瞬间做一次，头校验已能
    /// 挡住「空剪贴板 / 普通应用写入的杂数据」这两种真实场景。
    pub(crate) fn binary_payload_has_pasteable_notes(bytes: &[u8]) -> bool {
        parse_clipboard_header(bytes).is_ok_and(|meta| meta.count > 0)
    }

    /// JSON 载荷是否含有可粘贴的音符（右键菜单「粘贴」置灰判据的文本路径）。
    ///
    /// 与 [`Self::paste_json_payload_at`] 同判别：卷帘子格式复用
    /// `parse_clipboard_notes` 的字段过滤结果（至少一条音符能落地）；走带
    /// 子格式还要落点音轨在文档范围内（按目标轨分组非空才算可粘贴，与粘贴端
    /// `by_track.is_empty()` 的返回口径一致），避免「菜单可用、点击全跳过」。
    pub(crate) fn json_payload_has_pasteable_notes(&self, text: &str) -> bool {
        let Some((origin_key, source_division, notes_value)) = self.parse_json_payload(text) else {
            return false;
        };
        if notes_value.is_empty() {
            return false;
        }
        let multi_track = self
            .parse_json_payload_is_arrangement(text)
            .unwrap_or(false);
        if !multi_track {
            return self
                .parse_clipboard_notes(origin_key, source_division, &notes_value, 0.0)
                .is_some_and(|(_, pasted)| !pasted.is_empty());
        }

        let current_track = self.editor_state.data.current_track;
        let anchor_visual = self
            .editor_state
            .data
            .visual_position_of(current_track)
            .unwrap_or(current_track);
        let max_visual = self
            .editor_state
            .data
            .document
            .as_ref()
            .map(|d| d.track_count())
            .unwrap_or(0);
        notes_value.iter().any(|item| {
            // 与粘贴端同一字段口径：tick / length / key 缺一即不是可落地音符
            let has_note_fields = item.get("tick").and_then(|v| v.as_f64()).is_some()
                && item.get("length").and_then(|v| v.as_f64()).is_some()
                && item.get("key").and_then(|v| v.as_u64()).is_some();
            if !has_note_fields {
                return false;
            }
            let track_offset = item
                .get("track")
                .and_then(|t| t.as_i64())
                .unwrap_or(0)
                .max(0) as usize;
            anchor_visual + track_offset < max_visual
        })
    }
}

/// 按目标文档轨分组批量插入（跨轨路由用）
///
/// 无平台依赖（JSON 路径在所有平台都需要它），故**不带 `cfg(windows)`**——
/// 带的话非 Windows 构建下 `paste_json_payload` 会找不到本函数。
///
/// 选区不在此处设置：卷帘选区是单轨索引位图，无法表达跨轨选择；走带侧由
/// [`Self::apply_clipboard_paste_entries`] 统一冻结新粘贴音符。
fn insert_grouped_notes(editor: &mut Editor, by_track: HashMap<usize, Vec<Note>>) -> usize {
    crate::profiling::tracy_span!("edit.clipboard.insert_grouped");
    let current_track = editor.editor_state.data.current_track;
    let collab_sync = editor.editor_state.data.collab_sync_enabled();
    let mut inserted = 0usize;
    let mut batch_acc: Vec<(f32, u16, f32, u8, u8, usize)> = Vec::new();
    for (dest_track, notes) in by_track {
        let ids = editor
            .editor_state
            .data
            .batch_insert_notes_to_track_with_ids(dest_track, &notes);
        // DEBT-03 #120：按实际插入数计数与广播（目标轨不存在时 ids 为空）
        let actual = ids.len();
        if actual == 0 {
            tracing::warn!(
                "粘贴：目标轨 {dest_track} 不存在，跳过 {} 个音符",
                notes.len()
            );
            continue;
        }
        for note in notes.iter().take(actual) {
            inserted += 1;
            if collab_sync {
                batch_acc.push((
                    note.tick,
                    note.key,
                    note.length,
                    note.velocity,
                    note.channel,
                    dest_track,
                ));
            }
        }
        if dest_track == current_track {
            editor.mark_notes_changed();
        }
        editor
            .editor_state
            .data
            .mark_track_notes_changed_for(Some(HashSet::from([dest_track])));
    }
    if !batch_acc.is_empty() {
        lumino_message::events::emit(lumino_message::events::Event::Window(
            lumino_message::events::window::Event::local_notes_added_batch(batch_acc),
        ));
    }
    inserted
}
