//! 压缩包多文件选择：生产状态 → egui 模型，以及动作 → `Message` 映射。
//!
//! 条目名直接镜像 `ArchiveLoadResult::MultipleMidiFiles(Vec<String>)` 的解码结果
//! （DECODE-002），显示与确认后 Runner 的解压参数同源，不在此层改写路径。

use lumino_core::tr;
use lumino_ui_egui::chrome::{
    ArchiveMidiSelectModel, ArchiveMidiSelectRowModel, ArchiveMidiSelectSelection,
};

use crate::Message;

impl crate::root::Root {
    /// 压缩包多文件选择模型：标题 / 提示 / 条目 / 选中项 / 按钮。
    pub(super) fn archive_midi_select_model(&self) -> ArchiveMidiSelectModel {
        let state = &self.state.dialogs.archive_midi_select_dialog;
        let selected_name = state.selected_name();
        ArchiveMidiSelectModel {
            titlebar: !self.settings.synth.use_native_titlebar,
            title: tr!("选择要加载的文件").to_string(),
            hint: tr!("该压缩包中包含多个可加载的文件，请选择要加载的一个：").to_string(),
            entries: state
                .entries
                .iter()
                .enumerate()
                .map(|(index, name)| ArchiveMidiSelectRowModel {
                    index: index + 1,
                    name: name.clone(),
                    selected: state.selected_index == Some(index),
                })
                .collect(),
            empty: tr!("无可加载的文件").to_string(),
            selected: selected_name.map(|name| ArchiveMidiSelectSelection {
                name: name.to_owned(),
            }),
            can_confirm: selected_name.is_some(),
            confirm: tr!("加载").to_string(),
            cancel: tr!("取消").to_string(),
        }
    }

    /// egui 压缩包选择动作 → 生产 `Message`。
    pub(crate) fn archive_midi_select_action_message(
        &self,
        action: &lumino_ui_egui::archive_midi_select::ArchiveMidiSelectAction,
    ) -> Option<Message> {
        use crate::message::ArchiveMidiSelectAction as Prod;
        use lumino_ui_egui::archive_midi_select::ArchiveMidiSelectAction as Action;
        match action {
            Action::SelectionChanged(index) => {
                Some(Message::ArchiveMidiSelect(Prod::SelectionChanged(*index)))
            }
            Action::Confirm { name } => Some(Message::ArchiveMidiSelect(Prod::Confirm {
                name: name.clone(),
            })),
            Action::Cancel => Some(Message::ArchiveMidiSelect(Prod::Cancel)),
        }
    }
}
