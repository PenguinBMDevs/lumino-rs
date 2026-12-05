//! 配置持久化管理
//!
//! RunnerInner 中与配置保存、差异检测等相关的实现。

use super::super::window_manager::WindowManager;
use super::*;

// 纯判据辅助函数拆到子模块，保持本文件 ≤600 行（REF-001）
mod helpers;
use helpers::{
    display_or_empty, parse_autosave_interval_mins, should_persist_language,
    should_persist_onion_backend,
};

struct ConfigDiff {
    synth_changed: bool,
    xsynth_changed: bool,
    audio_engine_changed: bool,
    titlebar_changed: bool,
    font_changed: bool,
    lgs_changed: bool,
    winmm_changed: bool,
    audio_output_changed: bool,
    /// 界面语言偏好或生效语言变更（UI-018：需落盘 + 重建 macOS 原生菜单）
    language_changed: bool,
}

impl RunnerInner {
    fn config_diff(
        new: &lumino_ui::settings::SettingsPanel,
        old: &lumino_core::storage::config::UiConfig,
        current_theme: &str,
        persist_onion_backend: bool,
    ) -> Option<ConfigDiff> {
        let theme_changed = current_theme != old.theme;
        let synth_changed = new.synth.backend != old.preferred_backend
            || new.synth.soundfont_path != old.soundfont_path;
        let xsynth_changed = new.synth.xsynth_buffer_ms != old.xsynth_buffer_ms
            || new.synth.xsynth_sample_rate != old.xsynth_sample_rate
            || new.synth.xsynth_threads != old.xsynth_threads
            || new.synth.xsynth_max_voices_per_key != old.xsynth_max_voices_per_key
            || new.synth.xsynth_global_voice_limit != old.xsynth_global_voice_limit
            || (new.synth.xsynth_voice_target_ratio - old.xsynth_voice_target_ratio).abs() > 1e-9
            || new.synth.xsynth_soft_nps_gate != old.xsynth_soft_nps_gate;
        let audio_engine_changed = new.synth.audio_engine != old.audio_engine;
        let titlebar_changed = new.synth.use_native_titlebar != old.use_native_titlebar;
        let font_changed = new.editing.program_font_name != old.program_font_name
            || new.editing.program_font_path != old.program_font_path;
        // LGS (GPU) 专属参数变化需要重建 GPU 合成器后端：缓冲区大小、每键最大同音数，
        // 或（仅当当前/此前为 LGS 时）专属响度过滤阈值变化（与 XSynth 全局力度过滤相互独立）。
        let lgs_changed = new.synth.lgs_block_size != old.lgs_block_size
            || new.synth.lgs_sample_rate != old.lgs_sample_rate
            || new.synth.lgs_max_voices_per_key != old.lgs_max_voices_per_key
            || new.synth.lgs_global_voice_limit != old.lgs_global_voice_limit
            || new.synth.lgs_soft_nps_gate != old.lgs_soft_nps_gate
            || (new.synth.lgs_velocity_filter_threshold != old.lgs_velocity_filter_threshold
                && (new.synth.backend == lumino_core::storage::config::SynthBackend::Lgs
                    || old.preferred_backend == lumino_core::storage::config::SynthBackend::Lgs));
        // 系统 MIDI (WinMM) 播表（输出设备）变化需要重建 System 输出连接
        let winmm_changed = new.synth.backend == lumino_core::storage::config::SynthBackend::System
            && new.midi.selected_winmm_output != old.system_output_device_id;
        // 音频播放输出设备（CPAL 音频设备）变化需要重建软件合成器（XSynth / LGS）的音频流
        let audio_output_changed =
            new.synth.selected_audio_output_device != old.audio_output_device;
        // UI-018：偏好（跟随系统 / 固定语言）与生效语言任一变化，都要落盘并重建
        // macOS 原生菜单。老配置的 `None` 偏好按 `Fixed(language)` 归一化后再比较，
        // 否则「从老配置升上来」会被误判成偏好变更。
        let language_changed = new.display.language_preference
            != old.effective_language_preference()
            || new.display.language != old.language;
        // 洋葱皮后端与其余字段的变更判据拆到 `other_settings_changed`，判据顺序不变。
        let other_changed =
            Self::other_settings_changed(new, old, language_changed, persist_onion_backend);
        if theme_changed
            || synth_changed
            || xsynth_changed
            || audio_engine_changed
            || titlebar_changed
            || font_changed
            || lgs_changed
            || winmm_changed
            || audio_output_changed
            || other_changed
        {
            Some(ConfigDiff {
                synth_changed,
                xsynth_changed,
                audio_engine_changed,
                titlebar_changed,
                font_changed,
                lgs_changed,
                winmm_changed,
                audio_output_changed,
                language_changed,
            })
        } else {
            None
        }
    }

