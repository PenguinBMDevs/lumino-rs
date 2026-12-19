//! `DialogManager` 生命周期实现 — 创建、分帧初始化、关闭与每帧更新
//!
//! 自 `manager.rs` 拆分而来（零逻辑变更）。

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

use lumino_core::BrushConfig;
use lumino_core::storage::config::UiConfig;
use lumino_ui::host::update_root;
use lumino_ui::state::root_state::DialogType;
use winit::event_loop::ActiveEventLoop;
use winit::window::{Window, WindowId};

use crate::window::DialogWindow;

use super::{DialogManager, PendingDialog};

impl DialogManager {
    /// 创建新的对话框管理器
    pub fn new() -> Self {
        Self {
            dialogs: HashMap::new(),
            pending_dialogs: Vec::new(),
            initializing: Vec::new(),
            embedded_dialogs: Vec::new(),
            embedded_close_requests: Vec::new(),
            claimed_windows: HashSet::new(),
        }
    }

    /// 认领窗口归属（阶段 1 建窗成功后立即调用）
    ///
    /// REF-001 P0-1：认领后该窗口的所有 winit 事件都会被判定为「对话框窗口」，
    /// 不再落到主窗口分支（即使 UI 尚未就绪，`RunnerInner::handle_dialog_event`
    /// 也会安全地消费掉这些事件）。
    pub(crate) fn claim_window(&mut self, window_id: WindowId) {
        self.claimed_windows.insert(window_id);
    }

    /// 释放窗口归属（关闭对话框或初始化失败清理时调用）
    ///
    /// 与 [`Self::claim_window`] 成对出现：漏掉任何一条释放路径都会让
    /// `claimed_windows` 只增不减。
    pub(crate) fn release_window(&mut self, window_id: WindowId) {
        self.claimed_windows.remove(&window_id);
    }

    /// 请求打开一个对话框
    pub fn open_dialog(&mut self, dialog_type: DialogType) {
        self.pending_dialogs.push(PendingDialog {
            dialog_type,
            pending_path: None,
            pending_size_mb: None,
            pending_title: None,
            pending_brush_config: None,
            shapes_dir: None,
            pending_modified_at: None,
            pending_material_delete: None,
            pending_tempo_max_bpm: None,
            pending_port_soundfonts_unsupported: None,
            pending_archive_midi: None,
        });
    }

    /// 请求打开工程设置对话框（带自定义标题）
    pub fn open_project_settings(&mut self, title: String) {
        self.pending_dialogs.push(PendingDialog {
            dialog_type: DialogType::ProjectSettings,
            pending_path: None,
            pending_size_mb: None,
            pending_title: Some(title),
            pending_brush_config: None,
            shapes_dir: None,
            pending_modified_at: None,
            pending_material_delete: None,
            pending_tempo_max_bpm: None,
            pending_port_soundfonts_unsupported: None,
            pending_archive_midi: None,
        });
    }

    /// 请求打开加载确认对话框
    pub fn open_load_confirm(&mut self, path: String, size_mb: f64) {
        self.pending_dialogs.push(PendingDialog {
            dialog_type: DialogType::LoadConfirm,
            pending_path: Some(path),
            pending_size_mb: Some(size_mb),
            pending_title: None,
            pending_brush_config: None,
            shapes_dir: None,
            pending_modified_at: None,
            pending_material_delete: None,
            pending_tempo_max_bpm: None,
            pending_port_soundfonts_unsupported: None,
            pending_archive_midi: None,
        });
    }

    /// 请求打开画刷「绘制行为」对话框（携带当前画刷配置）
    pub fn open_brush_settings(&mut self, config: BrushConfig) {
        self.pending_dialogs.push(PendingDialog {
            dialog_type: DialogType::BrushSettings,
            pending_path: None,
            pending_size_mb: None,
            pending_title: None,
            pending_brush_config: Some(config),
            shapes_dir: None,
            pending_modified_at: None,
            pending_material_delete: None,
            pending_tempo_max_bpm: None,
            pending_port_soundfonts_unsupported: None,
            pending_archive_midi: None,
        });
    }

