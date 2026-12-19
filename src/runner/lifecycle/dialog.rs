//! 对话框事件处理模块

mod mixer;

use winit::event::WindowEvent;
use winit::event_loop::ActiveEventLoop;
use winit::window::WindowId;

use lumino_ui::message::SaveConfirmAction;
use lumino_ui::state::root_state::DialogType;

use crate::runner::dialog_manager::DialogResult;
use crate::runner::inner::RunnerInner;

impl RunnerInner {
    /// 取指定类型对话框的 UI：优先主窗口内嵌层，其次独立窗口。
    ///
    /// Android 无多窗口时所有对话框都在内嵌层；桌面仍走独立窗口。
    pub(crate) fn dialog_ui_mut(
        &mut self,
        dialog_type: DialogType,
    ) -> Option<&mut lumino_ui::Host> {
        if self
            .window_state
            .window
            .ui()
            .has_embedded_dialog(dialog_type)
        {
            return self
                .window_state
                .window
                .ui_mut()
                .embedded_dialog_ui_mut(dialog_type);
        }
        let id = self
            .window_state
            .dialog_manager
            .first_dialog_id_of_type(dialog_type)?;
        self.window_state
            .dialog_manager
            .get_dialog_mut(id)?
            .ui_mut()
    }

    /// 把主编辑器的历史快照同步到已打开的历史窗口。
    ///
    /// 历史窗口是独立 Root，必须由 Runner 每帧投影主编辑器状态；`Host` 内部
    /// 比较 steps/current，不变时不会置脏。放在 `about_to_wait` 的对话框
    /// 更新之前，保证刚创建 / 刚跳转的窗口同帧拿到正确列表。
    pub(crate) fn sync_history_dialog(&mut self) {
        if !self
            .window_state
            .dialog_manager
            .has_dialog_type(DialogType::History)
        {
            return;
        }
        let (steps, current) = {
            let main_ui = self.window_state.window.ui_mut();
            // 历史窗口打开时，拖动松手产生的 pending 移动/复制必须先落盘，
            // 否则面板看不到这一步，用户会误以为移动操作不可撤销。
            lumino_ui::host::update_root(main_ui, |root| root.flush_history_pending());
            main_ui.root().history_view()
        };
        if let Some(ui) = self.dialog_ui_mut(DialogType::History) {
            lumino_ui::host::update_root_if_changed(ui, |root| {
                root.set_history_view(steps, current)
            });
        }
    }

    /// 把主窗口「退回抽屉」的数据推给抽屉窗口（DEBT-14）。
    ///
    /// 主窗口与抽屉是两个独立 Root：主窗口只把 payload 放在自己的
    /// `RootState.shape_drawer_return`，这里每帧取走并转发。
    /// 抽屉未打开时先打开并暂存，窗口就绪后的下一帧再推（不重复开窗）。
    pub(crate) fn sync_shape_drawer_return(&mut self) {
        if !self.ui_tasks.is_drawer_return_pending()
            && let Some(payload) = self
                .window_state
                .window
                .ui_mut()
                .root_mut()
                .take_shape_drawer_return()
        {
            self.ui_tasks.set_drawer_return(payload);
        }
        let Some(payload) = self.ui_tasks.take_drawer_return() else {
            return;
        };

        if let Some(ui) = self.dialog_ui_mut(DialogType::ShapeDrawer) {
            lumino_ui::host::update_root(ui, |root| root.set_shape_drawer_returned(payload));
            return;
        }

        // 抽屉没开：开一个，payload 留到窗口就绪。
        if !self
            .window_state
            .dialog_manager
            .is_open_or_pending(DialogType::ShapeDrawer)
        {
            let dir = crate::storage::config_dir().join("shapes");
            self.window_state.dialog_manager.open_shape_drawer(dir);
        }
        self.ui_tasks.set_drawer_return(payload);
    }