    /// 其余编辑 / 显示 / 兼容 / 自动保存项是否有变更（`config_diff` 中 `other_changed` 的判据）。
    ///
    /// `language_changed` 由调用侧算好传入：语言判据还要比较归一化后的偏好，
    /// 不属于单纯的字段比对；洋葱皮后端则要叠加「允许落盘」守卫。
    fn other_settings_changed(
        new: &lumino_ui::settings::SettingsPanel,
        old: &lumino_core::storage::config::UiConfig,
        language_changed: bool,
        persist_onion_backend: bool,
    ) -> bool {
        // 洋葱皮后端：只有「允许落盘」时后端差异才算变更。
        // 否则锁定态下（面板值 vs 旧配置不同、但运行时保持不变）会每帧都被判成
        // 「有变更」→ 每帧 `patch` + 写盘，白白打爆磁盘。
        let onion_backend_changed =
            persist_onion_backend && new.onion_skin.backend != old.onion_skin_backend;
        language_changed
            || onion_backend_changed
            || new.editing.selection_box_mode != old.selection_box_mode
            || new.midi.velocity_filter_threshold != old.velocity_filter_threshold
            || new.editing.eraser_behavior != old.eraser_behavior
            || new.auto_scroll.fixed_position != old.auto_scroll.fixed_indicator_position
            || new.auto_scroll.page_trigger_offset != old.auto_scroll.page_trigger_offset
            || new.auto_scroll.page_return_position != old.auto_scroll.page_return_position
            || new.display.icon_hidpi != old.icon_hidpi
            || new.display.enable_256key != old.enable_256key
            || new.display.note_count_display != old.note_count_display
            || new.display.velocity_curve_style != old.velocity_curve_style
            || new.display.playback_key_colors_enabled != old.playback_key_colors_enabled
            || new.editing.track_add_behavior != old.track_add_behavior
            || new.editing.history_total_limit != old.history_total_limit
            || new.editing.history_entry_limit != old.history_entry_limit
            || new.editing.merge_window_ms != old.merge_window_ms
            || new.editing.intercept_notification_enabled != old.intercept_notification_enabled
            || new.editing.automation_line_thickness != old.automation_line_thickness
            || new.editing.tempo_max_bpm != old.tempo_max_bpm
            || new.logging.monitor_refresh_interval_ms != old.monitor_refresh_interval_ms
            || new.display.first_screen_opacity != old.first_screen_opacity
            || new.synth.gpu_buffer_status_enabled != old.gpu_buffer_status_enabled
            || new.synth.gpu_governor_metrics_enabled != old.gpu_governor_metrics_enabled
            || new.synth.gpu_load_display != old.gpu_load_display
            || new.compat.check_on_startup != old.gpu_check_on_startup
            || new.compat.domino_clipboard_enabled != old.domino_clipboard_enabled
            || new.compat.warning_suppressed != old.gpu_warning_suppressed.unwrap_or(false)
            || new.editing.autosave_enabled != old.autosave_enabled
            || parse_autosave_interval_mins(&new.editing.autosave_interval_mins)
                .is_some_and(|v| v != old.autosave_interval_mins)
    }

    fn auto_scroll_mode_changed(
        window: &WindowManager,
        old_mode: lumino_core::storage::config::AutoScrollMode,
    ) -> bool {
        window.ui().root().editor.editor_state.auto_scroll.mode != old_mode
    }

    /// 合成器后端变更：记日志并清除会话级覆盖、标记重建。
    fn apply_synth_diff(
        &mut self,
        diff: &ConfigDiff,
        old: &lumino_core::storage::config::UiConfig,
        new: &lumino_ui::settings::SettingsPanel,
    ) {
        if diff.synth_changed {
            tracing::info!(
                "合成器设置已改变: backend {} -> {}, soundfont {} -> {}",
                old.preferred_backend,
                new.synth.backend,
                display_or_empty(&old.soundfont_path),
                display_or_empty(&new.synth.soundfont_path),
            );
            // AUD-011：用户显式改合成器设置即视为「重新选择」——清除 LGS 耗尽后
            // 的会话级 CPU 覆盖，让新偏好真正生效（覆盖本身不写盘）。
            self.midi_state.midi.clear_backend_override();
            self.midi_state.midi.mark_for_reinit();
        }
    }

