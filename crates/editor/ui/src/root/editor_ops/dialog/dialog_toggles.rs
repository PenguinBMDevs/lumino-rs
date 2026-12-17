//! 对话框打开/关闭状态切换

use crate::root::Root;
use crate::state::root_state::{DialogType, HistoryKind, HistoryStepView};
use lumino_midi_model::multi_port::PortSoundfontMap;
use lumino_note_core::history::OpKind;

impl Root {
    /// 纯开关类对话框的统一入口。
    ///
    /// 只接受 `custom_precision / project_settings / settings / speed_change /
    /// batch_edit / export_progress / memory_monitor / recover_track /
    /// archive_midi_select / save_confirm / autosave_recover / draw_settings / help /
    /// shape_drawer / mixer / history`。
    /// 携带数据的对话框（素材删除 / BPM 上限 / 端口音色库）必须走各自的注入方法，
    /// 否则会得到一个没有数据的空面板。
    pub fn set_dialog_open(&mut self, ty: DialogType, open: bool) {
        if !self.state.apply_dialog_toggle(ty, open) {
            tracing::warn!(
                dialog = ?ty,
                open,
                "set_dialog_open 只接受纯开关类对话框；携带数据的对话框请用注入方法"
            );
            return;
        }
        if !open {
            return;
        }
        // 打开副作用：设置页立刻置设备枚举请求位；找回音轨清空上次选中项。
        match ty {
            DialogType::Settings => {
                self.request_winmm_outputs_scan();
                self.request_midi_devices_scan();
            }
            DialogType::RecoverTrack => {
                self.state.dialogs.recover_track_dialog.selected_index = None
            }
            DialogType::ArchiveMidiSelect => {
                self.state.dialogs.archive_midi_select_dialog.selected_index = None
            }
            _ => {}
        }
    }

    /// 注入素材删除确认对话框的数据并打开（独立 OS 窗口；DRAW-045）
    ///
    /// 素材名是打开时的快照：列表在对话框展示期间刷新也不影响文案。
    pub fn set_material_delete_dialog(&mut self, index: usize, name: String) {
        self.state.dialogs.material_delete_dialog.open(index, name);
        self.state.dialogs.dialog_type = DialogType::MaterialDelete;
    }

    /// 注入自定义 BPM 上限对话框的当前值并打开（独立 OS 窗口；DRAW-045）
    pub fn set_tempo_max_bpm_dialog(&mut self, current_bpm: f64) {
        self.state.dialogs.tempo_max_bpm_dialog.open(current_bpm);
        self.state.dialogs.dialog_type = DialogType::TempoMaxBpm;
    }

    /// 注入端口音色库映射并打开对话框（REND-005，独立 OS 窗口）。
    ///
    /// `document_max_port` 决定展示到第几个端口；已配置但超出当前布局的端口
    /// 仍会展示（由状态层保证），避免“打开再确定”丢配置。
    pub fn set_port_soundfonts_dialog(&mut self, map: &PortSoundfontMap, document_max_port: u8) {
        self.state
            .dialogs
            .port_soundfonts_dialog
            .open(map, document_max_port);
        self.state.dialogs.dialog_type = DialogType::PortSoundfonts;
    }

    /// 注入后端名与端口数并打开「端口音色库未生效」提示窗（REND-005）。
    pub fn set_port_soundfonts_unsupported_dialog(&mut self, backend: String, ports: usize) {
        self.state
            .dialogs
            .port_soundfonts_unsupported_dialog
            .open(backend, ports);
        self.state.dialogs.dialog_type = DialogType::PortSoundfontsUnsupported;
    }

    /// 用编辑器历史快照刷新历史面板；返回是否有变化。
    pub fn set_history_view(
        &mut self,
        steps: Vec<crate::state::root_state::HistoryStepView>,
        current: usize,
    ) -> bool {
        self.state.dialogs.history_dialog.replace(steps, current)
    }

    /// 历史窗口打开期间先提交待落盘的批量移动/复制，再读取历史。
    pub fn flush_history_pending(&mut self) {
        self.editor.flush_pending_history();
    }

    /// 读取主编辑器历史视图，投影为 UI 中性类型。
    ///
    /// 返回 `(steps, current)`；当前游标 0 表示初始状态。
    pub fn history_view(&self) -> (Vec<HistoryStepView>, usize) {
        let view = self.editor.history_view();
        let steps = view
            .steps
            .into_iter()
            .map(|step| HistoryStepView {
                index: step.index,
                kind: history_kind(step.kind),
            })
            .collect();
        (steps, view.current)
    }

    /// 从历史面板跳到指定游标；形状 group / 协作广播由 Editor 统一处理。
    pub fn history_jump_to(&mut self, target: usize) -> bool {
        self.editor.history_jump_to(target)
    }

    /// 注入压缩包多文件选择对话框的条目列表并打开（独立 OS 窗口；MIDI-LOADER-001）
    ///
    /// 条目名直接来自压缩包扫描结果的解码值，顺序即提取匹配顺序；打开时
    /// 默认不选中（确认按钮置灰），用户必须显式点击或按方向键选择后才可加载。
    pub fn set_archive_midi_select_dialog(&mut self, entries: Vec<String>) {
        self.state.dialogs.archive_midi_select_dialog.open(entries);
        self.state.dialogs.dialog_type = DialogType::ArchiveMidiSelect;
    }

    /// 设置找回删除音轨对话框的条目列表（由 Runner 扫描缓存目录后填充）
    pub fn set_recover_track_dialog_entries(
        &mut self,
        entries: Vec<crate::state::root_state::RecoverTrackEntry>,
    ) {
        self.state.dialogs.recover_track_dialog.entries = entries;
        // 默认选中第一个条目（如果有）
        self.state.dialogs.recover_track_dialog.selected_index =
            if self.state.dialogs.recover_track_dialog.entries.is_empty() {
                None
            } else {
                Some(0)
            };
    }
}

/// 编辑历史操作类型 → UI 中性类型。
///
/// 历史面板只关心「哪一步、什么操作」，不引用编辑器内部枚举。
pub(super) fn history_kind(kind: OpKind) -> HistoryKind {
    match kind {
        OpKind::NoteCreate => HistoryKind::NoteCreate,
        OpKind::NoteMove => HistoryKind::NoteMove,
        OpKind::NoteDelete => HistoryKind::NoteDelete,
        OpKind::NoteTransform => HistoryKind::NoteTransform,
        OpKind::VelocityEdit => HistoryKind::VelocityEdit,
        OpKind::AutomationEdit => HistoryKind::AutomationEdit,
        OpKind::Recording => HistoryKind::Recording,
        OpKind::ShapeEdit => HistoryKind::ShapeEdit,
        OpKind::Other | OpKind::ChainMarker => HistoryKind::Other,
    }
}
