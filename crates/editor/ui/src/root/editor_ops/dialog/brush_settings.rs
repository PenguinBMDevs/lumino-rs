//! 画刷「绘制行为」对话框的本地草稿与音轨候选
//!
//! 对话框是独立 `Root`：配置草稿与可选音轨由 Runner 注入，确认后回传主窗口。

use lumino_core::BrushConfig;

use crate::root::Root;

impl Root {
    /// 应用画刷「绘制行为」配置到主窗口（对话框 Save 后由 runner 调用）
    pub fn apply_brush_settings(&mut self, config: BrushConfig) {
        self.toolbar.brush = config.clone();
        self.editor.brush = config;
    }

    /// 种入画刷「绘制行为」对话框本地草稿（Runner 在对话框 UI 就绪后注入）
    pub fn set_brush_settings_draft(&mut self, config: BrushConfig) {
        self.state.brush_settings_draft = config;
    }

    /// 收集可选音轨列表（仅普通音轨，排除指挥轨），供画刷「绘制行为」对话框使用
    ///
    /// 返回 `(track_id, name)` 列表，顺序与侧边栏一致。
    pub fn normal_track_choices(&self) -> Vec<(usize, String)> {
        self.sidebar
            .tracks
            .iter()
            .filter(|t| !t.is_conductor)
            .map(|t| (t.id, t.name.clone()))
            .collect()
    }

    /// 种入画刷「绘制行为」对话框可选音轨列表（仅普通音轨，排除指挥轨）
    pub fn set_brush_settings_tracks(&mut self, tracks: Vec<(usize, String)>) {
        self.state.brush_settings_tracks = tracks;
    }
}
