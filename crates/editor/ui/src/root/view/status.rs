//! 状态栏用的工程统计。
//!
//! 状态栏内容（左侧描述 / GPU 指标组 / CPU·MEM·FPS / 右侧文本 / 点 MEM 打开
//! 内存监控）已全部由 egui 绘制（`chrome::statusbar::show_model`），上一代 视图已删除。

use crate::root::Root;

impl Root {
    /// 当前工程的音符总数（按 `track_notes_gen` 缓存；UI-015 状态栏显示用）。
    pub(super) fn editor_note_count(&self) -> usize {
        let data = &self.editor.editor_state.data;
        let generation = data.track_notes_gen;
        {
            let cached = self.note_count_cache.borrow();
            if cached.0 == generation {
                return cached.1;
            }
        }
        let count = match data.document.as_ref() {
            Some(doc) => (0..doc.track_count())
                .map(|track_idx| doc.track_notes(track_idx).len())
                .sum(),
            None => 0,
        };
        *self.note_count_cache.borrow_mut() = (generation, count);
        count
    }
}
