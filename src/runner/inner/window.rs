//! 窗口管理
//!
//! RunnerInner 中与窗口操作、对话框结果处理等相关的实现。

use std::sync::Arc;

use super::super::dialog_manager::DialogResult;
use super::super::midi_manager::{MidiManager, handle_audio_action};
use super::super::window_manager::WindowManager;
use super::*;

impl RunnerInner {
    /// 处理音频动作（播放/停止/音符发送）
    pub(crate) fn process_audio_actions(window: &mut WindowManager, midi: &mut MidiManager) {
        let actions = window.ui_mut().take_audio_actions();

        if !actions.is_empty() {
            tracing::debug!("Runner: 处理 {} 个音频动作", actions.len());
        }

        for action in actions {
            if let Some(output) = midi.output_mut() {
                handle_audio_action(output, action);
            }
        }
    }

    /// DRAW-032：把「启用通道 10」推送到**已打开**的形状抽屉（独立窗口）
    ///
    /// 抽屉是独立 Root，读不到主窗口的 `editor_state.use10`；工程设置确认后
    /// 必须显式推送，否则用户得关掉抽屉重开才能看到第 16 个色号。
    pub(crate) fn sync_shape_drawer_use10(&mut self, use10: bool) {
        let Some(id) = self
            .window_state
            .dialog_manager
            .first_dialog_id_of_type(lumino_ui::state::root_state::DialogType::ShapeDrawer)
        else {
            return;
        };
        if let Some(dialog) = self.window_state.dialog_manager.get_dialog_mut(id)
            && let Some(ui) = dialog.ui_mut()
        {
            lumino_ui::host::update_root(ui, |root| root.set_shape_drawer_use10(use10));
            dialog.request_redraw();
        }
    }

    /// 将对话框结果应用到主窗口 UI
    ///
    /// 只做分派：每个结果的副作用在文件末尾的具名自由函数里（DEBT-10：
    /// 本函数保持 ≤100 行，新增 `DialogResult` 变体时在这里加一行）。
    pub(crate) fn apply_dialog_result_to_ui(ui: &mut lumino_ui::Host, result: DialogResult) {
        match result {
            DialogResult::CustomPrecision(spec) => apply_custom_precision(ui, spec),
            DialogResult::ProjectSettings {
                title,
                tempo,
                copyright,
                author,
                time_signatures,
                use10,
            } => apply_project_settings_result(
                ui,
                title,
                tempo,
                copyright,
                author,
                time_signatures,
                use10,
            ),
            DialogResult::Settings { settings, theme } => {
                tracing::info!("应用设置面板配置，主题: {}", theme);
                ui.apply_settings(*settings, theme);
            }
            DialogResult::SpeedChange { factor } => apply_speed_change_result(ui, factor),
            DialogResult::BatchEdit {
                velocity,
                gate,
                key,
                tick,
            } => apply_batch_edit_result(ui, &velocity, &gate, &key, &tick),
            DialogResult::BrushSettings(config) => apply_brush_settings_result(ui, config),
            DialogResult::InsertShapeDrawing { drawing, options } => {
                apply_insert_shape_drawing(ui, &drawing, options);
            }
            DialogResult::HistoryJump(target) => apply_history_jump(ui, target),
            DialogResult::RecoverTrackRestore {
                path,
                original_index,
            } => apply_track_restore(ui, path, original_index),
            DialogResult::RecoverTrackPermanentlyDelete { path, track_id } => {
                apply_track_permanent_delete(ui, path, track_id);
            }
            other => warn_misrouted_result(&other),
        }
    }

    /// 重启窗口（标题栏设置变更后）
    pub(crate) fn restart_window(&mut self, event_loop: &winit::event_loop::ActiveEventLoop) {
        // 内嵌对话框持有旧窗口适配器，重建前必须全部释放。
        let closed = self
            .window_state
            .window
            .ui_mut()
            .close_all_embedded_dialogs();
        if closed > 0 {
            tracing::info!("窗口重建：已关闭 {closed} 个内嵌对话框");
        }
        self.window_state.dialog_manager.clear_embedded();

        // 保存当前窗口状态
        let is_maximized = self.window_state.window.window().is_maximized();

        // 销毁当前窗口并创建新窗口
        let ui_state = self.window_state.storage.ui_state.get();
        let config = self.window_state.storage.config.get();

        // 创建新的窗口管理器（共享保存进行中标志，关闭拦截逻辑保持一致）
        match WindowManager::new(
            event_loop,
            ui_state,
            &config.ui,
            Arc::clone(self.save_gate.saving()),
            Arc::clone(self.save_gate.cloud_saving()),
        ) {
            Ok(new_window) => {
                // 替换窗口管理器
                self.window_state.window = new_window;

                // 恢复窗口最大化状态
                if is_maximized {
                    self.window_state.window.window().set_maximized(true);
                }

                tracing::info!("窗口重启完成");
            }
            Err(e) => {
                tracing::error!("重启窗口失败: {}", e);
            }
        }
    }
}