    /// XSynth 参数变更：记日志并标记重建。
    fn apply_xsynth_diff(
        &mut self,
        diff: &ConfigDiff,
        old: &lumino_core::storage::config::UiConfig,
        new: &lumino_ui::settings::SettingsPanel,
    ) {
        if diff.xsynth_changed {
            tracing::info!(
                "XSynth 参数已改变: buffer={:.1}ms-> {:.1}ms, sr={}-> {}, threads={}-> {}, voices={:?}-> {:?}, 全局上限={:?}-> {:?}, 软目标比例={:.3}-> {:.3}, 保险闸={}-> {}",
                old.xsynth_buffer_ms,
                new.synth.xsynth_buffer_ms,
                old.xsynth_sample_rate,
                new.synth.xsynth_sample_rate,
                old.xsynth_threads,
                new.synth.xsynth_threads,
                old.xsynth_max_voices_per_key,
                new.synth.xsynth_max_voices_per_key,
                old.xsynth_global_voice_limit,
                new.synth.xsynth_global_voice_limit,
                old.xsynth_voice_target_ratio,
                new.synth.xsynth_voice_target_ratio,
                old.xsynth_soft_nps_gate,
                new.synth.xsynth_soft_nps_gate,
            );
            self.midi_state.midi.mark_for_reinit();
        }
    }

    /// LGS (GPU) 参数变更：记日志并标记重建。
    fn apply_lgs_diff(
        &mut self,
        diff: &ConfigDiff,
        old: &lumino_core::storage::config::UiConfig,
        new: &lumino_ui::settings::SettingsPanel,
    ) {
        if diff.lgs_changed {
            tracing::info!(
                "LGS (GPU) 参数已改变: sample_rate {} -> {}, block_size {} -> {}, max_voices {} -> {}, 全局上限 {:?} -> {:?}, 防爆闸 {} -> {}, velocity_filter {} -> {}",
                lgs_sample_rate_label(old.lgs_sample_rate),
                lgs_sample_rate_label(new.synth.lgs_sample_rate),
                old.lgs_block_size,
                new.synth.lgs_block_size,
                old.lgs_max_voices_per_key,
                new.synth.lgs_max_voices_per_key,
                old.lgs_global_voice_limit,
                new.synth.lgs_global_voice_limit,
                old.lgs_soft_nps_gate,
                new.synth.lgs_soft_nps_gate,
                old.lgs_velocity_filter_threshold,
                new.synth.lgs_velocity_filter_threshold
            );
            self.midi_state.midi.mark_for_reinit();
        }
    }

    /// WinMM 播表（输出设备）变更：记日志并标记重建。
    fn apply_winmm_diff(
        &mut self,
        diff: &ConfigDiff,
        old: &lumino_core::storage::config::UiConfig,
        new: &lumino_ui::settings::SettingsPanel,
    ) {
        if diff.winmm_changed {
            tracing::info!(
                "WinMM 播表(输出设备)已改变: {:?} -> {:?}",
                old.system_output_device_id,
                new.midi.selected_winmm_output
            );
            self.midi_state.midi.mark_for_reinit();
        }
    }

    /// 音频播放输出设备变更：记日志并标记重建。
    fn apply_audio_output_diff(
        &mut self,
        diff: &ConfigDiff,
        old: &lumino_core::storage::config::UiConfig,
        new: &lumino_ui::settings::SettingsPanel,
    ) {
        if diff.audio_output_changed {
            tracing::info!(
                "音频播放输出设备已改变: {:?} -> {:?}",
                old.audio_output_device,
                new.synth.selected_audio_output_device
            );
            self.midi_state.midi.mark_for_reinit();
        }
    }

