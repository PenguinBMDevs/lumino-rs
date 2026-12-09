//! 导出对话框和加载确认对话框管理

use lumino_core::{tr, trf};

use crate::root::Root;

impl Root {
    /// 设置加载确认对话框（使用文件路径和大小）
    pub fn set_load_confirm_dialog(&mut self, file_path: &str, size_mb: f64) {
        let file_name = std::path::Path::new(file_path)
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| file_path.to_string());
        self.state.dialogs.load_confirm_dialog = crate::state::root_state::LoadConfirmDialogState {
            is_open: true,
            file_name,
            file_path: file_path.to_string(),
            size_mb,
        };
        self.state.dialogs.dialog_type = crate::state::root_state::DialogType::LoadConfirm;
    }

    /// 更新导出进度（重定向到音频导出面板内嵌进度条）
    pub fn update_export_progress(&mut self, message: String, progress: f64) {
        self.state.dialogs.audio_export_dialog.render_message = message;
        self.state.dialogs.audio_export_dialog.render_progress = progress;
        if progress >= 1.0 {
            self.state.dialogs.audio_export_dialog.is_rendering = false;
            self.state.dialogs.audio_export_dialog.render_completed = true;
        }
    }

    /// 标记导出渲染完成
    pub fn set_export_render_completed(&mut self) {
        self.state.dialogs.audio_export_dialog.is_rendering = false;
        self.state.dialogs.audio_export_dialog.is_paused = false;
        self.state.dialogs.audio_export_dialog.render_completed = true;
        self.state.dialogs.audio_export_dialog.render_progress = 1.0;
        self.state.dialogs.audio_export_dialog.render_message = tr!("导出完成").to_string();
    }

    /// 标记导出渲染失败
    pub fn set_export_render_failed(&mut self, error: String) {
        self.state.dialogs.audio_export_dialog.is_rendering = false;
        self.state.dialogs.audio_export_dialog.is_paused = false;
        // “已中止”为预期操作，不加“导出失败”前缀
        if error == "已中止" {
            self.state.dialogs.audio_export_dialog.render_error = Some(error.clone());
            self.state.dialogs.audio_export_dialog.render_message = tr!("已中止").to_string();
        } else {
            self.state.dialogs.audio_export_dialog.render_error = Some(error.clone());
            self.state.dialogs.audio_export_dialog.render_message =
                trf!("导出失败: {error}", error = error);
        }
    }
}