    /// 请求打开"找回删除音轨"对话框
    ///
    /// 实际的条目列表由 Runner 在对话框 UI 就绪后通过
    /// `Host::set_recover_track_dialog_entries` 注入（扫描缓存目录）。
    pub fn open_recover_track(&mut self) {
        self.pending_dialogs.push(PendingDialog {
            dialog_type: DialogType::RecoverTrack,
            pending_path: None,
            pending_size_mb: None,
            pending_title: None,
            pending_brush_config: None,
            shapes_dir: None,
            pending_modified_at: None,
            pending_material_delete: None,
            pending_tempo_max_bpm: None,
            pending_port_soundfonts_unsupported: None,
            pending_archive_midi: None,
        });
    }

    /// 请求打开压缩包多文件选择对话框（MIDI-LOADER-001）。
    ///
    /// `archive_path` / `entries` 是扫描结果的快照：窗口只展示条目，确认后由
    /// Runner 按同源条目名解压。对话框层不触碰压缩包与文件系统。
    pub fn open_archive_midi_select(&mut self, archive_path: PathBuf, entries: Vec<String>) {
        self.pending_dialogs.push(PendingDialog {
            dialog_type: DialogType::ArchiveMidiSelect,
            pending_path: None,
            pending_size_mb: None,
            pending_title: None,
            pending_brush_config: None,
            shapes_dir: None,
            pending_modified_at: None,
            pending_material_delete: None,
            pending_tempo_max_bpm: None,
            pending_port_soundfonts_unsupported: None,
            pending_archive_midi: Some(super::ArchiveMidiSelectRequest {
                archive_path,
                entries,
            }),
        });
    }

    /// 请求打开形状抽屉（DRAW-033B0）。
    ///
    /// `shapes_dir` 由 Runner 注入（`config_dir()/shapes`）；Dialog 层不依赖 storage。
    pub fn open_shape_drawer(&mut self, shapes_dir: PathBuf) {
        self.pending_dialogs.push(PendingDialog {
            dialog_type: DialogType::ShapeDrawer,
            pending_path: None,
            pending_size_mb: None,
            pending_title: None,
            pending_brush_config: None,
            shapes_dir: Some(shapes_dir),
            pending_modified_at: None,
            pending_material_delete: None,
            pending_tempo_max_bpm: None,
            pending_port_soundfonts_unsupported: None,
            pending_archive_midi: None,
        });
    }

    /// 请求打开「素材删除确认」独立窗口（DRAW-045）。
    ///
    /// `index` / `name` 是打开时的快照：对话框展示期间素材列表刷新不影响文案，
    /// 回执仍按 index 与主窗口的待确认态配对。
    pub fn open_material_delete(&mut self, index: usize, name: String) {
        self.pending_dialogs.push(PendingDialog {
            dialog_type: DialogType::MaterialDelete,
            pending_path: None,
            pending_size_mb: None,
            pending_title: None,
            pending_brush_config: None,
            shapes_dir: None,
            pending_modified_at: None,
            pending_material_delete: Some((index, name)),
            pending_tempo_max_bpm: None,
            pending_port_soundfonts_unsupported: None,
            pending_archive_midi: None,
        });
    }

    /// 请求打开「自定义 Tempo BPM 上限」独立窗口（DRAW-045）。
    ///
    /// `current_bpm` 只用于预填输入框，生效值仍由对话框结果回传。
    pub fn open_tempo_max_bpm(&mut self, current_bpm: f64) {
        self.pending_dialogs.push(PendingDialog {
            dialog_type: DialogType::TempoMaxBpm,
            pending_path: None,
            pending_size_mb: None,
            pending_title: None,
            pending_brush_config: None,
            shapes_dir: None,
            pending_modified_at: None,
            pending_material_delete: None,
            pending_tempo_max_bpm: Some(current_bpm),
            pending_port_soundfonts_unsupported: None,
            pending_archive_midi: None,
        });
    }

