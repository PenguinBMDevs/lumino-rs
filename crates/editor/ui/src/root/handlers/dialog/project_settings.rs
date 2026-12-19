//! 工程设置对话框处理器

use crate::host::DialogResult;
use crate::message::{Message, ProjectSettingsAction};
use crate::root::Root;

use super::DialogHandler;

impl DialogHandler {
    pub(super) fn handle_project_settings(
        &self,
        root: &mut Root,
        action: ProjectSettingsAction,
    ) -> Option<Message> {
        match action {
            ProjectSettingsAction::OpenDialog => {
                root.state.dialogs.project_settings_dialog.is_open = true;
            }
            ProjectSettingsAction::CloseDialog => {
                root.state.dialogs.project_settings_dialog.is_open = false;
                root.state.dialog_result = Some(DialogResult::Cancel);
            }
            ProjectSettingsAction::Confirm => {
                self.handle_confirm_project_settings(root);
            }
            ProjectSettingsAction::TitleChanged(value) => {
                root.state.dialogs.project_settings_dialog.title = value;
            }
            ProjectSettingsAction::TempoChanged(value) => {
                // 只允许数字和小数点
                if value.chars().all(|c| c.is_ascii_digit() || c == '.') {
                    root.state.dialogs.project_settings_dialog.tempo = value;
                }
            }
            ProjectSettingsAction::CopyrightChanged(value) => {
                root.state.dialogs.project_settings_dialog.copyright = value;
            }
            ProjectSettingsAction::AuthorChanged(value) => {
                root.state.dialogs.project_settings_dialog.author = value;
            }
            ProjectSettingsAction::TimeSignatureNumeratorChanged(value) => {
                if value.chars().all(|c| c.is_ascii_digit()) {
                    root.state
                        .dialogs
                        .project_settings_dialog
                        .time_signature_numerator = value;
                }
            }
            ProjectSettingsAction::TimeSignatureDenominatorChanged(value) => {
                if value.chars().all(|c| c.is_ascii_digit()) {
                    root.state
                        .dialogs
                        .project_settings_dialog
                        .time_signature_denominator = value;
                }
            }
            ProjectSettingsAction::Use10Changed(value) => {
                // 独立窗口只有自己的 Root：这里只更新对话框状态，
                // 真正写入生成侧在「确定」后的 ApplyProjectSettings 链路。
                root.state.dialogs.project_settings_dialog.use10 = value;
            }
            ProjectSettingsAction::OpenPortSoundfonts => {
                tracing::info!("Root: 请求打开端口音色库对话框");
                crate::event::emit(crate::event::Event::Window(
                    crate::event::window::Event::open_port_soundfonts_dialog(),
                ));
            }
        }
        None
    }

    fn handle_confirm_project_settings(&self, root: &mut Root) {
        let dialog = &root.state.dialogs.project_settings_dialog;

        // 验证 BPM 值
        if let Some(tempo) = dialog.parse_tempo() {
            let title = dialog.title.clone();
            let copyright = dialog.copyright.clone();
            let author = dialog.author.clone();

            // 验证拍号
            let Some((numerator, denominator)) = dialog.parse_time_signature() else {
                tracing::warn!(
                    "工程设置: 拍号无效: {}/{}",
                    dialog.time_signature_numerator,
                    dialog.time_signature_denominator
                );
                return;
            };

            // 设置对话框结果（触发窗口关闭 + 主窗口处理）
            root.state.dialog_result = Some(DialogResult::ProjectSettings {
                title,
                tempo,
                copyright,
                author,
                time_signatures: vec![(0, numerator, denominator)],
                use10: dialog.use10,
            });
            root.state.dialogs.project_settings_dialog.is_open = false;
        } else {
            tracing::warn!("工程设置: BPM 值无效: {}", dialog.tempo);
        }
    }
}