    /// 音频引擎变更：记日志并标记重建。
    fn apply_audio_engine_diff(
        &mut self,
        diff: &ConfigDiff,
        old: &lumino_core::storage::config::UiConfig,
        new: &lumino_ui::settings::SettingsPanel,
    ) {
        if diff.audio_engine_changed {
            tracing::info!(
                "音频引擎已改变: {:?} -> {:?}",
                old.audio_engine,
                new.synth.audio_engine
            );
            self.midi_state.midi.mark_for_reinit();
        }
    }

    /// 标题栏设置变更：记日志并请求窗口重启。
    fn apply_titlebar_diff(
        &mut self,
        diff: &ConfigDiff,
        old: &lumino_core::storage::config::UiConfig,
        new: &lumino_ui::settings::SettingsPanel,
    ) {
        if diff.titlebar_changed {
            tracing::info!(
                "标题栏设置已改变: native_titlebar {} -> {}",
                old.use_native_titlebar,
                new.synth.use_native_titlebar
            );
            self.window_state.needs_window_restart = true;
        }
    }

    /// 字体设置变更：记日志（egui 版立即生效，无需重启）。
    fn apply_font_diff(
        &self,
        diff: &ConfigDiff,
        old: &lumino_core::storage::config::UiConfig,
        new: &lumino_ui::settings::SettingsPanel,
    ) {
        if diff.font_changed {
            tracing::info!(
                "字体设置已改变（立即生效）: font_name {} -> {}, font_path {} -> {}",
                display_or_empty(&old.program_font_name),
                display_or_empty(&new.editing.program_font_name),
                display_or_empty(&old.program_font_path),
                display_or_empty(&new.editing.program_font_path),
            );
            // UI-001（egui 版）：字体由 `lumino_ui::font` 解析后交给
            // `lumino_ui_egui::fonts::configure`，设置应用时立即重建字体表；
            // 上一代 iced 渲染器时代「必须重启」的约束已随该层整体移除。
        }
    }

    /// 界面语言变更：记日志并（macOS）显式重建原生菜单。
    fn apply_language_diff(
        &self,
        diff: &ConfigDiff,
        old: &lumino_core::storage::config::UiConfig,
        new: &lumino_ui::settings::SettingsPanel,
    ) {
        if diff.language_changed {
            tracing::info!(
                "界面语言已改变: {} -> {}（偏好 {:?}）",
                old.language,
                new.display.language,
                new.display.language_preference,
            );
            // macOS 原生菜单是 NSMenu（由系统 NSMenu 绘制，不经 egui），启动时静态构建、语言变更后
            // 必须显式重建，否则菜单栏会停在旧语言（UI-018 缺陷 D-1）。
            #[cfg(target_os = "macos")]
            {
                let recent = self
                    .window_state
                    .storage
                    .config
                    .get()
                    .ui
                    .recent_files
                    .clone();
                if let Err(e) = crate::platform::macos::init(new.display.language, &recent) {
                    tracing::error!("重建 macOS 原生菜单失败: {:?}", e);
                }
            }
        }
    }

