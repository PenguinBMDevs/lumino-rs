//! 对话框管理处理器 — 路由分发

mod archive_midi_select;
mod audio_export;
mod autosave_recover;
mod batch_edit;
mod brush_settings;
mod custom_precision;
mod draw_settings;
mod fill_division;
mod history;
mod load_confirm;
mod material_delete;
mod port_soundfonts;
mod port_soundfonts_unsupported;
mod project_settings;
mod recover_track;
mod save_confirm;
mod settings;
mod speed_change;
mod tempo_max_bpm;
mod video_export;

use crate::message::Message;
use crate::root::Root;
use crate::root::handlers::MessageHandler;

/// 对话框消息处理器
pub struct DialogHandler;

impl DialogHandler {
    /// 创建一个对话框消息处理器
    pub fn new() -> Self {
        Self
    }
}

impl Default for DialogHandler {
    fn default() -> Self {
        Self::new()
    }
}

impl MessageHandler for DialogHandler {
    fn handle(&mut self, root: &mut Root, msg: Message) -> Option<Message> {
        match msg {
            Message::CustomPrecision(action) => self.handle_custom_precision(root, action),
            Message::LoadConfirm(action) => self.handle_load_confirm(root, action),
            Message::ProjectSettings(action) => self.handle_project_settings(root, action),
            Message::PortSoundfonts(action) => self.handle_port_soundfonts(root, action),
            Message::PortSoundfontsUnsupported(action) => {
                self.handle_port_soundfonts_unsupported(root, action)
            }
            Message::SettingsDialog(action) => self.handle_settings_dialog(root, action),
            Message::AudioExport(action) => self.handle_audio_export(root, action),
            Message::VideoExport(action) => self.handle_video_export(root, action),
            Message::SpeedChange(action) => self.handle_speed_change(root, action),
            Message::MaterialDelete(action) => self.handle_material_delete(root, action),
            Message::TempoMaxBpm(action) => self.handle_tempo_max_bpm(root, action),
            Message::BatchEdit(action) => self.handle_batch_edit(root, action),
            Message::RecoverTrack(action) => self.handle_recover_track(root, action),
            Message::ArchiveMidiSelect(action) => self.handle_archive_midi_select(root, action),
            Message::SaveConfirm(action) => self.handle_save_confirm(root, action),
            Message::AutosaveRecover(action) => self.handle_autosave_recover(root, action),
            Message::BrushSettings(action) => self.handle_brush_settings(root, action),
            Message::DrawSettings(action) => self.handle_draw_settings(root, action),
            Message::FillDivision(action) => self.handle_fill_division(root, action),
            Message::History(action) => {
                root.handle_history_action(action);
                None
            }
            other => Some(other),
        }
    }
}
