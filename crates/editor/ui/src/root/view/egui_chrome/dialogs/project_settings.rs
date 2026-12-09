//! 工程设置对话框：生产状态 → egui 模型，以及动作 → `Message` 映射。
//!
//! 单独成文件把 `dialogs.rs` 保持在 600 行以内。

use lumino_core::i18n::main_translations;
use lumino_core::{tr, trf};
use lumino_ui_egui::chrome::{ProjectNoteCountModel, ProjectSettingsModel};

use crate::Message;
use crate::root::Root;

impl Root {
    /// 工程设置对话框模型（系统原生标题栏 / 自制标题栏，整窗内容）。
    pub(super) fn project_settings_model(&self) -> ProjectSettingsModel {
        let translations = main_translations(self.settings.display.language);
        let dialog = &self.state.dialogs.project_settings_dialog;
        let configured_ports = self.port_soundfonts().len();
        ProjectSettingsModel {
            titlebar: !self.settings.synth.use_native_titlebar,
            title: translations.project_title.to_owned(),
            name_label: translations.project_name_label.to_owned(),
            name: dialog.title.clone(),
            name_hint: translations.project_name_placeholder.to_owned(),
            bpm_label: translations.project_bpm_label.to_owned(),
            bpm: dialog.tempo.clone(),
            copyright_label: translations.project_copyright_label.to_owned(),
            copyright: dialog.copyright.clone(),
            copyright_hint: translations.project_copyright_placeholder.to_owned(),
            author_label: translations.project_author_label.to_owned(),
            author: dialog.author.clone(),
            author_hint: translations.project_author_placeholder.to_owned(),
            time_signature_label: tr!("拍号").to_string(),
            numerator: dialog.time_signature_numerator.clone(),
            denominator: dialog.time_signature_denominator.clone(),
            use10: dialog.use10,
            use10_label: tr!("启用通道 10").to_string(),
            use10_hint: tr!("区域色号上限 16").to_string(),
            created_label: translations.project_created_label.to_owned(),
            created: if dialog.created_display.is_empty() {
                translations.project_unknown.to_owned()
            } else {
                dialog.created_display.clone()
            },
            editing_time_label: translations.project_editing_time_label.to_owned(),
            editing_time: dialog.format_editing_time(),
            note_count: (dialog.note_count_display
                == lumino_core::storage::config::NoteCountDisplay::ProjectSettings)
                .then(|| ProjectNoteCountModel {
                    label: translations.note_count_label.to_owned(),
                    value: lumino_core::i18n::format_thousands(dialog.note_count as u64),
                }),
            port_soundfonts_label: tr!("端口音色库").to_string(),
            port_soundfonts_summary: if configured_ports == 0 {
                tr!("全部使用全局音色库").to_string()
            } else {
                trf!("已配置 {n} 个端口", n = configured_ports)
            },
            port_soundfonts_button: tr!("编辑…").to_string(),
            ok: translations.project_ok.to_owned(),
            cancel: translations.project_cancel.to_owned(),
        }
    }

    /// egui 工程设置动作 → 生产 `Message`。
    pub(crate) fn project_settings_action_message(
        &self,
        action: &lumino_ui_egui::project_settings::ProjectSettingsAction,
    ) -> Option<Message> {
        use crate::message::ProjectSettingsAction as Prod;
        use lumino_ui_egui::project_settings::ProjectSettingsAction as Action;
        Some(match action {
            Action::NameChanged(value) => {
                Message::ProjectSettings(Prod::TitleChanged(value.clone()))
            }
            Action::TempoChanged(value) => {
                Message::ProjectSettings(Prod::TempoChanged(value.clone()))
            }
            Action::CopyrightChanged(value) => {
                Message::ProjectSettings(Prod::CopyrightChanged(value.clone()))
            }
            Action::AuthorChanged(value) => {
                Message::ProjectSettings(Prod::AuthorChanged(value.clone()))
            }
            Action::NumeratorChanged(value) => {
                Message::ProjectSettings(Prod::TimeSignatureNumeratorChanged(value.clone()))
            }
            Action::DenominatorChanged(value) => {
                Message::ProjectSettings(Prod::TimeSignatureDenominatorChanged(value.clone()))
            }
            Action::Use10Changed(value) => Message::ProjectSettings(Prod::Use10Changed(*value)),
            Action::OpenPortSoundfonts => Message::ProjectSettings(Prod::OpenPortSoundfonts),
            Action::Confirm => Message::ProjectSettings(Prod::Confirm),
            Action::Cancel => Message::ProjectSettings(Prod::CloseDialog),
        })
    }
}
