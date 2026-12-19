//! 对话框状态集合与开关行为（T-30b 有界切片）。
//!
//! `RootState` 只保留 `dialogs` 一个字段；20 个对话框状态与「当前对话框类型」
//! 集中在这里，开关语义 `apply_dialog_toggle` 也由本类型负责，避免状态与行为
//! 分居两处。字段名保持原样，调用方统一走 `state.dialogs.<field>`。

use super::{
    ArchiveMidiSelectDialogState, AudioExportDialogState, AutosaveRecoverDialogState,
    BatchEditDialogState, CollaborationDialogState, CustomPrecisionDialogState, DialogType,
    ExportProgressDialogState, FillDivisionDialogState, HelpDialogState, HistoryDialogState,
    LoadConfirmDialogState, MaterialDeleteDialogState, MemoryMonitorDialogState,
    PortSoundfontsDialogState, PortSoundfontsUnsupportedDialogState, ProjectSettingsDialogState,
    RecoverTrackDialogState, SaveConfirmDialogState, SpeedChangeDialogState,
    TempoMaxBpmDialogState, VideoExportDialogState,
};

/// Root 的全部对话框状态。
pub struct RootDialogs {
    /// 当前打开的对话框类型（唯一来源；`None` = 无对话框）。
    pub dialog_type: DialogType,
    /// 自定义精度对话框状态
    pub custom_precision_dialog: CustomPrecisionDialogState,
    /// 颜料桶「分音符填充」对话框状态（主窗口覆盖层）
    pub fill_division_dialog: FillDivisionDialogState,
    /// 加载确认对话框状态
    pub load_confirm_dialog: LoadConfirmDialogState,
    /// 协作对话框状态
    pub collaboration_dialog: CollaborationDialogState,
    /// 工程设置对话框状态
    pub project_settings_dialog: ProjectSettingsDialogState,
    /// 端口音色库对话框状态（REND-005，独立窗口）
    pub port_soundfonts_dialog: PortSoundfontsDialogState,
    /// 「端口音色库未生效」提示窗状态（REND-005，独立窗口）
    pub port_soundfonts_unsupported_dialog: PortSoundfontsUnsupportedDialogState,
    /// 音频导出对话框状态
    pub audio_export_dialog: AudioExportDialogState,
    /// 视频导出对话框状态
    pub video_export_dialog: VideoExportDialogState,
    /// 音频导出进度对话框状态
    pub export_progress_dialog: ExportProgressDialogState,
    /// 音符变速对话框状态
    pub speed_change_dialog: SpeedChangeDialogState,
    /// 素材删除确认对话框状态（DRAW-045，独立窗口）
    pub material_delete_dialog: MaterialDeleteDialogState,
    /// 自定义 Tempo BPM 上限对话框状态（DRAW-045，独立窗口）
    pub tempo_max_bpm_dialog: TempoMaxBpmDialogState,
    /// 批量编辑对话框状态
    pub batch_edit_dialog: BatchEditDialogState,
    /// 内存监控对话框状态
    pub memory_monitor_dialog: MemoryMonitorDialogState,
    /// 找回删除音轨对话框状态
    pub recover_track_dialog: RecoverTrackDialogState,
    /// 压缩包多文件选择对话框状态（MIDI-LOADER-001，独立窗口）
    pub archive_midi_select_dialog: ArchiveMidiSelectDialogState,
    /// 保存确认对话框状态
    pub save_confirm_dialog: SaveConfirmDialogState,
    /// 自动保存恢复对话框状态（DEBT-12）
    pub autosave_recover_dialog: AutosaveRecoverDialogState,
    /// Help 窗口本地状态（搜索词 / 当前选中项；DRAW-038）
    pub help_dialog: HelpDialogState,
    /// 撤销历史面板状态（DRAW-035）
    pub history_dialog: HistoryDialogState,
}

impl Default for RootDialogs {
    fn default() -> Self {
        Self {
            dialog_type: DialogType::None,
            custom_precision_dialog: CustomPrecisionDialogState::new(),
            fill_division_dialog: FillDivisionDialogState::new(),
            load_confirm_dialog: LoadConfirmDialogState::default(),
            collaboration_dialog: CollaborationDialogState::new(),
            project_settings_dialog: ProjectSettingsDialogState::new(),
            port_soundfonts_dialog: PortSoundfontsDialogState::new(),
            port_soundfonts_unsupported_dialog: PortSoundfontsUnsupportedDialogState::default(),
            audio_export_dialog: AudioExportDialogState::new(),
            video_export_dialog: VideoExportDialogState::new(),
            export_progress_dialog: ExportProgressDialogState::new(),
            speed_change_dialog: SpeedChangeDialogState::new(),
            material_delete_dialog: MaterialDeleteDialogState::new(),
            tempo_max_bpm_dialog: TempoMaxBpmDialogState::new(),
            batch_edit_dialog: BatchEditDialogState::new(),
            memory_monitor_dialog: MemoryMonitorDialogState::new(),
            recover_track_dialog: RecoverTrackDialogState::default(),
            archive_midi_select_dialog: ArchiveMidiSelectDialogState::default(),
            save_confirm_dialog: SaveConfirmDialogState::default(),
            autosave_recover_dialog: AutosaveRecoverDialogState::default(),
            help_dialog: HelpDialogState::default(),
            history_dialog: HistoryDialogState::default(),
        }
    }
}

