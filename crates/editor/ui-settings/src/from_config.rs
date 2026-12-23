//! 各设置分组从 `UiConfig` 的构建入口。
//!
//! 从 `panel/new.rs` 抽出（把 `SettingsPanel::new` 保持在 100 行以内）：映射逻辑
//! 按**分组归属**落位，而不是按行数切三段——每个分组类型自己知道怎么从
//! `UiConfig` 构建，新增字段时改动点就在该类型的 `from_config` 里。
//!
//! 这里只做字段搬运与调色板解析，不持有分发状态；事件分发仍在 `panel/update`。

use lumino_core::storage::config::UiConfig;
use lumino_message::gpu_compat_state::{GpuCheckRetryGate, GpuCheckUiState};

use crate::{
    AutoScrollSettings, CloudSettings, CompatSettings, DisplaySettings, EditingSettings,
    LoggingSettings, MidiSettings, OnionSkinSettings, SynthSettings,
};

impl SynthSettings {
    /// 从 UI 配置构建合成器与音频输出设置。
    ///
    /// `device_sample_rate` 与 `audio_output_devices` 是**探测结果**而非配置项，
    /// 因此初始化为空，由 Runner / 设置页在探测完成后回填。
    pub(crate) fn from_config(ui_config: &UiConfig) -> Self {
        Self {
            backend: ui_config.preferred_backend,
            audio_engine: ui_config.audio_engine,
            soundfont_path: ui_config.soundfont_path.clone(),
            use_native_titlebar: ui_config.use_native_titlebar,
            xsynth_buffer_ms: ui_config.xsynth_buffer_ms,
            xsynth_sample_rate: ui_config.xsynth_sample_rate,
            xsynth_threads: ui_config.xsynth_threads,
            xsynth_max_voices_per_key: ui_config.xsynth_max_voices_per_key,
            xsynth_global_voice_limit: ui_config.xsynth_global_voice_limit,
            xsynth_voice_target_ratio: ui_config.xsynth_voice_target_ratio,
            xsynth_soft_nps_gate: ui_config.xsynth_soft_nps_gate,
            lgs_block_size: ui_config.lgs_block_size,
            lgs_sample_rate: ui_config.lgs_sample_rate,
            device_sample_rate: None,
            lgs_offline_block_size: ui_config.lgs_offline_block_size,
            lgs_max_voices_per_key: ui_config.lgs_max_voices_per_key,
            lgs_global_voice_limit: ui_config.lgs_global_voice_limit,
            lgs_soft_nps_gate: ui_config.lgs_soft_nps_gate,
            lgs_velocity_filter_threshold: ui_config.lgs_velocity_filter_threshold,
            gpu_buffer_status_enabled: ui_config.gpu_buffer_status_enabled,
            gpu_governor_metrics_enabled: ui_config.gpu_governor_metrics_enabled,
            gpu_load_display: ui_config.gpu_load_display,
            audio_output_devices: Vec::new(),
            selected_audio_output_device: ui_config.audio_output_device.clone(),
        }
    }
}

impl EditingSettings {
    /// 从 UI 配置构建编辑行为设置。
    pub(crate) fn from_config(ui_config: &UiConfig) -> Self {
        Self {
            eraser_behavior: ui_config.eraser_behavior,
            selection_box_mode: ui_config.selection_box_mode,
            program_font_name: ui_config.program_font_name.clone(),
            program_font_path: ui_config.program_font_path.clone(),
            history_total_limit: ui_config.history_total_limit,
            history_entry_limit: ui_config.history_entry_limit,
            merge_window_ms: ui_config.merge_window_ms,
            intercept_notification_enabled: ui_config.intercept_notification_enabled,
            autosave_enabled: ui_config.autosave_enabled,
            autosave_interval_mins: ui_config.autosave_interval_mins.to_string(),
            automation_line_thickness: ui_config.automation_line_thickness,
            tempo_max_bpm: ui_config.tempo_max_bpm,
            track_add_behavior: ui_config.track_add_behavior,
            event_list_auto_fit_selection: ui_config.event_list_auto_fit_selection,
        }
    }
}

