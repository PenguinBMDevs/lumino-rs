//! 音符数据更新 — 统一全量渲染：事件段内增量 + 预览
//!
//! 包含 Host 的以下方法：
//! - `update_note_data_for_wgpu_thread`: 更新音符数据
//! - `build_preview_instances`: 构建预览音符实例

use crate::host::Host;
use crate::host::render::note_worker;
use lumino_gfx::{NoteEvent, NoteInstance, OnionSkinStreamMsg};

/// 主音轨音符描边：固定 1 像素（用户要求）
const MAIN_TRACK_BORDER_WIDTH: u32 = 1;

/// 编码当前音轨实例的 border_width：低 8 位 = 固定 1 像素描边，
/// bits 8..15 = 力度，高 16 位 = track_idx + 1（统一全量渲染中 VS 据此判断主音轨
/// 并输出稳定深度）。
fn main_track_border_width(track_idx: usize, velocity: u8) -> u32 {
    lumino_gfx::encode_border_width(MAIN_TRACK_BORDER_WIDTH, (track_idx as u32) + 1, velocity)
}

/// ghost 拖动可见索引收集的 overscan 因子（与历史可见收集一致）
const GHOST_OVERSCAN: f32 = 0.5;

/// 单条 `UpdateMany` 消息的实例上限（1M × 16B = 16MB）。
///
/// 重排受影响区间可达整轨（如全选量化重排）——分块发送以约束单条消息
/// 大小与渲染线程瞬时内存；与生产者侧 `REORDER_SPAN_CHUNK`、渲染侧
/// `GpuNoteBuffer::move_range` 的块大小一致。
const MAX_UPDATE_SEGMENT: usize = 1 << 20;

/// 将一段连续区间拆分为 ≤ `max_chunk` 的连续块（防超大单消息）。
///
/// 返回 `(start_index, instances)` 序列，索引首尾相接、并集 = 原区间。
fn split_update_chunks(
    start: usize,
    instances: Vec<NoteInstance>,
    max_chunk: usize,
) -> Vec<(usize, Vec<NoteInstance>)> {
    if instances.len() <= max_chunk || max_chunk == 0 {
        return vec![(start, instances)];
    }
    instances
        .chunks(max_chunk)
        .enumerate()
        .map(|(offset, chunk)| (start + offset * max_chunk, chunk.to_vec()))
        .collect()
}

/// 正在绘制的音符（Drawing 状态）几何：`(tick, key, length)`；非 Drawing 返回 `None`。
fn drawing_preview_geometry(
    edit_state: &crate::editor::EditState,
    preview_default_length: f32,
) -> Option<(f32, u16, f32)> {
    if let crate::editor::EditState::Drawing {
        start_tick,
        key,
        current_tick,
    } = edit_state
    {
        let (tick, length) = if *current_tick > *start_tick {
            (*start_tick, *current_tick - *start_tick)
        } else if *current_tick < *start_tick {
            (*current_tick, *start_tick - *current_tick)
        } else {
            (*start_tick, preview_default_length)
        };
        return Some((tick, *key, length));
    }
    None
}

/// 图片转 MIDI 预览实例：主轨实色 + 其他轨洋葱皮颜色（非哨兵，与旧渲染一致）。
fn i2m_preview_instances(editor: &crate::editor::Editor) -> Vec<NoteInstance> {
    let (main_preview, onion_preview) = note_worker::collect_i2m_preview_notes(editor);
    if main_preview.is_empty() && onion_preview.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(main_preview.len() + onion_preview.len());
    for (tick, key, length) in main_preview {
        out.push(NoteInstance::new(
            tick,
            key,
            length,
            note_worker::MAIN_TRACK_NOTE_COLOR,
            MAIN_TRACK_BORDER_WIDTH,
        ));
    }
    for (tick, key, length, onion_color) in onion_preview {
        out.push(NoteInstance::new(
            tick,
            key,
            length,
            onion_color,
            MAIN_TRACK_BORDER_WIDTH,
        ));
    }
    out
}