    /// 请求打开「端口音色库未生效」提示窗（REND-005）。
    ///
    /// 仅在当前后端不支持按端口音色库时调用；映射已保存，窗口只负责告知
    /// 用户并让其在「继续降级」与「打开合成器设置」之间选择。
    pub fn open_port_soundfonts_unsupported(&mut self, backend: String, ports: usize) {
        self.pending_dialogs.push(PendingDialog {
            dialog_type: DialogType::PortSoundfontsUnsupported,
            pending_path: None,
            pending_size_mb: None,
            pending_title: None,
            pending_brush_config: None,
            shapes_dir: None,
            pending_modified_at: None,
            pending_material_delete: None,
            pending_tempo_max_bpm: None,
            pending_port_soundfonts_unsupported: Some((backend, ports)),
            pending_archive_midi: None,
        });
    }

    /// 重复请求删除另一项素材时，把已打开 / 排队中的确认窗口改指向新目标。
    ///
    /// 主窗口在确认框打开期间仍可交互：若用户对另一项素材再次点「删除」，
    /// 主窗口的待确认下标已更新。此时必须同步对话框，否则确认回执会与
    /// 主窗口的配对校验不一致（表现为「点了删除却什么都没发生」）。
    pub fn rebind_material_delete(&mut self, index: usize, name: String) {
        for pending in &mut self.pending_dialogs {
            if pending.dialog_type == DialogType::MaterialDelete {
                pending.pending_material_delete = Some((index, name.clone()));
            }
        }
        for (_, pending) in &mut self.initializing {
            if pending.dialog_type == DialogType::MaterialDelete {
                pending.pending_material_delete = Some((index, name.clone()));
            }
        }
        for dialog in self.dialogs.values_mut() {
            if dialog.dialog_type() != DialogType::MaterialDelete {
                continue;
            }
            if let Some(ui) = dialog.ui_mut() {
                update_root(ui, |root| {
                    root.set_material_delete_dialog(index, name.clone())
                });
            }
            dialog.request_redraw();
        }
    }

    /// 请求打开自动保存恢复对话框（DEBT-12）。
    ///
    /// `path` / `modified_at` 由 Runner 注入（恢复语义与文件系统都在 Runner 侧，
    /// Dialog 层只负责展示）。
    pub fn open_autosave_recover(&mut self, path: String, modified_at: String) {
        self.pending_dialogs.push(PendingDialog {
            dialog_type: DialogType::AutosaveRecover,
            pending_path: Some(path),
            pending_size_mb: None,
            pending_title: None,
            pending_brush_config: None,
            shapes_dir: None,
            pending_modified_at: Some(modified_at),
            pending_material_delete: None,
            pending_tempo_max_bpm: None,
            pending_port_soundfonts_unsupported: None,
            pending_archive_midi: None,
        });
    }

