//! 设置对话框处理器

use crate::host::DialogResult;
use crate::message::{Message, SettingsDialogAction};
use crate::root::Root;

use super::DialogHandler;

impl DialogHandler {
    pub(super) fn handle_settings_dialog(
        &self,
        root: &mut Root,
        action: SettingsDialogAction,
    ) -> Option<Message> {
        match action {
            SettingsDialogAction::OpenDialog => {
                root.state.dialogs.dialog_type = crate::state::root_state::DialogType::Settings;
                // 打开设置面板时请求播表（输出设备）枚举：后端守卫与在途去重
                // 均在 `request_winmm_outputs_scan` 内部处理，扫描由 Runner 后台执行。
                root.request_winmm_outputs_scan();
            }
            SettingsDialogAction::CloseDialog => {
                // 返回设置结果，将设置同步到主窗口
                root.state.dialog_result = Some(DialogResult::Settings {
                    settings: Box::new(root.settings.clone()),
                    theme: root.window.theme.to_string(),
                });
            }
        }
        None
    }
}