impl Host {
    /// 更新 WGPU 渲染线程的音符数据（统一全量渲染，2026-08-06）
    ///
    /// GPU buffer 常驻**所有轨全部音符**（洋葱皮全量会话 + 段表），主音轨 =
    /// 当前音轨段（ViewState uniform 着色，切轨零重传）。本函数只负责：
    /// 1. 未知变化兜底（undo/加载/散改）→ 强制全量会话分块重建（CPU 峰值可控）
    /// 2. 编辑事件 → 段内 UpdateMany（index = notes 索引，GPU 布局 = 全量轨段）
    /// 3. ghost 拖动 / 复制副本 → 段内 UpdateMany / 预览通道
    /// 4. 预览音符（Drawing/hover/i2m）→ 独立预览渲染器
    ///
    /// 滚动/缩放/切轨**零重传**：视口变化只更新 camera uniform（渲染线程
    /// prepare_pass），GPU cull 每帧剔除；切轨只发 SetViewState（onion_skin
    /// 决策层检测 current_track 变化）。
    pub(crate) fn update_note_data_for_wgpu_thread(&mut self) {
        puffin::profile_scope!("update_note_data");

        // 走带模式使用 arrangement_renderer，不需要音符实例
        if self.root.is_arrangement_mode() {
            return;
        }

        // ── 1. 未知变化兜底：undo/redo/加载/散改等无事件可对账的变化
        // → 强制全量会话重建（洋葱皮分块流式；段表重建后主音轨段 = 最新 document）
        force_full_rebuild_on_note_data_dirty(self);

        // ── 2. 主音轨事件级增量（段内）：index = notes 索引（保序，
        // GPU 段内位置 = 段 offset + index，由渲染线程按当前音轨段应用）
        apply_main_track_note_delta(self);

        // ── 3. ghost 拖动 / 复制副本（拖动中 document 未变，只更新被拖音符）──
        let mut preview_instances = ghost_drag_preview_instances(self);

        // ── 4. 预览音符（Drawing / hover / i2m）→ 合并到同一预览列表
        preview_instances.extend(build_preview_instances(self));
        preview_instances.extend(crate::host::render::mask_preview::instances(
            &self.root.editor,
        ));
        flush_preview_instances(self, preview_instances);

        // 更新光标位置缓存
        self.render_ctx.last_cursor_position = self.window_ctx.cursor_position;
    }
}

/// 未知变化兜底：清空增量事件并请求下一帧全量会话重建（undo/加载/散改）。
fn force_full_rebuild_on_note_data_dirty(root: &mut Host) {
    if root.root.editor.editor_state.data.note_delta_dirty {
        let data = &mut root.root.editor.editor_state.data;
        data.note_delta_events.clear();
        data.note_delta_dirty = false;
        root.render_ctx.onion_skin_state.force_full_next();
        // 内容脏：全量重建必须在本帧 present 前可见（走等待路径）
        root.render_ctx.mark_render_content_dirty();
    }
}

/// 主音轨事件级增量：UpdateRange 合并为段内 UpdateMany，Insert/Remove 直发。
fn apply_main_track_note_delta(root: &mut Host) {
    let events = root.root.editor.editor_state.data.take_note_delta_events();
    if !events.is_empty() {
        // 内容脏：音符 Insert/Update/Remove 必须立即显示
        // （`wait_for_frame` 修复的「音符放置后不立即显示」竞态即由此保证）
        root.render_ctx.mark_render_content_dirty();
        let current_track = root.root.editor.editor_state.data.current_track;
        let color = lumino_extras::palette::current_track_color_f32(current_track);
        // 合并连续 UpdateRange；遇到 Insert/Remove 时先 flush 当前 UpdateRange
        let mut max_len_observed = 0u32;
        let mut update_segments: Vec<(usize, Vec<NoteInstance>)> = Vec::new();
        for event in &events {
            match event {
                lumino_editor_state::NoteDeltaEvent::UpdateRange { start_index, notes } => {
                    for (offset, note) in notes.iter().enumerate() {
                        max_len_observed = max_len_observed.max(
                            crate::host::render::onion_skin::note_length_upper(note.length),
                        );
                        let idx = start_index + offset;
                        let instance = NoteInstance::new(
                            note.tick,
                            note.key as u8,
                            note.length,
                            color,
                            main_track_border_width(current_track, note.velocity),
                        );
                        match update_segments.last_mut() {
                            Some((next, insts)) if *next == idx => {
                                insts.push(instance);
                                *next = idx + 1;
                            }
                            _ => update_segments.push((idx + 1, vec![instance])),
                        }
                    }
                }
                lumino_editor_state::NoteDeltaEvent::InsertAt { index, note } => {
                    max_len_observed = max_len_observed.max(
                        crate::host::render::onion_skin::note_length_upper(note.length),
                    );
                    flush_note_update_segments(root, &mut update_segments);
                    let instance = NoteInstance::new(
                        note.tick,
                        note.key as u8,
                        note.length,
                        color,
                        main_track_border_width(current_track, note.velocity),
                    );
                    root.send_note_event_to_render_thread(NoteEvent::Insert {
                        index: *index,
                        instances: vec![instance],
                    });
                }
                lumino_editor_state::NoteDeltaEvent::RemoveAt { index, count } => {
                    flush_note_update_segments(root, &mut update_segments);
                    root.send_note_event_to_render_thread(NoteEvent::RemoveAt {
                        index: *index,
                        count: *count,
                    });
                }
            }
        }
        flush_note_update_segments(root, &mut update_segments);
        if max_len_observed > 0 {
            root.render_ctx
                .onion_skin_state
                .observe_track_max_len(current_track, max_len_observed);
        }
        tracing::trace!(
            "[note-delta] 段内增量：{} 事件（GPU 布局 = 全量轨段）",
            events.len()
        );
    }
}