    /// 分帧处理等待中的对话框初始化。
    ///
    /// 将原本在 `about_to_wait` 中单次同步完成的「创建窗口 + GFX + UI」拆开，
    /// 避免阻塞事件循环 900ms+。**真实时序**如下：
    ///
    /// | 帧 | 推进的步骤 | 依据 |
    /// |----|-----------|------|
    /// | N   | 阶段 1 建窗（hidden）并由 `NativeWindow` 同步创建 wgpu 上下文 | 本帧不进入阶段 3（`created_now` 早退） |
    /// | N+1 | 阶段 3 建 egui Host、注入状态；入册后首帧测量尺寸并显示窗口 | UI 创建含字体扫描，是当初 900ms 卡顿的主因 |
    ///
    /// 即：**建窗与 GFX 在同一帧完成，阶段 3 至少晚一帧**。
    pub fn process_initialization_step(
        &mut self,
        event_loop: &ActiveEventLoop,
        parent_window: &Arc<Window>,
        ui_config: &UiConfig,
        main_ui: &mut lumino_ui::Host,
    ) {
        // Android 无多窗口：不创建窗口/GFX，直接把对话框挂到主窗口内嵌层。
        if crate::embedded::enabled() {
            if let Some(pending) = self.pending_dialogs.pop() {
                match crate::embedded::open(main_ui, parent_window, ui_config, &pending) {
                    Ok(()) => self.embedded_dialogs.push(pending.dialog_type),
                    Err(error) => {
                        tracing::error!("打开内嵌对话框失败: {error}");
                    }
                }
            }
            return;
        }

        // REND-020（#166）：停帧窗口内冻结对话框初始化——`Context::new` 会拒绝在
        // 死设备上建 Context（返回 DeviceLost）；此处先停，既避免逐帧建/毁窗口，
        // 也保证 `pending_dialogs` 原样保留，重连完成（标志撤销）后下一帧继续。
        if lumino_gfx::device_lost() {
            return;
        }

        let mut created_now = false;
        // 阶段 1：从 pending 队列取出一个请求，创建隐藏窗口与 GFX。
        // 限制同时初始化的窗口数量，避免一帧内堆积多个窗口创建。
        if self.initializing.is_empty()
            && let Some(pending) = self.pending_dialogs.pop()
        {
            puffin::profile_scope!("dialog_manager_init_window");
            match DialogWindow::new(
                event_loop,
                pending.dialog_type,
                Some(parent_window),
                ui_config,
            ) {
                Ok(dialog) => {
                    // REF-001 P0-1：建窗成功即认领窗口归属——此后（含阶段 3
                    // 的整个初始化窗口期）该窗口的事件都不会再落到主窗口分支。
                    let window_id = dialog.window_id();
                    self.claim_window(window_id);
                    tracing::info!("对话框窗口已创建: {:?}", pending.dialog_type);
                    self.initializing.push((dialog, pending));
                    created_now = true;
                }
                Err(e) => {
                    if lumino_gfx::device_lost() {
                        // REND-020（#166）：停帧窗口内建 Context 被拒绝——请求回队，
                        // 重连完成后重试；已创建的窗口随 Err 一起销毁，无需释放归属。
                        tracing::info!(
                            "REND-020：停帧窗口内对话框初始化延后（{:?}），待重连完成后重试",
                            pending.dialog_type
                        );
                        self.pending_dialogs.push(pending);
                    } else {
                        tracing::error!("初始化对话框窗口失败: {}", e);
                    }
                }
            }
        }

        // 建窗与 GFX 已在本帧完成；UI 创建（字体扫描等）留到下一帧。
        if created_now {
            return;
        }

        // 阶段 3：创建 UI 并迁入 `dialogs`。
        if let Some((dialog, pending)) = self.initializing.first_mut() {
            let window_id = dialog.window_id();
            puffin::profile_scope!("dialog_manager_init_ui");
            if let Err(e) = dialog.initialize_ui(ui_config, main_ui, pending) {
                tracing::error!("初始化对话框 UI 失败: {}", e);
                self.initializing.remove(0);
                self.release_window(window_id);
            } else {
                let (dialog, _) = self.initializing.remove(0);
                tracing::info!("对话框已就绪: {:?}", dialog.dialog_type);
                // 归属保留：窗口从 initializing 迁到 dialogs，仍属对话框窗口。
                self.dialogs.insert(window_id, dialog);
            }
        }
    }
}

impl DialogManager {
    /// 关闭对话框
    pub fn close_dialog(&mut self, window_id: WindowId) {
        // 无论该窗口处于哪个阶段都要释放归属：只关 dialogs 里的窗口会让
        // claimed_windows 残留（事件仍被判为对话框窗口，且集合无界增长）。
        self.release_window(window_id);
        if self.dialogs.remove(&window_id).is_some() {
            tracing::info!("对话框已关闭: {:?}", window_id);
        }
    }
}

impl DialogManager {
    /// 设置对话框为待关闭状态
    pub fn mark_dialog_for_close(&mut self, dialog_type: DialogType) {
        for dialog in self.dialogs.values_mut() {
            if dialog.dialog_type == dialog_type {
                dialog.request_close();
            }
        }
        if self.embedded_dialogs.contains(&dialog_type)
            && !self.embedded_close_requests.contains(&dialog_type)
        {
            self.embedded_close_requests.push(dialog_type);
        }
    }

