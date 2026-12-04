//! 编辑器操作 - 对话框管理
//!
//! 该模块已按职责拆分为以下子模块：
//! - `dialog_toggles`: 对话框打开/关闭状态切换
//! - `settings`: 设置面板配置同步
//! - `project_settings`: 工程设置对话框数据管理
//! - `export`: 导出对话框和加载确认对话框管理
//! - `operations`: 音符变速、批量编辑和自定义精度操作
//! - `brush_settings`: 画刷「绘制行为」对话框的本地草稿与音轨候选
//! - `shape_drawer`: 形状抽屉的本地状态与插入工程
//! - `video_export`: 视频导出对话框的进度/预览/完成/失败

use crate::root::Root;

pub mod autosave_recover;
pub mod brush_settings;
pub mod dialog_toggles;
pub mod export;
pub mod operations;
pub mod project_settings;
pub mod save_confirm;
pub mod settings;
pub mod shape_drawer;
pub mod video_export;

pub use project_settings::{ProjectSettingsDialogData, ProjectSettingsSnapshot};

impl Root {
    /// 设置菜单打开状态（菜单打开时不渲染预览音符）
    pub fn set_menu_open(&mut self, open: bool) {
        self.state.is_menu_open = open;
    }

    /// 获取当前是否应该渲染预览音符
    pub fn should_render_preview_note(&self) -> bool {
        !self.state.is_menu_open && !self.is_progress_window
    }

    /// 更新编辑器鼠标位置
    pub fn update_editor_cursor(&mut self, position: Option<lumino_ui_core::geom::Point>) {
        self.editor
            .editor_state
            .canvas
            .update_cursor_position(position.map(|p| (p.x, p.y)));
    }

    /// 更新编辑器 Canvas 偏移量
    pub fn set_editor_canvas_offset(&mut self, offset: lumino_ui_core::geom::Point) {
        self.editor
            .editor_state
            .canvas
            .set_offset(offset.x, offset.y);
    }

    /// 获取并清空对话框结果
    pub fn take_dialog_result(&mut self) -> Option<crate::host::DialogResult> {
        self.state.dialog_result.take()
    }

    /// 取走「退回抽屉」的回填数据（DEBT-14，由 Runner 每帧调用）
    pub fn take_shape_drawer_return(&mut self) -> Option<lumino_core::shape::DrawerInsert> {
        self.state.shape_drawer_return.take()
    }
}

#[cfg(test)]
mod tests;