/// 把累积的连续段按 `MAX_UPDATE_SEGMENT` 分块下发为 `UpdateMany`。
fn flush_note_update_segments(root: &Host, segments: &mut Vec<(usize, Vec<NoteInstance>)>) {
    for (next, instances) in segments.drain(..) {
        if instances.is_empty() {
            continue;
        }
        let start = next - instances.len();
        // 大区间分块发送：单条消息 ≤ MAX_UPDATE_SEGMENT（防超大消息/瞬时峰值）
        for (chunk_start, chunk) in split_update_chunks(start, instances, MAX_UPDATE_SEGMENT) {
            root.send_note_event_to_render_thread(NoteEvent::UpdateMany {
                start_index: chunk_start,
                instances: chunk,
            });
        }
    }
}

/// ghost 拖动 / 复制副本：段内 UpdateMany 或合并进预览列表（document 未变）。
fn ghost_drag_preview_instances(root: &mut Host) -> Vec<NoteInstance> {
    let mut preview_instances = Vec::new();
    if root.root.editor.has_active_ghost_delta_state() {
        let editor = &root.root.editor;
        // 视口内 notes 索引收集（仅索引，O(视口内)；ghost 拖动帧低频）
        let mut scratch: Vec<(f32, u16, f32)> = Vec::new();
        let mut indices: Vec<usize> = Vec::new();
        editor.collect_visible_note_data(&mut scratch, Some(&mut indices), GHOST_OVERSCAN);

        let copy_active = editor.has_pending_copy_drag();
        let current_track = root.root.editor.editor_state.data.current_track;
        let track_color = lumino_extras::palette::current_track_color_f32(current_track);

        if copy_active {
            // 复制副本 → 合并到预览列表（原件已在 GPU 段原位，副本叠加渲染）
            let copy_color = note_worker::MAIN_TRACK_NOTE_COLOR;
            let copies = editor.build_copy_ghost_positions(&indices);
            if !copies.is_empty() {
                root.render_ctx.mark_render_content_dirty();
            }
            preview_instances.reserve(copies.len());
            for &(tick, key, length) in &copies {
                preview_instances.push(NoteInstance::new(
                    tick,
                    key as u8,
                    length,
                    copy_color,
                    MAIN_TRACK_BORDER_WIDTH,
                ));
            }
        } else {
            // 普通 ghost 拖动 → 段内 UpdateMany（index = notes 索引）
            let positions = editor.build_ghost_delta_positions(&indices);
            if !positions.is_empty() {
                root.render_ctx.mark_render_content_dirty();
                // 合并连续段（段元组 (下一个位置, 实例列表)）
                let mut segments: Vec<(usize, Vec<NoteInstance>)> = Vec::new();
                for (idx, (tick, key, length)) in positions {
                    let velocity = root
                        .root
                        .editor
                        .editor_state
                        .data
                        .get_note_view(idx)
                        .map_or(100, |note| note.velocity);
                    let instance = NoteInstance::new(
                        tick,
                        key as u8,
                        length,
                        track_color,
                        main_track_border_width(current_track, velocity),
                    );
                    match segments.last_mut() {
                        Some((next, insts)) if *next == idx => {
                            insts.push(instance);
                            *next = idx + 1;
                        }
                        _ => segments.push((idx + 1, vec![instance])),
                    }
                }
                for (next, instances) in segments {
                    root.send_note_event_to_render_thread(NoteEvent::UpdateMany {
                        start_index: next - instances.len(),
                        instances,
                    });
                }
            }
        }
    }
    preview_instances
}