    /// 把主题、语言与合成器相关字段写入配置（落盘前的内存同步，第一段）。
    fn persist_synth_fields(
        &mut self,
        new: &lumino_ui::settings::SettingsPanel,
        current_theme: &str,
        language_from_env: bool,
        diff: &ConfigDiff,
    ) {
        self.window_state.storage.config.patch(|config| {
            config.ui.theme = current_theme.to_string();
            // UI-018 + UI-020：语言字段落盘守卫。环境变量（LUMINO_LANG）只影响
            // 本次启动：来源为 env 且用户本次未显式改语言时，`language` 与
            // `language_preference` 都不写——`language` 必须一并守卫：老配置
            // （preference=None）的解析会回退到该字段，单独放行仍会把 env 值
            // 带到下次启动。非 env 来源或用户显式改语言时，照常写入
            // 「跟随系统 / 固定语言」的**意图**（不写的话下次启动会退化成
            // 「老配置保留」，用户选的「跟随系统」形同虚设）。
            if should_persist_language(language_from_env, diff.language_changed) {
                config.ui.language = new.display.language;
                config.ui.language_preference = Some(new.display.language_preference);
            }
            config.ui.preferred_backend = new.synth.backend;
            config.ui.audio_engine = new.synth.audio_engine;
            config.ui.soundfont_path = new.synth.soundfont_path.clone();
            config.ui.use_native_titlebar = new.synth.use_native_titlebar;
            config.ui.program_font_name = new.editing.program_font_name.clone();
            config.ui.program_font_path = new.editing.program_font_path.clone();
            config.ui.selection_box_mode = new.editing.selection_box_mode;
            config.ui.xsynth_buffer_ms = new.synth.xsynth_buffer_ms;
            config.ui.xsynth_sample_rate = new.synth.xsynth_sample_rate;
            config.ui.xsynth_threads = new.synth.xsynth_threads;
            config.ui.xsynth_max_voices_per_key = new.synth.xsynth_max_voices_per_key;
            config.ui.xsynth_global_voice_limit = new.synth.xsynth_global_voice_limit;
            config.ui.xsynth_voice_target_ratio = new.synth.xsynth_voice_target_ratio;
            config.ui.xsynth_soft_nps_gate = new.synth.xsynth_soft_nps_gate;
            config.ui.lgs_block_size = new.synth.lgs_block_size;
            config.ui.lgs_sample_rate = new.synth.lgs_sample_rate;
            // REF-LGS-009：离线块长只影响导出，不触发实时管线重建（不进 lgs_changed）
            config.ui.lgs_offline_block_size = new.synth.lgs_offline_block_size;
            config.ui.lgs_max_voices_per_key = new.synth.lgs_max_voices_per_key;
            config.ui.lgs_global_voice_limit = new.synth.lgs_global_voice_limit;
            config.ui.lgs_soft_nps_gate = new.synth.lgs_soft_nps_gate;
            config.ui.lgs_velocity_filter_threshold = new.synth.lgs_velocity_filter_threshold;
            // GPU 指示器为纯显示项——只持久化，不进 lgs_changed（不触发后端重建）
            config.ui.gpu_buffer_status_enabled = new.synth.gpu_buffer_status_enabled;
            config.ui.gpu_governor_metrics_enabled = new.synth.gpu_governor_metrics_enabled;
            config.ui.gpu_load_display = new.synth.gpu_load_display;
        });
    }

    /// 把编辑、显示与兼容相关字段写入配置（落盘前的内存同步，第二段）。
    fn persist_editor_fields(
        &mut self,
        new: &lumino_ui::settings::SettingsPanel,
        persist_onion_backend: bool,
    ) {
        self.window_state.storage.config.patch(|config| {
            config.ui.velocity_filter_threshold = new.midi.velocity_filter_threshold;
            config.ui.eraser_behavior = new.editing.eraser_behavior;
            config.ui.auto_scroll.mode = self
                .window_state
                .window
                .ui()
                .root()
                .editor
                .editor_state
                .auto_scroll
                .mode;
            config.ui.auto_scroll.fixed_indicator_position = new.auto_scroll.fixed_position;
            config.ui.auto_scroll.page_trigger_offset = new.auto_scroll.page_trigger_offset;
            config.ui.auto_scroll.page_return_position = new.auto_scroll.page_return_position;
            config.ui.icon_hidpi = new.display.icon_hidpi;
            config.ui.enable_256key = new.display.enable_256key;
            config.ui.note_count_display = new.display.note_count_display;
            config.ui.velocity_curve_style = new.display.velocity_curve_style;
            // 洋葱皮渲染后端：锁定/有 MIDI 文档时保留旧配置（见
            // `should_persist_onion_backend`——锁定后运行时值本来也切不动）。
            if persist_onion_backend {
                config.ui.onion_skin_backend = new.onion_skin.backend;
            }
            config.ui.playback_key_colors_enabled = new.display.playback_key_colors_enabled;
            config.ui.track_add_behavior = new.editing.track_add_behavior;
            config.ui.selected_palette = new.display.selected_palette.clone();
            config.ui.history_total_limit = new.editing.history_total_limit;
            config.ui.history_entry_limit = new.editing.history_entry_limit;
            config.ui.merge_window_ms = new.editing.merge_window_ms;
            config.ui.intercept_notification_enabled = new.editing.intercept_notification_enabled;
            config.ui.automation_line_thickness = new.editing.automation_line_thickness;
            config.ui.tempo_max_bpm = new.editing.tempo_max_bpm;
            config.ui.monitor_refresh_interval_ms = new.logging.monitor_refresh_interval_ms;
            config.ui.first_screen_opacity = new.display.first_screen_opacity;
            config.ui.log_retention_count = new.logging.log_retention_count;
            config.ui.system_output_device_id = new.midi.selected_winmm_output;
            config.ui.audio_output_device = new.synth.selected_audio_output_device.clone();
            config.ui.gpu_check_on_startup = new.compat.check_on_startup;
            config.ui.domino_clipboard_enabled = new.compat.domino_clipboard_enabled;
            config.ui.gpu_warning_suppressed = Some(new.compat.warning_suppressed);
            config.ui.autosave_enabled = new.editing.autosave_enabled;
            // 间隔输入框原文非法时保留旧值（面板侧不做实时校验，落盘时统一 parse）
            if let Some(v) = parse_autosave_interval_mins(&new.editing.autosave_interval_mins) {
                config.ui.autosave_interval_mins = v;
            }
        });
    }

