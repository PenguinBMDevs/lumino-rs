//! RunnerInner 生命周期辅助方法
//!
//! 自 `lifecycle.rs` 逐字节搬移的 `RunnerInner` inherent 实现（仅放宽可见性为 `pub(super)`）。

use std::sync::Arc;

use lumino_ui::state::root_state::DialogType;

impl crate::runner::inner::RunnerInner {
    /// 转发洋葱皮生成进度到进度窗口，并检测生成完成以设置编辑开始时间。
    pub(super) fn about_to_wait_waterfall_progress(&mut self) {
        puffin::profile_scope!("runner_about_to_wait_waterfall_progress");
        let waterfall_progress = self.window_state.window.ui().drain_waterfall_progress();
        if !waterfall_progress.is_empty() {
            let cb = Arc::clone(&self.window_state.progress_cb);
            for (msg, pct) in waterfall_progress {
                // 检测洋葱皮贴图生成完成（progress >= 1.0）
                if pct >= 1.0 && self.session_tracker.editing_start_time.is_none() {
                    self.session_tracker.editing_start_time = Some(std::time::Instant::now());
                    tracing::info!(
                        "洋葱皮贴图生成完成，编辑计时开始（累计 {} 秒）",
                        self.session_tracker.accumulated_editing_secs
                    );
                }
                cb(&msg, pct as f64);
            }
        }
    }

    /// 分帧初始化新创建的对话框，并同步主窗口的协作状态与主题。
    ///
    /// 每帧只推进一个对话框的一个初始化阶段（窗口 → GFX → UI），
    /// 避免在 `about_to_wait` 中单帧阻塞 900ms+。
    /// 调试钩子：`LUMINO_TEST_DIALOG=Settings` 启动后自动打开一个弹窗。
    ///
    /// Android 无法向 app 注入环境变量，改用系统属性
    /// `debug.lumino.test_dialog`（`adb shell setprop debug.lumino.test_dialog ShapeDrawer`）。
    /// 名称只解析一次：每帧 fork `getprop` 会拖垮首帧。
    ///
    /// 与现有 `LUMINO_MIXER_OPEN` 同一类用途，方便桌面/Android 自动化验证
    /// 各 DialogType 的内嵌渲染与关闭路径；只执行一次。
    pub(super) fn debug_open_env_dialog(&mut self) {
        use std::sync::atomic::{AtomicBool, Ordering};
        static OPENED: AtomicBool = AtomicBool::new(false);
        if OPENED.load(Ordering::Relaxed) {
            return;
        }
        let Some(name) = debug_dialog_name() else {
            return;
        };
        OPENED.store(true, Ordering::Relaxed);
        let dialog_type = match name.as_str() {
            "Settings" => DialogType::Settings,
            "About" => DialogType::About,
            "Help" => DialogType::Help,
            "ProjectSettings" => DialogType::ProjectSettings,
            "SaveConfirm" => DialogType::SaveConfirm,
            "History" => DialogType::History,
            "Mixer" => DialogType::Mixer,
            "CustomPrecision" => DialogType::CustomPrecision,
            "SpeedChange" => DialogType::SpeedChange,
            "BatchEdit" => DialogType::BatchEdit,
            "MemoryMonitor" => DialogType::MemoryMonitor,
            "DrawSettings" => DialogType::DrawSettings,
            "PortSoundfonts" => DialogType::PortSoundfonts,
            "RecoverTrack" => DialogType::RecoverTrack,
            "ShapeDrawer" => DialogType::ShapeDrawer,
            other => {
                tracing::warn!("LUMINO_TEST_DIALOG 未知类型: {other}");
                return;
            }
        };
        tracing::info!("LUMINO_TEST_DIALOG 打开: {:?}", dialog_type);
        match dialog_type {
            DialogType::ProjectSettings => {
                let title = self
                    .window_state
                    .window
                    .ui()
                    .root()
                    .get_project_settings_data()
                    .title;
                self.window_state
                    .dialog_manager
                    .open_project_settings(title);
            }
            DialogType::RecoverTrack => self.window_state.dialog_manager.open_recover_track(),
            DialogType::ShapeDrawer => self
                .window_state
                .dialog_manager
                .open_shape_drawer(crate::storage::config_dir().join("shapes")),
            _ => self.window_state.dialog_manager.open_dialog(dialog_type),
        }
    }

    pub(super) fn about_to_wait_init_dialogs(
        &mut self,
        event_loop: &winit::event_loop::ActiveEventLoop,
    ) {
        puffin::profile_scope!("runner_about_to_wait_dialog_init");
        // 内嵌对话框需要可变 Host；先克隆主窗口 Arc，避免同时借用
        // `WindowManager.ui` 与 `WindowManager.window`。
        let main_window = std::sync::Arc::clone(self.window_state.window.window());
        let main_ui = self.window_state.window.ui_mut();
        // 从运行时取当前主题与语言，覆盖 storage 中的缓存：设置改完到
        // `save_storage` 落盘之间可能有几帧延迟，对话框若读 storage 会拿到
        // 旧值——表现为「切了语言，新开的对话框仍是旧语言」（标题走进程级
        // `tr!` 已更新，内容却按旧语言排版）。语言取进程级当前值：设置窗口
        // 还开着时主窗口的设置副本尚未合并，同样会过期。
        let mut dialog_config = self.window_state.storage.config.get().ui.clone();
        dialog_config.theme = main_ui.root().theme().to_string();
        dialog_config.language = lumino_core::i18n::current_language();
        self.window_state
            .dialog_manager
            .process_initialization_step(event_loop, &main_window, &dialog_config, main_ui);
    }