/// 应用自定义吸附设置。
fn apply_custom_precision(ui: &mut lumino_ui::Host, spec: lumino_core::SnapSpec) {
    tracing::info!("应用自定义吸附: {:?}", spec);
    ui.set_custom_snap(spec);
}

/// 应用工程设置（标题 / BPM / 版权 / 作者 / 拍号 / 通道 10）。
fn apply_project_settings_result(
    ui: &mut lumino_ui::Host,
    title: String,
    tempo: f64,
    copyright: String,
    author: String,
    time_signatures: Vec<(u32, u8, u8)>,
    use10: bool,
) {
    tracing::info!(
        "应用工程设置: 标题={}, BPM={}, 版权={}, 作者={}, 拍号变化数={}",
        title,
        tempo,
        copyright,
        author,
        time_signatures.len()
    );
    lumino_ui::host::update_root(ui, |root| {
        root.apply_project_settings(title, tempo, copyright, author, time_signatures, use10);
    });
}

/// 应用音符变速。
fn apply_speed_change_result(ui: &mut lumino_ui::Host, factor: f32) {
    tracing::info!("应用音符变速: 倍率={}", factor);
    lumino_ui::host::update_root(ui, |root| root.apply_speed_change(factor));
}

/// 应用批量编辑。
fn apply_batch_edit_result(
    ui: &mut lumino_ui::Host,
    velocity: &str,
    gate: &str,
    key: &str,
    tick: &str,
) {
    tracing::info!("应用批量编辑");
    lumino_ui::host::update_root(ui, |root| root.apply_batch_edit(velocity, gate, key, tick));
}

/// 应用画刷「绘制行为」配置。
fn apply_brush_settings_result(ui: &mut lumino_ui::Host, config: lumino_core::BrushConfig) {
    tracing::info!("应用画刷绘制行为配置: 粗细度={}", config.thickness);
    lumino_ui::host::update_root(ui, |root| root.apply_brush_settings(config));
}

/// 形状抽屉：把当前图形插入工程（只在成功时失效界面）。
fn apply_insert_shape_drawing(
    ui: &mut lumino_ui::Host,
    drawing: &lumino_core::shape::ShapeDrawing,
    options: lumino_ui::host::ShapeInsertOptions,
) {
    tracing::info!("形状抽屉：插入工程 {}", drawing.name);
    if let Err(error) = ui.root_mut().insert_shape_drawing(drawing, options) {
        tracing::warn!("形状抽屉插入失败: {error}");
    } else {
        lumino_ui::host::invalidate(ui);
    }
}

/// 撤销历史：跳到指定游标（被拒绝时只告警，不刷新界面）。
fn apply_history_jump(ui: &mut lumino_ui::Host, target: usize) {
    tracing::info!("撤销历史：跳到游标 {target}");
    if !lumino_ui::host::update_root_if_changed(ui, |root| root.history_jump_to(target)) {
        tracing::warn!("撤销历史跳转被拒绝（可能正在编辑 / 有待确认笔画）");
    }
}

/// 找回删除音轨：从缓存文件恢复一条音轨并交回主窗口侧边栏。
fn apply_track_restore(ui: &mut lumino_ui::Host, path: std::path::PathBuf, original_index: usize) {
    tracing::info!(
        "找回删除音轨：恢复 path={:?} original_index={}",
        path,
        original_index
    );
    match lumino_project::load_deleted_track(&path) {
        Ok((meta, data)) => {
            let notes = data
                .notes
                .into_iter()
                .map(|n| lumino_ui::event::window::track::TrackDeletionNote {
                    start_tick: n.start_tick,
                    end_tick: n.end_tick,
                    key: n.key,
                    velocity: n.velocity,
                    channel: n.channel,
                    port: n.port,
                })
                .collect();
            let payload = lumino_ui::event::window::track::TrackDeletionPayload {
                track_id: meta.track_id,
                track_name: meta.track_name,
                port: meta.port,
                channel: meta.channel,
                is_drum: meta.is_drum,
                max_tick: meta.max_tick,
                original_index,
                notes,
            };
            lumino_ui::host::update_root(ui, |root| root.apply_track_restored(payload));
        }
        Err(e) => {
            tracing::error!("找回删除音轨：加载缓存失败 path={:?} err={}", path, e);
        }
    }
}

