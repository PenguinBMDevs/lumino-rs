//! 选中音符的逐音符描边矩形。
//!
//! 卷帘选区在多选时不再绘制整体包围盒，而是对每个选中音符绘制描边。
//! 这里只负责产出屏幕本地坐标矩形（画布本地，不含 `canvas.offset`），
//! 由视图层统一裁剪与绘制。

use super::visible_notes::NOTES_WINDOW_LOOKBACK;
use crate::Editor;

/// 直接遍历选中集合的规模上限；更大选区改走视口窗口扫描，避免逐帧遍历百万级位图。
const DIRECT_SELECTION_LIMIT: usize = 4096;

/// 屏幕本地矩形：(min_x, max_x, min_y, max_y)。
type ScreenRect = (f32, f32, f32, f32);

impl Editor {
    /// 当前选中音符的逐音符屏幕矩形（画布本地坐标，未裁剪到视口）。
    ///
    /// - 小选区直接遍历 `selected_notes`；
    /// - 大选区只扫描当前视口内的音符窗口并按位图过滤，保证每帧代价与选区总量解耦；
    /// - 拖动 / 复制 / 拉伸 ghost 位置沿用与渲染同源的 `build_ghost_delta_positions`。
    pub fn selected_note_screen_rects(&self) -> Vec<ScreenRect> {
        crate::profiling::tracy_span!("edit.selected_note_rects");
        let selected = &self.editor_state.interaction.selected_notes;
        if selected.is_empty() {
            return Vec::new();
        }
        let indices = self.selected_note_indices_for_outline(selected);
        if indices.is_empty() {
            return Vec::new();
        }
        let ghost_positions = if self.has_active_ghost_delta_state() {
            self.build_ghost_delta_positions(&indices)
        } else {
            Vec::new()
        };
        let mut ghost_iter = ghost_positions.into_iter().peekable();
        let data = &self.editor_state.data;
        let mut rects = Vec::with_capacity(indices.len());
        for index in indices {
            let Some(note) = data.get_note_view(index) else {
                continue;
            };
            let (mut tick, mut key, mut length) = (note.tick, note.key, note.length);
            if ghost_iter
                .peek()
                .is_some_and(|(ghost_idx, _)| *ghost_idx == index)
                && let Some((_, (ghost_tick, ghost_key, ghost_length))) = ghost_iter.next()
            {
                tick = ghost_tick;
                key = ghost_key;
                length = ghost_length;
            }
            rects.push(note_screen_rect(self, tick, key, length));
        }
        rects
    }

    /// 需要绘制描边的音符下标（小选区全量；大选区仅视口窗口内）。
    fn selected_note_indices_for_outline(
        &self,
        selected: &lumino_editor_state::SelectionSet,
    ) -> Vec<usize> {
        if selected.len() <= DIRECT_SELECTION_LIMIT {
            return selected.iter().collect();
        }
        let (visible_tick_start, visible_tick_end, visible_key_min, visible_key_max) =
            self.compute_visible_range(0.0);
        let notes = self.editor_state.data.current_track_notes();
        let start_tick = visible_tick_start.max(0.0) as u32;
        let end_tick = visible_tick_end.max(0.0) as u32;
        if end_tick < start_tick {
            return Vec::new();
        }
        let (lo, hi) = notes.window_range(
            start_tick,
            end_tick.saturating_add(1),
            NOTES_WINDOW_LOOKBACK,
        );
        notes
            .iter_window(lo, hi)
            .filter_map(|(index, note)| {
                let key = u16::from(note.key);
                let visible = key >= visible_key_min
                    && key <= visible_key_max
                    && note.end_tick as f32 >= visible_tick_start
                    && note.start_tick as f32 <= visible_tick_end;
                (visible && selected.contains(&index)).then_some(index)
            })
            .collect()
    }
}

/// 单个音符 → 屏幕本地矩形（横向 / 纵向转置同源）。
fn note_screen_rect(editor: &Editor, tick: f32, key: u16, length: f32) -> ScreenRect {
    let view = &editor.editor_state.view;
    let end_tick = tick + length;
    if editor.editor_state.is_vertical_roll {
        let grid_bottom = editor.editor_state.canvas.size_y - view.keyboard_width;
        let min_x = key as f32 * view.zoom_y - view.scroll_y;
        let max_x = min_x + view.zoom_y;
        let min_y = grid_bottom - end_tick * view.zoom_x + view.scroll_x;
        let max_y = grid_bottom - tick * view.zoom_x + view.scroll_x;
        (min_x, max_x, min_y.min(max_y), min_y.max(max_y))
    } else {
        let min_x = view.tick_to_x(tick);
        let max_x = view.tick_to_x(end_tick);
        let min_y = view.key_to_y(key);
        (min_x, max_x, min_y, min_y + view.zoom_y)
    }
}