    /// 将视频导出线程产生的预览帧转发到 VideoExport 对话框窗口。
    pub(super) fn about_to_wait_forward_video_preview(&mut self) {
        puffin::profile_scope!("runner_about_to_wait_video_preview");
        // 先收完，避免持有 rx 借用时再借 `self` 取内嵌对话框。
        let frames: Vec<(Vec<u8>, u32, u32)> = match &mut self.window_state.video_preview_rx {
            Some(rx) => {
                let mut frames = Vec::new();
                while let Ok(frame) = rx.try_recv() {
                    frames.push(frame);
                }
                frames
            }
            None => Vec::new(),
        };
        for (data, w, h) in frames {
            if let Some(ui) = self.dialog_ui_mut(DialogType::VideoExport) {
                lumino_ui::host::update_root(ui, |root| {
                    root.update_video_export_preview_frame(data, w, h);
                });
            } else {
                self.window_state
                    .dialog_manager
                    .forward_video_export_preview_frame(data, w, h);
            }
        }
    }

    /// 消费导出进度通道，按视频/音频分别转发到对话框或主窗口 UI。
    pub(super) fn about_to_wait_forward_export_progress(&mut self) {
        puffin::profile_scope!("runner_about_to_wait_export_progress");
        let messages: Vec<(String, f64, u64, f64, f64)> =
            match &mut self.window_state.export_progress_rx {
                Some(rx) => {
                    let mut messages = Vec::new();
                    while let Ok(message) = rx.try_recv() {
                        messages.push(message);
                    }
                    messages
                }
                None => Vec::new(),
            };
        for (msg, progress, total_frames, render_fps, elapsed_secs) in messages {
            {
                // 判断是视频导出还是音频导出：
                // 检查是否存在 VideoExport 对话框窗口（导出在对话框中启动，
                // 主窗口的 overlay 不会变化）
                let is_video = self
                    .window_state
                    .dialog_manager
                    .has_dialog_type(DialogType::VideoExport);
                if is_video {
                    if let Some(ui) = self.dialog_ui_mut(DialogType::VideoExport) {
                        if progress < 0.0 {
                            tracing::warn!("视频导出失败已转回内嵌对话框（保持开启）：{msg}");
                            lumino_ui::host::update_root(ui, |root| {
                                root.set_video_export_failed(msg);
                            });
                        } else if progress >= 1.0 {
                            lumino_ui::host::update_root(ui, |root| {
                                root.set_video_export_completed(elapsed_secs);
                            });
                        } else {
                            lumino_ui::host::update_root(ui, |root| {
                                root.update_video_export_progress(
                                    msg,
                                    progress,
                                    total_frames,
                                    render_fps,
                                    elapsed_secs,
                                );
                            });
                        }
                    } else if progress < 0.0 {
                        tracing::warn!("视频导出失败已转发对话框（保持开启）：{msg}");
                        self.window_state
                            .dialog_manager
                            .forward_video_export_failed(msg);
                    } else if progress >= 1.0 {
                        self.window_state
                            .dialog_manager
                            .forward_video_export_completed(elapsed_secs);
                    } else {
                        self.window_state
                            .dialog_manager
                            .forward_video_export_progress(
                                msg,
                                progress,
                                total_frames,
                                render_fps,
                                elapsed_secs,
                            );
                    }
                } else {
                    // 音频导出
                    let main_ui = self.window_state.window.ui_mut();
                    if progress < 0.0 {
                        lumino_ui::host::update_root(main_ui, |root| {
                            root.update_export_progress(msg.clone(), 0.0);
                        });
                        lumino_ui::host::update_root(main_ui, |root| {
                            root.set_export_render_failed(msg);
                        });
                        // 清理控制句柄，避免暂停状态残留
                        self.window_state.audio_export_control = None;
                    } else {
                        lumino_ui::host::update_root(main_ui, |root| {
                            root.update_export_progress(msg, progress);
                        });
                        if progress >= 1.0 {
                            lumino_ui::host::update_root(main_ui, |root| {
                                root.set_export_render_completed();
                            });
                            self.window_state.audio_export_control = None;
                        }
                    }
                }
            }
        }
    }
}

/// 解析调试弹窗名称：桌面读环境变量，Android 读系统属性。
///
/// 结果含 `None` 也缓存：`getprop` 是 fork + exec，每帧解析会让首帧抖动。
fn debug_dialog_name() -> Option<String> {
    use std::sync::OnceLock;
    static NAME: OnceLock<Option<String>> = OnceLock::new();
    NAME.get_or_init(|| {
        if let Ok(name) = std::env::var("LUMINO_TEST_DIALOG") {
            return Some(name);
        }
        #[cfg(target_os = "android")]
        {
            let output = std::process::Command::new("getprop")
                .arg("debug.lumino.test_dialog")
                .output()
                .ok()?;
            if !output.status.success() {
                return None;
            }
            let name = String::from_utf8_lossy(&output.stdout).trim().to_owned();
            (!name.is_empty()).then_some(name)
        }
        #[cfg(not(target_os = "android"))]
        {
            None
        }
    })
    .clone()
}