/// 找回删除音轨：永久删除缓存文件，并始终释放该条轨道占用的 reserved track_id。
fn apply_track_permanent_delete(ui: &mut lumino_ui::Host, path: std::path::PathBuf, track_id: u16) {
    tracing::info!(
        "找回删除音轨：永久删除 path={:?} track_id={}",
        path,
        track_id
    );
    if let Err(e) = lumino_project::delete_permanently(&path) {
        tracing::error!("找回删除音轨：永久删除缓存失败 path={:?} err={}", path, e);
    }
    // 无论磁盘删除是否成功，都释放 reserved track_id
    // （文件不存在时 delete_permanently 静默返回 Ok，此处总能到达）
    lumino_ui::host::update_root(ui, |root| root.apply_track_permanently_deleted(track_id));
}

/// 记录「走错入口」的结果：这些变体由 lifecycle / 专项通道处理。
///
/// 保留告警而不是静默忽略：分派回退时能立刻在日志里看到是哪个结果走错了入口。
fn warn_misrouted_result(result: &DialogResult) {
    match result {
        DialogResult::LoadConfirm => {
            tracing::warn!("LoadConfirm 结果不应通过 apply_dialog_result_to_ui 处理");
        }
        DialogResult::AutosaveRecover(_) => {
            tracing::warn!("AutosaveRecover 结果不应通过 apply_dialog_result_to_ui 处理");
        }
        DialogResult::MaterialDeleteConfirm { .. } | DialogResult::TempoMaxBpm { .. } => {
            tracing::warn!("素材删除 / BPM 上限结果不应通过 apply_dialog_result_to_ui 处理");
        }
        DialogResult::PortSoundfonts(_) => {
            tracing::warn!("端口音色库结果不应通过 apply_dialog_result_to_ui 处理");
        }
        DialogResult::SaveConfirm(_) => {
            tracing::warn!("SaveConfirm 结果不应通过 apply_dialog_result_to_ui 处理");
        }
        DialogResult::ArchiveMidiSelect { .. } => {
            tracing::warn!("ArchiveMidiSelect 结果不应通过 apply_dialog_result_to_ui 处理");
        }
        DialogResult::Cancel => {
            tracing::debug!("取消操作，无需处理");
        }
        // 编辑器类变体都应被上方具名分派接走；出现即分派漏了一臂
        other => {
            tracing::warn!(
                "对话框结果未经具名处理: {:?}",
                std::mem::discriminant(other)
            );
        }
    }
}

/// 启动时把 `ui_state` 的几何字段一次性迁移为**逻辑像素**（REF-001 阶段 G-2）
///
/// # 为什么必须迁移
///
/// 历史版本写入侧用 `PhysicalSize`/`PhysicalPosition`，读取侧
/// （`WindowManager::build_window_attributes`）用 `LogicalSize`/`LogicalPosition`：
/// 150% 缩放下逻辑 1440×900 = 物理 2160×1350，存进去 2160×1350、下次按逻辑 2160×1350
/// 建窗 ⇒ 物理 3240×2025 ⇒ **每次重启 ×1.5**，位置同比例漂移。
///
/// # 三个必须守住的行为
///
/// 1. **只迁一次**：`UiState::version` 达标即返回，绝不重复除 `scale`；
/// 2. **立刻落盘**：`version` 只活在内存里的话，下次启动会再除一次 ⇒ 窗口越迁越小；
/// 3. **夹到工作区**：历史累积的异常大值（如 3240 宽）不能原样还原，否则用户升级后
///    第一眼就是超出屏幕的巨窗。
pub(crate) fn migrate_ui_state_units(
    storage: &mut crate::storage::Storage,
    event_loop: &winit::event_loop::ActiveEventLoop,
) {
    use super::super::window_manager::geometry;

    if !geometry::needs_migration(storage.ui_state.get()) {
        return;
    }

    let (scale, work_area) = geometry::primary_monitor_metrics(event_loop);
    storage.ui_state.patch(|state| {
        // 返回值只用于单测断言；这里唯一目的是把 `state` 就地改写
        let _migrated = geometry::migrate_units(state, scale, work_area);
    });

    if let Err(e) = storage.ui_state.save() {
        tracing::warn!("ui_state 单位迁移落盘失败（下次启动将重试）: {e}");
    }

    tracing::info!("ui_state 尺寸单位已迁移为逻辑像素（scale={scale:.2}，工作区={work_area:?}）");
}