    /// 处理对话框窗口事件
    pub(crate) fn handle_dialog_event(
        &mut self,
        _event_loop: &ActiveEventLoop,
        window_id: WindowId,
        event: WindowEvent,
    ) -> bool {
        // 检查是否是对话框窗口
        if !self.window_state.dialog_manager.is_dialog_window(window_id) {
            return false;
        }

        let (dialog_result, should_close, dialog_type) = drive_dialog(self, window_id, event);

        // 如果应该关闭，关闭对话框
        if should_close {
            self.window_state.dialog_manager.close_dialog(window_id);
            // 混音台窗口被 X 关闭 / 被 Runner 请求关闭：主窗口镜像同步落回 false，
            // 否则路由栏灯条会一直亮着，下一帧 `sync_mixer_dialog` 还会把它再开回来。
            if dialog_type == Some(DialogType::Mixer) {
                let ui = self.window_state.window.ui_mut();
                lumino_ui::host::update_root_if_changed(ui, |root| root.set_mixer_open(false));
                // 允许用户关掉后立刻再点开：不复位会让 `sync_mixer_dialog` 误以为
                // 本轮请求已发出而拒绝重建窗口。
                self.ui_tasks.clear_mixer_open_requested();
            }
        }

        if dialog_result.is_none() && should_close {
            self.apply_dialog_close_without_result(dialog_type);
        }

        // 处理对话框返回的结果
        if let Some(result) = dialog_result {
            tracing::debug!("处理对话框结果: {:?}", std::mem::discriminant(&result));
            process_dialog_result(self, dialog_type, result);
        }

        true
    }

    /// 对话框没有业务结果、只是被标题栏 X 关闭时的统一收尾。
    fn apply_dialog_close_without_result(&mut self, dialog_type: Option<DialogType>) {
        // 保存确认对话框被窗口 X 关闭（未点击任何按钮）→ 视为「取消」关闭操作，
        // 清空挂起的关闭动作，避免后续关闭请求被忽略。
        if dialog_type == Some(DialogType::SaveConfirm) {
            tracing::debug!("保存确认对话框被 X 关闭，视为取消");
            self.handle_save_confirm_result(SaveConfirmAction::Cancel);
        }

        // DEBT-12：自动保存恢复对话框被 X 关闭 → 不做决定、不改名，文件保留。
        if dialog_type == Some(DialogType::AutosaveRecover) {
            self.dismiss_autosave_prompt();
        }

        // DRAW-045：素材删除确认被 X 关闭 → 与「取消」同义，清除主窗口待确认态
        // （否则待确认下标会残留，下一次删除会被配对校验拒绝）。
        if dialog_type == Some(DialogType::MaterialDelete) {
            tracing::debug!("素材删除确认被窗口 X 关闭，视为取消");
            let ui = self.window_state.window.ui_mut();
            lumino_ui::host::update_root(ui, |root| root.cancel_material_delete());
        }

        // MIDI-LOADER-001：压缩包文件选择被窗口 X / 自制标题栏关闭 → 与「取消」
        // 同义，丢弃挂起请求（不解压、不加载），避免残留快照被下一次确认错用。
        if dialog_type == Some(DialogType::ArchiveMidiSelect) {
            tracing::debug!("压缩包文件选择被窗口关闭，视为取消");
            self.cancel_pending_archive_midi();
        }
    }

    /// 轮询内嵌对话框的结果与关闭请求（Android 无多窗口）。
    ///
    /// 结果语义与窗口路径共用 `process_dialog_result` / 无结果关闭收尾；
    /// 唯一差别是关闭动作由这里显式调用 `close_embedded_dialog`。
    pub(crate) fn drain_embedded_dialogs(&mut self) {
        // 先执行 manager 侧积累的关闭请求（云通知、视频导出等）。
        for dialog_type in self
            .window_state
            .dialog_manager
            .take_embedded_close_requests()
        {
            self.window_state
                .window
                .ui_mut()
                .close_embedded_dialog(dialog_type);
            self.window_state
                .dialog_manager
                .notify_embedded_closed(dialog_type);
        }

        loop {
            let outcome = self
                .window_state
                .window
                .ui_mut()
                .take_embedded_dialog_outcome();
            let Some(outcome) = outcome else {
                break;
            };
            tracing::info!(
                "内嵌对话框结果: type={:?} should_close={} has_result={}",
                outcome.dialog_type,
                outcome.should_close,
                outcome.result.is_some()
            );

            if let Some(result) = outcome.result {
                tracing::debug!(
                    "处理内嵌对话框结果: {:?} / {:?}",
                    outcome.dialog_type,
                    std::mem::discriminant(&result)
                );
                process_dialog_result(self, Some(outcome.dialog_type), result);
            } else if outcome.should_close {
                self.apply_dialog_close_without_result(Some(outcome.dialog_type));
            }

            if outcome.should_close {
                self.window_state
                    .window
                    .ui_mut()
                    .close_embedded_dialog(outcome.dialog_type);
                self.window_state
                    .dialog_manager
                    .notify_embedded_closed(outcome.dialog_type);
            }
        }
    }
}

