//! Canvas 尺寸/偏移更新后的视口钳正。
//!
//! 取消最小缩放后，视口变大不再自动抬升 `zoom_y` 去“铺满”（那会把用户
//! 缩小的视图强行拉回，等同于隐藏的最小缩放）。这里只按新视口钳制滚动范围。

use crate::message::{Point2, Size2};
use crate::root::Root;
use lumino_editor_state::editor_state::EditorState;

impl Root {
    /// 更新 Canvas 位置与尺寸，并按当前卷帘方向重新钳正视口
    pub(super) fn canvas_bounds(&mut self, offset: Point2, size: Size2) -> bool {
        self.editor
            .editor_state
            .canvas
            .set_offset(offset.x, offset.y);
        self.editor
            .editor_state
            .canvas
            .set_size(size.width, size.height);

        let state = &mut self.editor.editor_state;
        let is_vertical = state.is_vertical_roll;
        if is_vertical {
            clamp_vertical_viewport(state);
        } else {
            clamp_horizontal_viewport(state);
        }

        true
    }
}

/// 纵向卷帘：钳制滚动（键盘水平轴 + 时间垂直轴）
fn clamp_vertical_viewport(state: &mut EditorState) {
    let keyboard_h = state.view.keyboard_width;
    let vh_grid = (state.canvas.size_y - state.view.ruler_height - keyboard_h).max(0.0);
    let vw_keyboard = state.canvas.size_x.max(0.0);
    // 钳制滚动：scroll_y 按宽度（键盘水平），scroll_x 按网格高度（时间垂直）
    let ms_y = (state.max_scroll.1 - vw_keyboard).max(0.0);
    state.view.scroll_y = state.view.scroll_y.min(ms_y).max(0.0);
    let ms_x = (state.max_scroll.0 - vh_grid).max(0.0);
    state.view.scroll_x = state.view.scroll_x.min(ms_x).max(0.0);
}

/// 横向钢琴卷帘：按视口尺寸钳制滚动范围
fn clamp_horizontal_viewport(state: &mut EditorState) {
    let vh = (state.canvas.size_y - state.view.ruler_height).max(0.0);
    let vw = (state.canvas.size_x - state.view.keyboard_width).max(0.0);

    // 重新钳制滚动位置
    let ms_y = (state.max_scroll.1 - vh).max(0.0);
    state.view.scroll_y = state.view.scroll_y.min(ms_y);
    let ms_x = (state.max_scroll.0 - vw).max(0.0);
    state.view.scroll_x = state.view.scroll_x.min(ms_x);
}
