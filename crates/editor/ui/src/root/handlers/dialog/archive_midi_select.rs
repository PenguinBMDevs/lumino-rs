//! 压缩包多文件选择对话框处理器（MIDI-LOADER-001）
//!
//! 对话框只负责在压缩包扫描出的条目列表中单选一个；实际解压与加载由 Runner
//! 在收到 `DialogResult::ArchiveMidiSelect` 后执行。
//!
//! - 确认：校验所选条目属于当前列表后写入 `DialogResult`（携带完整条目名）并关闭；
//! - 取消：写入 `DialogResult::Cancel` 并关闭（Runner 据此丢弃挂起请求，不解压）；
//! - 选中：仅更新本地选中下标，越界下标只告警不改变状态。

use crate::host::DialogResult;
use crate::message::{ArchiveMidiSelectAction, Message};
use crate::root::Root;
use crate::state::root_state::DialogType;

use super::DialogHandler;

impl DialogHandler {
    pub(super) fn handle_archive_midi_select(
        &self,
        root: &mut Root,
        action: ArchiveMidiSelectAction,
    ) -> Option<Message> {
        match action {
            ArchiveMidiSelectAction::SelectionChanged(index) => {
                let state = &mut root.state.dialogs.archive_midi_select_dialog;
                if !state.select(index) {
                    tracing::warn!(
                        "ArchiveMidiSelect: 选中索引越界 index={} len={}",
                        index,
                        state.entries.len()
                    );
                }
            }
            ArchiveMidiSelectAction::Confirm { name } => {
                let state = &root.state.dialogs.archive_midi_select_dialog;
                if !state.entries.iter().any(|entry| entry == &name) {
                    tracing::warn!("ArchiveMidiSelect: 确认的条目不在当前列表：{name}");
                    return None;
                }
                tracing::info!("ArchiveMidiSelect: 用户确认加载条目 {name}");
                root.state.dialog_result = Some(DialogResult::ArchiveMidiSelect { name });
                root.set_dialog_open(DialogType::ArchiveMidiSelect, false);
            }
            ArchiveMidiSelectAction::Cancel => {
                tracing::debug!("ArchiveMidiSelect: 用户取消选择");
                root.state.dialog_result = Some(DialogResult::Cancel);
                root.set_dialog_open(DialogType::ArchiveMidiSelect, false);
            }
        }
        None
    }
}