/// 驱动一次对话框窗口：消费窗口事件、检查关闭、必要时重绘并再次检查结果。
///
/// 返回 `(对话框结果, 是否应该关闭, 对话框类型)`；关闭处理、被 X 关闭的清理与
/// 结果分发由调用方统一完成。
fn drive_dialog(
    inner: &mut RunnerInner,
    window_id: WindowId,
    event: WindowEvent,
) -> (Option<DialogResult>, bool, Option<DialogType>) {
    let mut dialog_result = None;
    let mut should_close = false;
    // 记录对话框类型（用于块外判断保存确认对话框被 X 关闭的情况）
    let mut dialog_type: Option<DialogType> = None;

    if let Some(dialog) = inner.window_state.dialog_manager.get_dialog_mut(window_id) {
        dialog.handle_event(event);
        dialog_type = Some(dialog.dialog_type());

        // 检查对话框是否应该关闭
        should_close = dialog.should_close();
        tracing::debug!("对话框 should_close: {}", should_close);

        // 检查对话框结果（handle_event 只入队事件，不会处理消息）
        if let Some(result) = dialog.check_result() {
            tracing::debug!(
                "对话框结果（第一次检查）: {:?}",
                std::mem::discriminant(&result)
            );
            // 永久删除音轨缓存：对话框保持开启（Runner 处理完后刷新条目列表），
            // 其余结果沿用"取到结果即关闭"的默认行为。
            should_close = !matches!(
                result,
                DialogResult::RecoverTrackPermanentlyDelete { .. }
                    | DialogResult::InsertShapeDrawing { .. }
                    | DialogResult::HistoryJump(_)
            );
            dialog_result = Some(result);
        }

        // 请求重绘并处理待处理事件（process_pending_events）
        // 注意：事件处理在 redraw 中同步执行，可能产生 dialog_result
        if !should_close {
            tracing::debug!("调用 dialog.redraw()");
            dialog.redraw();
            // 应用自制标题栏产生的窗口动作（关闭 / 最小化 / 拖动）
            // 必须在 redraw（事件队列已消费）之后调用
            dialog.apply_window_actions();
        } else {
            tracing::debug!("跳过 dialog.redraw()，因为 should_close = true");
        }

        // 再次检查结果：redraw 可能处理了事件并设置了 dialog_result
        if dialog_result.is_none() {
            should_close = dialog.should_close();
            if let Some(result) = dialog.check_result() {
                tracing::debug!(
                    "对话框结果（第二次检查）: {:?}",
                    std::mem::discriminant(&result)
                );
                // 永久删除音轨缓存：对话框保持开启（Runner 处理完后刷新条目列表），
                // 其余结果沿用"取到结果即关闭"的默认行为。
                should_close = !matches!(
                    result,
                    DialogResult::RecoverTrackPermanentlyDelete { .. }
                        | DialogResult::HistoryJump(_)
                );
                dialog_result = Some(result);
            }
        }
    }

    (dialog_result, should_close, dialog_type)
}

/// 处理对话框结果
fn process_dialog_result(
    inner: &mut RunnerInner,
    dialog_type: Option<DialogType>,
    result: DialogResult,
) {
    match &result {
        DialogResult::MaterialDeleteConfirm { index } => {
            // DRAW-045：对话框只回传下标；删除文件与列表刷新在主窗口完成。
            tracing::info!("素材删除确认：删除下标 {index}");
            let ui = inner.window_state.window.ui_mut();
            lumino_ui::host::update_root(ui, |root| root.confirm_material_delete(*index));
        }
        DialogResult::TempoMaxBpm { bpm } => apply_tempo_max_bpm_result(inner, bpm),
        DialogResult::ArchiveMidiSelect { name } => {
            // MIDI-LOADER-001：只解压并加载用户所选的压缩包条目。
            inner.apply_archive_midi_selected(name);
        }
        DialogResult::Cancel => apply_dialog_cancel(inner, dialog_type),
        DialogResult::SaveConfirm(choice) => {
            // 保存确认对话框：保存 / 关闭（放弃）/ 取消 三选一
            // 交由 RunnerInner 继续挂起的关闭动作或清空挂起状态。
            inner.handle_save_confirm_result(*choice);
        }
        DialogResult::AutosaveRecover(action) => {
            // DEBT-12：恢复 / 不恢复（文件改名）由 Runner 的恢复状态机执行。
            inner.resolve_autosave_prompt(*action);
        }
        DialogResult::LoadConfirm => apply_load_confirm(inner),
        DialogResult::ProjectSettings {
            title,
            tempo,
            copyright,
            author,
            time_signatures,
            use10,
        } => {
            tracing::info!(
                "应用工程设置(对话框结果): 标题={}, BPM={}, 版权={}, 作者={}, 拍号变化数={}",
                title,
                tempo,
                copyright,
                author,
                time_signatures.len()
            );
            let main_ui = inner.window_state.window.ui_mut();
            lumino_ui::host::update_root(main_ui, |root| {
                root.apply_project_settings(
                    title.clone(),
                    *tempo,
                    copyright.clone(),
                    author.clone(),
                    time_signatures.clone(),
                    *use10,
                );
            });
            // 更新主窗口标题
            inner
                .window_state
                .window
                .window()
                .set_title(&format!("{} - Lumino", title));
            // DRAW-032：已打开的形状抽屉是独立窗口，需显式推送新上限
            inner.sync_shape_drawer_use10(*use10);
        }
        DialogResult::Settings { settings, theme } => {
            tracing::info!("应用设置面板配置到主窗口，主题: {}", theme);
            let main_ui = inner.window_state.window.ui_mut();
            main_ui.apply_settings((**settings).clone(), theme.clone());
        }
        DialogResult::PortSoundfonts(map) => {
            let map = (**map).clone();
            tracing::info!("应用端口音色库映射（{} 个端口）", map.len());
            let ui = inner.window_state.window.ui_mut();
            lumino_ui::host::update_root(ui, |root| {
                root.set_port_soundfonts(map.clone());
            });
            // 实时合成器：空闲立即应用，播放中延后到停播（P2 状态机）。
            inner
                .midi_state
                .midi
                .apply_port_soundfonts_deferred(map.clone());
            // 工程设置对话框可能仍开着：同步快照，避免摘要停留在旧值。
            sync_project_settings_port_soundfonts(inner, map);
        }
        _ => apply_fallback_dialog_result(inner, result),
    }
}