/// 预览实例内容变化时下发并置内容脏标记（含缓存更新）。
fn flush_preview_instances(root: &mut Host, preview_instances: Vec<NoteInstance>) {
    // 仅在预览内容**真的变化**时下发并置内容脏标记：
    // - 内容不变的 hover 预览若每帧置脏，滚动/缩放时会永远走等待路径，
    //   「在途帧闸门 + 纯视口帧免等待」完全失效；
    // - 顺带消除渲染侧每帧 `upload_instances` → `update_cull_info` 重建
    //   cull/render bind group 的固定开销（预览不变时无事可做）。
    if !crate::host::render_ctx::same_preview_instances(
        &root.render_ctx.last_preview_instances,
        &preview_instances,
    ) {
        root.render_ctx.mark_render_content_dirty();
        root.render_ctx.last_preview_instances = preview_instances.clone();
        if !root.send_onion_skin_msg_to_render_thread(OnionSkinStreamMsg::PreviewInstances(
            preview_instances,
        )) {
            tracing::debug!("预览实例未送达（渲染线程忙或已退出；预览将在后续变化时重发）");
        }
    }
}

/// 构建预览音符实例（Drawing / hover / i2m 预览，统一全量渲染用）
///
/// 预览音符不在 document 中、不进全量 buffer；变化时整体发送到独立
/// 预览渲染器（`OnionSkinStreamMsg::PreviewInstances`）。无预览返回空 Vec。
fn build_preview_instances(root: &Host) -> Vec<NoteInstance> {
    let editor = &root.root.editor;
    let edit_state = &editor.editor_state.interaction.edit_state;
    let default_note_length = editor.editor_state.view.default_note_length;
    let snap_precision = editor.editor_state.view.snap_precision;
    let preview_default_length = editor
        .editor_state
        .view
        .last_note_length
        .unwrap_or(default_note_length);
    let color = note_worker::MAIN_TRACK_NOTE_COLOR;

    // 画刷待确认笔画（§18 长笔画掉帧修复）：方块预览走**音符预览通路**
    // （`new_preview` + 哨兵 → 着色器 70% alpha、不画边框），与 √ 生成的音符
    // 同一个着色器；实例数由视口窗口界定，每帧成本与笔画长度无关。
    // 旧路径（上一代 canvas 逐块 `Frame::fill`）实测 8 万方块 = 单帧 81.6ms。
    //
    // 与曲线/形状/文字同一条可见性规则：只在**画刷工具或鼠标工具**下渲染
    // （见 `Editor::pending_preview_visible`）——待确认笔画不因切换工具被丢弃，
    // 但也不该在铅笔/橡皮等音符编辑工具下当浮层干扰编辑。
    if editor.editor_state.brush_tool.has_pending()
        && editor.pending_preview_visible(crate::message::Tool::Brush)
    {
        return editor
            .brush_preview_note_instances()
            .into_iter()
            .map(|(tick, key, length, color)| NoteInstance::new_preview(tick, key, length, color))
            .collect();
    }

    // 正在绘制的音符（Drawing 状态）— 预览音符用 new_preview（哨兵）
    if let Some((tick, key, length)) = drawing_preview_geometry(edit_state, preview_default_length)
    {
        return vec![NoteInstance::new_preview(
            tick,
            key as u8,
            length.max(snap_precision),
            color,
        )];
    }

    // 图片转 MIDI 预览：主轨实色 + 其他轨洋葱皮颜色（非哨兵，与旧渲染一致）
    let i2m = &editor.editor_state.image_to_midi;
    if i2m.is_active() {
        return i2m_preview_instances(editor);
    }

    // hover 预览（铅笔工具 + Idle 状态，跟随鼠标指针，转置支持）
    if let Some((tick, key)) = hover_preview_geometry(root) {
        return vec![NoteInstance::new_preview(
            tick,
            key as u8,
            preview_default_length.max(snap_precision),
            color,
        )];
    }

    Vec::new()
}

