//! 框选框与选中音符描边：生产状态 → egui 模型。
//!
//! 1. 拖拽中（`EditState::Selecting`）显示半透明选框；
//!    弹簧模式取动画位置，Direct 模式取实时位置；
//! 2. 已选音符逐音符描边高亮，不画整体包围盒（多选时每个音符各自描边）；
//! 3. 全部矩形裁剪到卷帘内容区（键盘列 / 标尺 / 窗口外不显示）。

use lumino_core::storage::config::SelectionBoxMode;
use lumino_ui_egui::marquee::MarqueeModel;

use crate::root::Root;

impl Root {
    /// 本帧框选框模型（窗口逻辑坐标）。
    pub fn marquee_model(&self) -> MarqueeModel {
        if !self.sidebar.piano_roll_visible {
            return MarqueeModel::default();
        }
        let editor = &self.editor;
        let canvas = &editor.editor_state.canvas;
        let offset = egui::vec2(canvas.offset_x, canvas.offset_y);
        let Some(content) = self.canvas_overlay_clip() else {
            return MarqueeModel::default();
        };
        if content.width() <= 0.0 || content.height() <= 0.0 {
            return MarqueeModel::default();
        }

        let mut rects = Vec::new();
        let mut push_local = |min_x: f32, max_x: f32, min_y: f32, max_y: f32| {
            let rect = egui::Rect::from_min_max(
                egui::pos2(min_x + offset.x, min_y + offset.y),
                egui::pos2(max_x + offset.x, max_y + offset.y),
            );
            let clipped = rect.intersect(content);
            if clipped.width() > 0.0 && clipped.height() > 0.0 {
                rects.push(clipped);
            }
        };

        // 1) 拖拽中的选框。
        let selection_box = if editor.selection_box_mode() == SelectionBoxMode::Direct {
            editor.get_selection_box()
        } else {
            editor
                .selection_box_anim()
                .map(|anim| (anim.start_pos, anim.current_pos))
                .or_else(|| editor.get_selection_box())
        };
        if let Some((start, current)) = selection_box {
            push_local(
                start.x.min(current.x),
                start.x.max(current.x),
                start.y.min(current.y),
                start.y.max(current.y),
            );
        }

        // 2) 选中音符：逐音符描边矩形（不再生成整体包围盒）。
        let mut selected_note_rects = Vec::new();
        for (min_x, max_x, min_y, max_y) in editor.selected_note_screen_rects() {
            let rect = egui::Rect::from_min_max(
                egui::pos2(min_x + offset.x, min_y + offset.y),
                egui::pos2(max_x + offset.x, max_y + offset.y),
            );
            let visible = rect.intersect(content);
            if visible.width() > 0.0 && visible.height() > 0.0 {
                selected_note_rects.push(rect);
            }
        }

        MarqueeModel {
            rects,
            selected_note_rects,
            clip: Some(content),
        }
    }
}