/// 应用自定义 Tempo BPM 上限：先写回仍打开的设置窗口，再同步主窗口。
fn apply_tempo_max_bpm_result(inner: &mut RunnerInner, bpm: &f64) {
    tracing::info!("应用自定义 Tempo BPM 上限: {bpm}");
    // 设置窗口是编辑中的权威副本：打开时先写回它，避免关闭设置时
    // 用旧面板覆盖刚确认的值；主窗口同步一份以即时刷新 Tempo 面板。
    if let Some(ui) = inner.dialog_ui_mut(DialogType::Settings) {
        ui.apply_tempo_max_bpm(*bpm);
    }
    inner.window_state.window.ui_mut().apply_tempo_max_bpm(*bpm);
}

/// 对话框「取消」结果：素材删除确认还需清除主窗口的待确认态；
/// 压缩包文件选择需丢弃挂起请求（不解压、不加载）。
fn apply_dialog_cancel(inner: &mut RunnerInner, dialog_type: Option<DialogType>) {
    tracing::info!("对话框: 取消");
    if dialog_type == Some(DialogType::MaterialDelete) {
        let ui = inner.window_state.window.ui_mut();
        lumino_ui::host::update_root(ui, |root| root.cancel_material_delete());
    }
    if dialog_type == Some(DialogType::ArchiveMidiSelect) {
        inner.cancel_pending_archive_midi();
    }
}

/// 确认加载：消费挂起的加载路径并加载文件。
fn apply_load_confirm(inner: &mut RunnerInner) {
    if let Some(path) = inner.file_state.pending_load_path.take() {
        inner.load_midi_file(path);
    } else {
        tracing::warn!("LoadConfirm: 没有 pending 的加载路径");
    }
}

/// 工程设置对话框仍打开时，把端口音色库快照同步过去，避免摘要停在旧值。
fn sync_project_settings_port_soundfonts(
    inner: &mut RunnerInner,
    map: lumino_midi_model::multi_port::PortSoundfontMap,
) {
    if let Some(ui) = inner.dialog_ui_mut(DialogType::ProjectSettings) {
        lumino_ui::host::update_root(ui, |root| root.set_port_soundfonts(map));
    }
}

/// 其余对话框结果交给主窗口的消息处理入口；永久删除音轨缓存后重新扫描列表。
fn apply_fallback_dialog_result(inner: &mut RunnerInner, result: DialogResult) {
    let is_permanent_delete = matches!(&result, DialogResult::RecoverTrackPermanentlyDelete { .. });
    let main_ui = inner.window_state.window.ui_mut();
    crate::runner::inner::RunnerInner::apply_dialog_result_to_ui(main_ui, result);
    // 永久删除音轨缓存后对话框保持开启：重新扫描缓存目录，下一帧
    // try_fill_recover_track_entries 会把新列表注入对话框，刷新已删除条目。
    if is_permanent_delete {
        let entries = inner.scan_recover_track_entries();
        tracing::info!(
            "找回删除音轨：永久删除后重新扫描，剩余缓存 {} 个",
            entries.len()
        );
        inner.ui_tasks.set_recover_track_entries(entries);
    }
}