/// hover 预览几何：`(tick, key)`（铅笔工具 + Idle 状态，跟随鼠标指针，转置支持）。
fn hover_preview_geometry(root: &Host) -> Option<(f32, u16)> {
    let editor = &root.root.editor;
    let edit_state = &editor.editor_state.interaction.edit_state;
    if matches!(edit_state, crate::editor::EditState::Idle)
        && editor.editor_state.current_tool() == crate::message::Tool::Pencil
        && root.root.should_render_preview_note()
        && let Some((cx, cy)) = editor.editor_state.canvas.cursor_position
    {
        let view = &editor.editor_state.view;
        let canvas = &editor.editor_state.canvas;
        let local_x = cx - canvas.offset_x;
        let local_y = cy - canvas.offset_y;
        let is_vertical = editor.editor_state.is_vertical_roll;
        let in_canvas = if is_vertical {
            let grid_bottom = canvas.size_y - view.keyboard_width;
            local_x >= 0.0 && local_x < canvas.size_x && local_y >= 0.0 && local_y <= grid_bottom
        } else {
            local_x >= view.keyboard_width
                && local_y >= view.ruler_height
                && local_x < canvas.size_x
                && local_y < canvas.size_y
        };
        if in_canvas {
            let (tick, key) = if is_vertical {
                let grid_bottom = canvas.size_y - view.keyboard_width;
                let t = (grid_bottom - local_y + view.scroll_x) / view.zoom_x;
                let k_f = (local_x + view.scroll_y) / view.zoom_y;
                let k = k_f
                    .round()
                    .clamp(0.0, view.visible_key_count.saturating_sub(1) as f32)
                    as u16;
                (view.snap_tick(t).max(0.0), k)
            } else {
                let t = view.snap_tick(view.x_to_tick(local_x)).max(0.0);
                let k = view.y_to_key(local_y);
                (t, k)
            };
            return Some((tick, key));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inst(tick: f32) -> NoteInstance {
        NoteInstance::new(tick, 60, 10.0, [1.0, 0.0, 0.0, 1.0], 1)
    }

    #[test]
    fn test_split_update_chunks_contiguous_and_bounded() {
        // 5 个实例、每块 ≤ 2 → 3 块（2/2/1），索引首尾相接、并集 = 原区间
        let instances: Vec<NoteInstance> = (0..5).map(|i| inst(i as f32)).collect();
        let chunks = split_update_chunks(100, instances, 2);
        assert_eq!(chunks.len(), 3);
        assert_eq!(chunks[0].0, 100);
        assert_eq!(chunks[0].1.len(), 2);
        assert_eq!(chunks[1].0, 102);
        assert_eq!(chunks[1].1.len(), 2);
        assert_eq!(chunks[2].0, 104);
        assert_eq!(chunks[2].1.len(), 1);
        let ticks: Vec<f32> = chunks
            .iter()
            .flat_map(|(_, c)| c.iter().map(|n| n.start_length[0]))
            .collect();
        assert_eq!(ticks, vec![0.0, 1.0, 2.0, 3.0, 4.0], "内容顺序必须保持");
    }

    #[test]
    fn test_split_update_chunks_small_keeps_single_message() {
        let instances: Vec<NoteInstance> = (0..2).map(|i| inst(i as f32)).collect();
        let chunks = split_update_chunks(7, instances, 1024);
        assert_eq!(chunks.len(), 1, "小负载不拆分");
        assert_eq!(chunks[0].0, 7);
        assert_eq!(chunks[0].1.len(), 2);
    }

    /// 主轨实例编码：边框 1px + 力度（bits 8..15）+ track_enc（高 16 位）。
    ///
    /// 漏写力度位会让主轨音符在默认开启的力度颜色显示下变成全灰（velocity = 0）。
    #[test]
    fn test_main_track_border_width_encodes_velocity() {
        let border = main_track_border_width(3, 100);
        assert_eq!(lumino_gfx::border_px(border), 1);
        assert_eq!(lumino_gfx::note_velocity(border), 100);
        assert_eq!(lumino_gfx::track_enc(border), 4);
    }
}