impl DisplaySettings {
    /// 从 UI 配置构建显示设置，并解析调色板名称表。
    ///
    /// 调色板解析放在这里而不是调用方：`selected_palette` 与 `available_palettes`
    /// 必须来自同一次管理器查询，分散到两处会让「选中项不在可用列表里」成为可能。
    pub(crate) fn from_config(ui_config: &UiConfig) -> Self {
        let palette_mgr = &*lumino_extras::palette::PALETTE_MANAGER;
        let available_palettes = palette_mgr.names().to_vec();
        let selected_palette = if ui_config.selected_palette.is_empty() {
            palette_mgr.default().name.to_string()
        } else {
            palette_mgr
                .resolve_name(&ui_config.selected_palette)
                .to_string()
        };

        Self {
            icon_hidpi: ui_config.icon_hidpi,
            enable_256key: ui_config.enable_256key,
            note_count_display: ui_config.note_count_display,
            velocity_curve_style: ui_config.velocity_curve_style,
            velocity_color_enabled: ui_config.velocity_color_enabled,
            language: ui_config.language,
            language_preference: ui_config.effective_language_preference(),
            playback_key_colors_enabled: ui_config.playback_key_colors_enabled,
            selected_palette,
            available_palettes,
            first_screen_opacity: ui_config.first_screen_opacity,
        }
    }
}

impl AutoScrollSettings {
    /// 从 UI 配置构建自动滚动设置。
    pub(crate) fn from_config(ui_config: &UiConfig) -> Self {
        Self {
            fixed_position: ui_config.auto_scroll.fixed_indicator_position,
            page_trigger_offset: ui_config.auto_scroll.page_trigger_offset,
            page_return_position: ui_config.auto_scroll.page_return_position,
        }
    }
}

impl MidiSettings {
    /// 从 UI 配置构建 MIDI 设备设置。
    ///
    /// 设备列表与选中项是**扫描结果**而非配置项，初始化为空、由 Runner 枚举后回填。
    pub(crate) fn from_config(ui_config: &UiConfig) -> Self {
        Self {
            devices: Vec::new(),
            selected_device: None,
            velocity_filter_threshold: ui_config.velocity_filter_threshold,
            winmm_outputs: Vec::new(),
            selected_winmm_output: ui_config.system_output_device_id,
        }
    }
}

impl OnionSkinSettings {
    /// 从 UI 配置构建洋葱皮设置。
    ///
    /// `backend_locked` 是**会话态**：由主窗口通过 `set_settings_onion_backend_locked`
    /// 注入，面板自身永远从「未锁定」起步（无 MIDI 时新建面板即可切换）。
    pub(crate) fn from_config(ui_config: &UiConfig) -> Self {
        Self {
            backend: ui_config.onion_skin_backend,
            backend_locked: false,
        }
    }
}

impl LoggingSettings {
    /// 从 UI 配置构建日志与监控设置。
    pub(crate) fn from_config(ui_config: &UiConfig) -> Self {
        Self {
            log_retention_count: ui_config.log_retention_count,
            monitor_refresh_interval_ms: ui_config.monitor_refresh_interval_ms,
        }
    }
}

impl CompatSettings {
    /// 从 UI 配置构建 GPU 兼容性设置。
    ///
    /// `check_state` / `retry_gate` / `copied` 都是会话内瞬态，真源在 Runner，
    /// 面板只读展示，因此从 `Idle` / `Ready` / 未复制起步。
    pub(crate) fn from_config(ui_config: &UiConfig) -> Self {
        Self {
            check_on_startup: ui_config.gpu_check_on_startup,
            warning_suppressed: ui_config.gpu_warning_suppressed.unwrap_or(false),
            domino_clipboard_enabled: ui_config.domino_clipboard_enabled,
            check_state: GpuCheckUiState::Idle,
            retry_gate: GpuCheckRetryGate::Ready,
            copied: false,
        }
    }
}

impl CloudSettings {
    /// 云存储设置的空初始值：连接列表与提醒都由 Runner 注入。
    pub(crate) fn empty() -> Self {
        Self {
            connections: Vec::new(),
            alert: None,
        }
    }
}