    /// 更新所有对话框（渲染等）
    ///
    /// 内存监控对话框使用 `redraw_force` 确保每次刷新重建 UI 界面（`view()` 重新捕获 Snapshot），
    /// 其他对话框走正常 `redraw`（若 `ui_dirty == false` 则跳过重建，无额外开销）。
    pub fn update(&mut self) {
        for dialog in self.dialogs.values_mut() {
            if dialog.should_close() {
                continue;
            }

            // REF-001：入册后的首帧完成「测量 → resize → 居中 → 显示」，只做一次。
            // 放在这里而不是 `initialize_ui` 末尾，有两个硬理由：
            // 1. 同帧稍早的 `try_fill_recover_track_entries` 已完成内容注入
            //    （`src/runner/lifecycle/handler.rs`），此时测量才看得到完整内容；
            // 2. 窗口已入册 ⇒ resize 回程的 `Resized` 会正确路由回本窗口。
            dialog.apply_measured_size();

            match dialog.dialog_type {
                DialogType::MemoryMonitor => {
                    dialog.redraw_force();
                }
                _ => {
                    dialog.redraw();
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_archive_midi_select_carries_path_and_entries() {
        let mut manager = DialogManager::new();
        manager.open_archive_midi_select(
            PathBuf::from("songs.zip"),
            vec!["a.mid".to_owned(), "folder/b.mid".to_owned()],
        );
        let pending = manager.pending_dialogs.last().expect("应排队一个选择窗口");
        assert_eq!(pending.dialog_type, DialogType::ArchiveMidiSelect);
        let request = pending
            .pending_archive_midi
            .as_ref()
            .expect("应携带压缩包选择请求");
        assert_eq!(request.archive_path, PathBuf::from("songs.zip"));
        assert_eq!(
            request.entries,
            vec!["a.mid".to_owned(), "folder/b.mid".to_owned()]
        );
    }

    #[test]
    fn open_project_settings_carries_title_and_type() {
        let mut manager = DialogManager::new();
        manager.open_project_settings("工程设置".to_owned());
        let pending = manager.pending_dialogs.last().expect("应排队一个设置窗口");
        assert_eq!(pending.dialog_type, DialogType::ProjectSettings);
        assert_eq!(pending.pending_title.as_deref(), Some("工程设置"));
    }

    #[test]
    fn open_load_confirm_carries_path_and_size() {
        let mut manager = DialogManager::new();
        manager.open_load_confirm("big.mid".to_owned(), 12.5);
        let pending = manager.pending_dialogs.last().expect("应排队一个确认窗口");
        assert_eq!(pending.dialog_type, DialogType::LoadConfirm);
        assert_eq!(pending.pending_path.as_deref(), Some("big.mid"));
        assert_eq!(pending.pending_size_mb, Some(12.5));
    }

    #[test]
    fn open_material_delete_rebinds_queued_request() {
        let mut manager = DialogManager::new();
        manager.open_material_delete(1, "旧素材".to_owned());
        manager.rebind_material_delete(3, "新素材".to_owned());
        let pending = manager
            .pending_dialogs
            .last()
            .expect("重绑不应移除排队请求");
        assert_eq!(pending.dialog_type, DialogType::MaterialDelete);
        assert_eq!(
            pending.pending_material_delete,
            Some((3, "新素材".to_owned())),
            "确认窗口打开期间再次删除必须指向新目标"
        );
    }

    #[test]
    fn open_autosave_recover_carries_snapshot() {
        let mut manager = DialogManager::new();
        manager.open_autosave_recover("autosave.lmpj".to_owned(), "今天 12:00".to_owned());
        let pending = manager.pending_dialogs.last().expect("应排队一个恢复窗口");
        assert_eq!(pending.dialog_type, DialogType::AutosaveRecover);
        assert_eq!(pending.pending_path.as_deref(), Some("autosave.lmpj"));
        assert_eq!(pending.pending_modified_at.as_deref(), Some("今天 12:00"));
    }

    #[test]
    fn open_tempo_and_port_unsupported_carry_payloads() {
        let mut manager = DialogManager::new();
        manager.open_tempo_max_bpm(512.0);
        manager.open_port_soundfonts_unsupported("KDMAPI".to_owned(), 4);

        let port = manager
            .pending_dialogs
            .last()
            .expect("应排队一个端口提示窗口");
        assert_eq!(port.dialog_type, DialogType::PortSoundfontsUnsupported);
        assert_eq!(
            port.pending_port_soundfonts_unsupported,
            Some(("KDMAPI".to_owned(), 4))
        );

        let tempo = &manager.pending_dialogs[manager.pending_dialogs.len() - 2];
        assert_eq!(tempo.dialog_type, DialogType::TempoMaxBpm);
        assert_eq!(tempo.pending_tempo_max_bpm, Some(512.0));
    }
}