    pub(crate) fn save_storage(&mut self) {
        // 快照取一次：面板与配置在本次保存期间不变，克隆解掉对 `self` 的借用，
        // 让下面的逐域副作用方法可安全地 `&mut self`。
        let new = self.window_state.window.ui().settings().clone();
        // UI-020：本次启动语言是否来自环境变量（LUMINO_LANG）。
        // 排障覆盖只影响本次启动，不得被任意一次设置保存物化为「固定语言」。
        let language_from_env = self.window_state.storage.config.language_from_env();
        let old = self.window_state.storage.config.get().ui.clone();
        let current_theme = self.window_state.window.ui().root().theme().to_string();
        let auto_scroll_mode_changed =
            Self::auto_scroll_mode_changed(&self.window_state.window, old.auto_scroll.mode);
        // 「加载 MIDI 后禁止切换后端」的持久化兜底：主窗口会话是否加载过真实 MIDI
        // 才是硬事实（`Host::onion_backend_locked()` 的同一真源），面板字段
        // （`hires.backend_locked`）在「先开设置、后载 MIDI」的时序下会过期。
        // 刻意不查 `document.is_some()`——空白工程也挂着 2 轨空文档，那样会永远不落盘。
        let midi_loaded = self.window_state.window.ui().onion_backend_locked();
        let persist_onion_backend =
            should_persist_onion_backend(new.onion_skin.backend_locked, midi_loaded);
        let diff = match Self::config_diff(&new, &old, &current_theme, persist_onion_backend) {
            Some(d) => d,
            None if !auto_scroll_mode_changed => return,
            None => ConfigDiff {
                synth_changed: false,
                xsynth_changed: false,
                audio_engine_changed: false,
                titlebar_changed: false,
                font_changed: false,
                lgs_changed: false,
                winmm_changed: false,
                audio_output_changed: false,
                language_changed: false,
            },
        };
        // 逐域应用：调用顺序即原 `if diff.x` 的执行顺序，不得调整。
        self.apply_synth_diff(&diff, &old, &new);
        self.apply_xsynth_diff(&diff, &old, &new);
        self.apply_lgs_diff(&diff, &old, &new);
        self.apply_winmm_diff(&diff, &old, &new);
        self.apply_audio_output_diff(&diff, &old, &new);
        self.apply_audio_engine_diff(&diff, &old, &new);
        self.apply_titlebar_diff(&diff, &old, &new);
        self.apply_font_diff(&diff, &old, &new);
        self.apply_language_diff(&diff, &old, &new);
        if current_theme != old.theme {
            tracing::info!("主题已改变: {} -> {}", old.theme, current_theme);
        }
        self.persist_synth_fields(&new, &current_theme, language_from_env, &diff);
        self.persist_editor_fields(&new, persist_onion_backend);
        lumino_extras::palette::set_current_palette_by_name(&new.display.selected_palette);
        if let Err(e) = self.window_state.storage.config.save() {
            tracing::warn!("保存配置失败: {e}");
        }
        if let Err(e) = self.window_state.storage.ui_state.save() {
            tracing::warn!("保存UI状态失败: {e}");
        }
    }
}

/// AUD-003：LGS 采样率日志文案（0 = 跟随输出设备）。
fn lgs_sample_rate_label(rate: u32) -> String {
    if rate == lumino_core::storage::config::LGS_SAMPLE_RATE_FOLLOW_DEVICE {
        "跟随设备".to_string()
    } else {
        format!("{rate} Hz")
    }
}

/// 落盘守卫测试（独立文件，保持本文件 ≤600 行）
#[cfg(test)]
#[path = "persist/tests.rs"]
mod tests;
