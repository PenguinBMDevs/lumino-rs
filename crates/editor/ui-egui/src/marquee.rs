//! 框选框（拖拽矩形）与选中音符描边高亮——egui 版。
//!
//! - 拖拽中的框选：灰色 3px 边框 + 半透明灰色填充；
//! - 已选音符：逐音符描边高亮（无整体包围盒、无填充），多选时每个音符各自描边。

use egui::{Color32, CornerRadius, Painter, Rect, Stroke, StrokeKind};

use crate::theme;

/// 框选框边框色（0.62 灰）。
pub const STROKE: Color32 = Color32::from_rgb(158, 158, 158);
/// 填充色（0.78 灰，35% 透明）。
pub const FILL: Color32 = Color32::from_rgba_premultiplied(69, 69, 69, 89);
/// 边框宽度。
pub const STROKE_WIDTH: f32 = 3.0;
/// 选中音符描边宽度。
pub const SELECTED_STROKE_WIDTH: f32 = 2.0;

/// 框选框与选中音符描边模型（窗口逻辑坐标）。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MarqueeModel {
    /// 拖拽中的框选矩形（已裁剪到内容区）。
    pub rects: Vec<Rect>,
    /// 选中音符的逐音符描边矩形（未裁剪，绘制时按 `clip` 裁剪）。
    pub selected_note_rects: Vec<Rect>,
    /// 画布内容区裁剪（仅约束 `selected_note_rects`）。
    pub clip: Option<Rect>,
}

impl MarqueeModel {
    /// 是否没有内容。
    pub fn is_empty(&self) -> bool {
        self.rects.is_empty() && self.selected_note_rects.is_empty()
    }
}

/// 绘制拖拽框选与选中音符描边。
pub fn show(ui: &egui::Ui, model: &MarqueeModel) {
    let painter = ui.painter();
    for rect in &model.rects {
        if rect.width() <= 0.0 || rect.height() <= 0.0 {
            continue;
        }
        painter.rect_filled(*rect, CornerRadius::ZERO, FILL);
        painter.rect_stroke(
            *rect,
            CornerRadius::ZERO,
            Stroke::new(STROKE_WIDTH, STROKE),
            StrokeKind::Middle,
        );
    }
    if model.selected_note_rects.is_empty() {
        return;
    }
    match model.clip {
        Some(clip) => {
            show_selected_outlines(&painter.with_clip_rect(clip), &model.selected_note_rects)
        }
        None => show_selected_outlines(painter, &model.selected_note_rects),
    }
}

/// 逐音符描边：只画轮廓、不填充，选中色跟随主题。
fn show_selected_outlines(painter: &Painter, rects: &[Rect]) {
    let stroke = Stroke::new(SELECTED_STROKE_WIDTH, theme::selection());
    for rect in rects {
        if rect.width() <= 0.0 || rect.height() <= 0.0 {
            continue;
        }
        painter.rect_stroke(*rect, CornerRadius::ZERO, stroke, StrokeKind::Inside);
    }
}
