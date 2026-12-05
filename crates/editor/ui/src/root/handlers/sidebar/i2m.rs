//! 图片转 MIDI 的收尾逻辑
//!
//! 转换线程已移到 Runner（H-D1d）：结果经 `Root::apply_i2m_result` 注入后，
//! 与「缓存命中」路径共用 [`Root::finish_i2m_conversion`]，保证两条路径一致。

use crate::root::Root;
use lumino_editor_state::ImageToMidiPreview;

impl Root {
    /// 转换成功后的统一收尾：设置预览 + 切 Y 向选择工具 + 失效缓存
    ///
    /// 供后台转换完成与缓存命中两条路径复用（DRAW-030）。
    pub(crate) fn finish_i2m_conversion(&mut self, preview: ImageToMidiPreview) {
        self.editor.editor_state.image_to_midi.set_preview(preview);
        self.right_sidebar.converting = false;
        // 强制切换到 Y 向选择工具，用户用其框选生成区域
        let tool = crate::toolbar::Tool::PointerYSelect;
        self.toolbar.current_tool = tool;
        self.editor.set_tool(tool);
        tracing::info!("图片转 MIDI 转换完成，已强制切换到 Y 向选择工具");
    }
}
