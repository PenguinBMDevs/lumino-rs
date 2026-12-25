//! lumino-message — 消息与共享类型定义
//!
//! 本 crate 定义了整个 lumino 应用的消息传递系统和跨模块共享类型。
//! Message 枚举定义在 `types::message` 子模块中，通过 pub use 链重新导出。
//! Message 是泛型的，由上层 crate（lumino-ui）实例化具体的 UI 事件类型。

pub mod archive_midi_select {
    pub use super::dialogs::ArchiveMidiSelectAction;
}
pub mod arrangement_action;
pub mod arrangement_event;
pub mod audio_export;
/// 自动保存恢复对话框动作（DEBT-12）
pub mod autosave_recover {
    pub use super::dialogs::AutosaveRecoverAction;
}
pub mod batch_edit {
    pub use super::dialogs::BatchEditAction;
    pub use super::dialogs::BatchEditField;
}
pub mod brush_settings {
    pub use super::dialogs::BrushSettingsAction;
}
pub mod cloud_action;
pub mod collaboration;
pub mod context_menu;
pub mod dialogs;
pub mod custom_precision {
    pub use super::dialogs::CustomPrecisionAction;
}
/// 「音符画设置」对话框动作
pub mod draw_settings {
    pub use super::dialogs::DrawSettingsAction;
}
/// 事件系统模块
pub mod events;
pub mod fill_division;
/// GPU 兼容性检测 UI 状态（从 `lumino-ui-core` 迁入，保持无 上一代 依赖）
pub mod gpu_compat_state;
pub mod help {
    pub use super::dialogs::HelpAction;
}
pub mod history {
    pub use super::dialogs::HistoryAction;
}
pub mod load_confirm {
    pub use super::dialogs::LoadConfirmAction;
}
pub mod loop_range;
/// 遮罩参数面板动作（DRAW-010）
pub mod mask_panel {
    pub use super::dialogs::MaskPanelAction;
}
/// 素材删除确认对话框动作（DRAW-045，独立窗口）
pub mod material_delete {
    pub use super::dialogs::MaterialDeleteDialogAction;
}
pub mod port_soundfonts;
pub mod project_settings {
    pub use super::dialogs::ProjectSettingsAction;
}
pub mod recover_track {
    pub use super::dialogs::RecoverTrackAction;
}
pub mod right_sidebar;
pub mod save_confirm {
    pub use super::dialogs::SaveConfirmAction;
}
pub mod settings_dialog {
    pub use super::dialogs::SettingsDialogAction;
}
/// 设置面板事件（仅枚举，从 `lumino-ui-core` 迁入，保持无 上一代 依赖）
pub mod settings_event;
/// 形状抽屉库/变换/插入动作
pub mod shape_drawer;
pub mod speed_change {
    pub use super::dialogs::SpeedChangeAction;
}
/// 自定义 Tempo BPM 上限对话框动作（DRAW-045，独立窗口）
pub mod tempo_max_bpm {
    pub use super::dialogs::TempoMaxBpmDialogAction;
}
pub mod types;
pub mod velocity;
pub mod video_clip;
pub mod video_export;

pub use archive_midi_select::ArchiveMidiSelectAction;
pub use audio_export::AudioExportAction;
pub use autosave_recover::AutosaveRecoverAction;
pub use batch_edit::{BatchEditAction, BatchEditField};
pub use brush_settings::BrushSettingsAction;
pub use cloud_action::{CloudAction, CloudProtocolUi};
pub use collaboration::CollaborationAction;
pub use context_menu::{
    ContextMenuAvailability, ContextMenuTarget, MaterialContextMenuItem, PanelContextMenuItem,
    PianoRollContextMenuAction, PianoRollContextMenuItem, TrackContextMenuItem,
};
pub use custom_precision::CustomPrecisionAction;
pub use draw_settings::DrawSettingsAction;
pub use fill_division::FillDivisionAction;
pub use help::HelpAction;
pub use history::HistoryAction;
pub use load_confirm::LoadConfirmAction;
pub use loop_range::LoopRangeAction;
pub use mask_panel::MaskPanelAction;
pub use material_delete::MaterialDeleteDialogAction;
pub use port_soundfonts::{PortSoundfontsAction, PortSoundfontsUnsupportedAction};
pub use project_settings::ProjectSettingsAction;
pub use recover_track::RecoverTrackAction;
pub use right_sidebar::{
    EventListContextMenuRow, EventListDetailField, EventListFilterField, EventListInsertPosition,
    EventListNoteTarget, EventListRowAnchor, EventListRowKind, EventListRowTarget,
    EventListScopeTarget, I2mConfigField, I2mSelectField, RightSidebarAction,
};
pub use save_confirm::SaveConfirmAction;
pub use settings_dialog::SettingsDialogAction;
pub use shape_drawer::ShapeDrawerAction;
pub use speed_change::SpeedChangeAction;
pub use tempo_max_bpm::TempoMaxBpmDialogAction;
pub use types::*;
pub use velocity::VelocityAction;
pub use video_clip::VideoClipAction;
pub use video_export::VideoExportAction;

pub use lumino_core::{AudioAction, DotType, NotePrecision, Tool};
