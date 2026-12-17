pub mod about_egg;
pub mod archive_midi_select_state;
pub mod audio_export_state;
pub mod autosave_recover_state;
pub mod batch_edit_state;
pub mod collaboration_state;
pub mod custom_precision_state;
pub mod echo_cave;
pub mod export_progress_state;
pub mod fill_division_state;
/// GPU 兼容性检测 UI 状态（定义已迁到 `lumino-message`）
pub use lumino_message::gpu_compat_state;
pub mod history_state;
pub mod load_confirm_state;
pub mod material_delete_state;
pub mod memory_monitor_state;
pub mod project_settings_state;
pub mod recover_track_state;
pub mod save_confirm_state;
pub mod speed_change_state;
pub mod tempo_max_bpm_state;
pub mod toggle_animation;
pub mod video_clip_state;
pub mod video_export_state;

pub use about_egg::AboutEggState;
pub use archive_midi_select_state::ArchiveMidiSelectDialogState;
pub use audio_export_state::AudioExportDialogState;
pub use autosave_recover_state::AutosaveRecoverDialogState;
pub use batch_edit_state::BatchEditDialogState;
pub use collaboration_state::{CollaborationDialogState, CollaborationViewState};
pub use custom_precision_state::CustomPrecisionDialogState;
pub use echo_cave::EchoCaveState;
pub use export_progress_state::ExportProgressDialogState;
pub use fill_division_state::FillDivisionDialogState;
pub use gpu_compat_state::{GpuCheckOutcome, GpuCheckRetryGate, GpuCheckUiResult, GpuCheckUiState};
pub use history_state::{HistoryDialogState, HistoryKind, HistoryStepView};
pub use load_confirm_state::LoadConfirmDialogState;
pub use material_delete_state::MaterialDeleteDialogState;
pub use memory_monitor_state::MemoryMonitorDialogState;
pub use project_settings_state::ProjectSettingsDialogState;
pub use recover_track_state::{RecoverTrackDialogState, RecoverTrackEntry};
pub use save_confirm_state::SaveConfirmDialogState;
pub use speed_change_state::SpeedChangeDialogState;
pub use tempo_max_bpm_state::TempoMaxBpmDialogState;
pub use toggle_animation::ToggleAnimationState;
pub use video_clip_state::{VIDEO_CLIP_MAX_ZOOM, VIDEO_CLIP_MIN_ZOOM, VideoClipState};
pub use video_export_state::{
    COUNTER_DEFAULT_CSV_FORMAT, COUNTER_DEFAULT_TEXT, COUNTER_FULL_TEXT, MIDITRAIL_SPEED_DEFAULT,
    MIDITRAIL_VIEW_MODE_DEFAULT, MIDITRAIL_Z_FAR_DEFAULT, MIDITRAIL_Z_FAR_MAX,
    VideoExportDialogState, VideoExportOverlayState,
};
