//! Host 混音台窗口相关方法。
//!
//! 混音台是独立对话框窗口（`DialogType::Mixer`）：
//! - 主窗口 Host：提供开关镜像与每帧轨道快照；
//! - 对话框 Host：接收快照、回传动作。

use lumino_ui_egui::mixer::MixerAction;

use crate::host::Host;

impl Host {
    /// 把对话框动作回放到主窗口（映射为 `SidebarEvent` 并更新状态）。
    pub fn apply_mixer_dialog_actions(&mut self, actions: Vec<MixerAction>) {
        if actions.is_empty() {
            return;
        }
        for action in actions {
            if let Some(message) = self.root.mixer_action_message(&action) {
                let _ = self.process_message(message);
            }
        }
        self.ui_dirty = true;
        self.window_ctx.window.request_redraw();
    }
}
