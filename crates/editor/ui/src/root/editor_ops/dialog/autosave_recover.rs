//! 自动保存恢复对话框结果处理（DEBT-12）
//!
//! - 恢复：交给 Runner 按「未保存工程」载入候选文件；
//! - 不恢复：交给 Runner 把文件改名保留（`*-declined-*`）。
//!
//! Root 只负责产出结果，不碰文件系统——恢复语义全部在 Runner 的
//! `auto_save/recovery.rs` 里，便于脱离 winit 测试。

use crate::message::AutosaveRecoverAction;
use crate::root::Root;

impl Root {
    /// 打开自动保存恢复对话框（独立对话框窗口；DEBT-12）。
    ///
    /// `path` / `modified_at` 由 Runner 注入——恢复语义与文件系统都在 Runner 侧，
    /// UI 只负责展示与产出用户选择。
    pub fn set_autosave_recover_dialog(&mut self, path: String, modified_at: String) {
        self.set_dialog_open(crate::state::root_state::DialogType::AutosaveRecover, true);
        let state = &mut self.state.dialogs.autosave_recover_dialog;
        state.path = path;
        state.modified_at = modified_at;
    }

    /// 自动保存恢复对话框动作
    pub(crate) fn handle_autosave_recover(&mut self, action: AutosaveRecoverAction) {
        self.state.dialog_result = Some(crate::host::DialogResult::AutosaveRecover(action));
        self.state.dialogs.autosave_recover_dialog.is_open = false;
    }
}