impl RootDialogs {
    /// 纯开关类对话框：按类型切换 `is_open` 位并同步 `dialog_type`。
    ///
    /// 返回 `false` 表示 `ty` 不是纯开关类型（携带数据的对话框由各自的
    /// 注入方法打开），调用方不得继续执行打开副作用。
    ///
    /// 关闭语义：`is_open` 总是清零，但 `dialog_type` **只在当前就是 `ty` 时**
    /// 才归零——避免关闭 A 时抹掉刚打开的 B。
    pub(crate) fn apply_dialog_toggle(&mut self, ty: DialogType, open: bool) -> bool {
        let toggleable = match ty {
            DialogType::CustomPrecision => {
                self.custom_precision_dialog.is_open = open;
                true
            }
            DialogType::ProjectSettings => {
                self.project_settings_dialog.is_open = open;
                true
            }
            // 设置面板无独立 `is_open` 位：`dialog_type` 本身就是开/关来源
            DialogType::Settings => true,
            DialogType::SpeedChange => {
                self.speed_change_dialog.is_open = open;
                true
            }
            DialogType::BatchEdit => {
                self.batch_edit_dialog.is_open = open;
                true
            }
            DialogType::ExportProgress => {
                self.export_progress_dialog.is_open = open;
                true
            }
            DialogType::MemoryMonitor => {
                self.memory_monitor_dialog.is_open = open;
                true
            }
            DialogType::RecoverTrack => {
                self.recover_track_dialog.is_open = open;
                true
            }
            DialogType::ArchiveMidiSelect => {
                self.archive_midi_select_dialog.is_open = open;
                true
            }
            DialogType::SaveConfirm => {
                self.save_confirm_dialog.is_open = open;
                true
            }
            DialogType::AutosaveRecover => {
                self.autosave_recover_dialog.is_open = open;
                true
            }
            // 以下类型无独立状态位，`dialog_type` 是唯一来源
            DialogType::DrawSettings
            | DialogType::Help
            | DialogType::ShapeDrawer
            | DialogType::Mixer
            | DialogType::History => true,
            _ => false,
        };
        if !toggleable {
            return false;
        }
        if open {
            self.dialog_type = ty;
        } else if self.dialog_type == ty {
            self.dialog_type = DialogType::None;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 关闭 A 时不得抹掉刚打开的 B；`is_open` 位与 `dialog_type` 必须同源。
    #[test]
    fn test_apply_dialog_toggle_close_keeps_other_dialog() {
        let mut dialogs = RootDialogs::default();
        assert!(dialogs.apply_dialog_toggle(DialogType::SpeedChange, true));
        assert!(dialogs.speed_change_dialog.is_open);
        assert_eq!(dialogs.dialog_type, DialogType::SpeedChange);

        // 打开 B 后关闭 A：A 的状态位清零，但 dialog_type 属于 B
        assert!(dialogs.apply_dialog_toggle(DialogType::Help, true));
        assert!(dialogs.apply_dialog_toggle(DialogType::SpeedChange, false));
        assert!(!dialogs.speed_change_dialog.is_open);
        assert_eq!(
            dialogs.dialog_type,
            DialogType::Help,
            "关闭 A 不得把 B 的 dialog_type 抹成 None"
        );

        // 关闭当前类型才归零
        assert!(dialogs.apply_dialog_toggle(DialogType::Help, false));
        assert_eq!(dialogs.dialog_type, DialogType::None);
    }

    /// 携带数据的对话框必须走注入方法，统一入口要拒绝。
    #[test]
    fn test_apply_dialog_toggle_rejects_data_carried_dialogs() {
        let mut dialogs = RootDialogs::default();
        assert!(!dialogs.apply_dialog_toggle(DialogType::MaterialDelete, true));
        assert!(!dialogs.apply_dialog_toggle(DialogType::TempoMaxBpm, true));
        assert!(!dialogs.apply_dialog_toggle(DialogType::PortSoundfonts, true));
        assert_eq!(dialogs.dialog_type, DialogType::None, "被拒绝时不得切类型");
    }
}
