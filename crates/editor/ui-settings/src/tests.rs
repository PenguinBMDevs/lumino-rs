//! 设置面板单元测试

use super::*;
use lumino_core::storage::config::UiConfig;

fn panel_with_tempo(max_bpm: f64) -> SettingsPanel {
    let config = UiConfig {
        tempo_max_bpm: max_bpm,
        ..Default::default()
    };
    SettingsPanel::new(&config)
}

#[test]
fn test_tempo_max_bpm_default_from_config() {
    let panel = panel_with_tempo(512.0);
    assert_eq!(panel.editing.tempo_max_bpm, 512.0);
}

#[test]
fn test_tempo_preset_updates_value() {
    // DRAW-045：自定义输入迁到独立对话框，面板只保留生效值。
    let mut panel = panel_with_tempo(512.0);
    panel.update(Event::TempoMaxBpmChanged(2048.0));
    assert_eq!(panel.editing.tempo_max_bpm, 2048.0);
}

#[test]
fn test_tempo_custom_open_does_not_change_panel_state() {
    // 打开请求由 SettingsHandler 转成窗口事件；设置面板自身不再保存临时态。
    let mut panel = panel_with_tempo(700.0);
    panel.update(Event::TempoMaxBpmCustomOpen);
    assert_eq!(
        panel.editing.tempo_max_bpm, 700.0,
        "打开对话框不得改动当前生效值"
    );
}

// ── 兼容性设置 ──

#[test]
fn test_compat_init_from_config() {
    let config = UiConfig {
        gpu_check_on_startup: false,
        gpu_warning_suppressed: Some(true),
        domino_clipboard_enabled: true,
        ..UiConfig::default()
    };
    let panel = SettingsPanel::new(&config);
    assert!(!panel.compat.check_on_startup);
    assert!(panel.compat.warning_suppressed);
    assert!(
        panel.compat.domino_clipboard_enabled,
        "Domino 开关应镜像 UiConfig"
    );
    assert_eq!(
        panel.compat.check_state,
        lumino_message::gpu_compat_state::GpuCheckUiState::Idle
    );
}

#[test]
fn test_compat_domino_clipboard_defaults_to_disabled() {
    let panel = SettingsPanel::new(&UiConfig::default());
    assert!(
        !panel.compat.domino_clipboard_enabled,
        "Domino 剪贴板互粘开关默认应为关闭"
    );
}

#[test]
fn test_compat_events_update_switches_and_state() {
    let mut panel = panel_with_tempo(512.0);
    panel.update(Event::GpuCheckOnStartupChanged(false));
    assert!(!panel.compat.check_on_startup);
    panel.update(Event::GpuWarningSuppressedChanged(true));
    assert!(panel.compat.warning_suppressed);
    panel.update(Event::DominoClipboardEnabledChanged(true));
    assert!(panel.compat.domino_clipboard_enabled);
    panel.update(Event::DominoClipboardEnabledChanged(false));
    assert!(!panel.compat.domino_clipboard_enabled);
    panel.update(Event::RunGpuCompatibilityCheck);
    assert_eq!(
        panel.compat.check_state,
        lumino_message::gpu_compat_state::GpuCheckUiState::Idle,
        "面板不得本地置 Running：检测状态由 Runner 单点裁决后回推"
    );
    assert_eq!(
        panel.compat.retry_gate,
        lumino_message::gpu_compat_state::GpuCheckRetryGate::Ready,
        "默认门控必须为可重试"
    );
}

// ── 关于页回声洞彩蛋（UI-006）──

#[test]
fn test_default_menu_index_is_not_about() {
    // UI-006 的装填点是「菜单切到关于页」（`Event::MenuSelected(MENU_INDEX_ABOUT)`）。
    // 该设计的前提是：关于页**永远不是**设置面板的初始页——否则打字机永远不会启动。
    // 若将来有人把关于页设为默认页，这条会变红，提示必须在 `view` 路径补装填。
    let panel = SettingsPanel::new(&UiConfig::default());
    assert_ne!(
        panel.selected_menu_index, MENU_INDEX_ABOUT,
        "关于页成了初始页：回声洞打字机将永不启动，请在视图路径补装填（见 handlers/settings.rs）"
    );
    assert_eq!(panel.selected_menu_index, 0, "设置面板默认停在第一页");
}

#[test]
fn test_echo_cave_click_event_does_not_panic() {
    // 面板不持有回声洞状态（归属 `RootState`），本事件在面板侧只是穷尽匹配占位；
    // 这里守住「事件可达且不改变面板配置」这一契约。
    let mut panel = SettingsPanel::new(&UiConfig::default());
    panel.update(Event::EchoCaveClicked);
    assert_eq!(panel.selected_menu_index, 0);
}

// ── 力度颜色显示（按力度调整钢琴卷帘音符亮度）──

/// 面板初始化镜像 `UiConfig::velocity_color_enabled`（默认开启），事件可即时切换。
#[test]
fn test_velocity_color_enabled_default_and_event() {
    let panel = SettingsPanel::new(&UiConfig::default());
    assert!(panel.display.velocity_color_enabled, "力度颜色显示默认开启");

    let config = UiConfig {
        velocity_color_enabled: false,
        ..UiConfig::default()
    };
    let mut panel = SettingsPanel::new(&config);
    assert!(!panel.display.velocity_color_enabled, "必须镜像 UiConfig");

    panel.update(Event::VelocityColorEnabledChanged(true));
    assert!(panel.display.velocity_color_enabled);
}

// ── 事件列表批量选中自动适配视图（默认关闭，存在性能开销）──

/// 面板初始化镜像 `UiConfig::event_list_auto_fit_selection`（默认关闭），事件可即时切换。
#[test]
fn test_event_list_auto_fit_selection_default_and_event() {
    let panel = SettingsPanel::new(&UiConfig::default());
    assert!(
        !panel.editing.event_list_auto_fit_selection,
        "事件列表批量选中自动适配视图默认关闭"
    );

    let config = UiConfig {
        event_list_auto_fit_selection: true,
        ..UiConfig::default()
    };
    let mut panel = SettingsPanel::new(&config);
    assert!(
        panel.editing.event_list_auto_fit_selection,
        "必须镜像 UiConfig"
    );

    panel.update(Event::EventListAutoFitSelectionChanged(false));
    assert!(!panel.editing.event_list_auto_fit_selection);
}

// `MENU_INDEX_ABOUT` 的菜单表绑定校验已迁到真实消费侧
// （`lumino-ui/src/root/view/egui_chrome/dialogs.rs` 的
// `settings_labels` 单测：索引 9 必须等于「关于」）；本 crate 不再持有
// 菜单表/视图，无法在此自证。
// ── GPU 缓冲状态指示器设置 ──

/// 面板初始化镜像 UiConfig 三个指示器字段；默认（配置默认）为开/开/3 秒平均。
#[test]
fn test_gpu_status_panel_init_and_defaults() {
    let panel = SettingsPanel::new(&UiConfig::default());
    assert!(panel.synth.gpu_buffer_status_enabled, "总开关默认开");
    assert!(
        panel.synth.gpu_governor_metrics_enabled,
        "GOV/DROP 段默认开"
    );
    assert_eq!(
        panel.synth.gpu_load_display,
        lumino_core::storage::config::GpuLoadDisplay::ShortAverage,
        "LOAD 口径默认 3 秒平均"
    );

    // 配置显式关闭 / 瞬时 → 面板镜像
    let config = UiConfig {
        gpu_buffer_status_enabled: false,
        gpu_governor_metrics_enabled: false,
        gpu_load_display: lumino_core::storage::config::GpuLoadDisplay::Instant,
        ..UiConfig::default()
    };
    let panel = SettingsPanel::new(&config);
    assert!(!panel.synth.gpu_buffer_status_enabled);
    assert!(!panel.synth.gpu_governor_metrics_enabled);
    assert_eq!(
        panel.synth.gpu_load_display,
        lumino_core::storage::config::GpuLoadDisplay::Instant
    );
}

/// 事件更新三个字段（开关随时可切换、口径可切换）。
#[test]
fn test_gpu_status_events_update_fields() {
    use lumino_core::storage::config::GpuLoadDisplay;

    let mut panel = SettingsPanel::new(&UiConfig::default());
    panel.update(Event::GpuBufferStatusEnabledChanged(false));
    assert!(!panel.synth.gpu_buffer_status_enabled);
    panel.update(Event::GpuGovernorMetricsEnabledChanged(false));
    assert!(!panel.synth.gpu_governor_metrics_enabled);
    panel.update(Event::GpuLoadDisplayChanged(GpuLoadDisplay::Instant));
    assert_eq!(panel.synth.gpu_load_display, GpuLoadDisplay::Instant);
    panel.update(Event::GpuLoadDisplayChanged(GpuLoadDisplay::ShortAverage));
    assert_eq!(panel.synth.gpu_load_display, GpuLoadDisplay::ShortAverage);
}

// ── 洋葱皮渲染后端（Step 4a：加载 MIDI 后禁止切换）──

/// 面板从 `UiConfig::onion_skin_backend` 初始化后端；锁定态恒为 `false`（会话态）。
#[test]
fn test_onion_backend_init_from_config() {
    use lumino_core::storage::config::OnionSkinBackend;

    let panel = SettingsPanel::new(&UiConfig::default());
    assert_eq!(
        panel.onion_skin.backend,
        OnionSkinBackend::Gpu,
        "默认后端必须仍是 GPU（行为不变）"
    );
    assert!(!panel.onion_skin.backend_locked, "面板初始不应锁定");

    let config = UiConfig {
        onion_skin_backend: OnionSkinBackend::Cpu,
        ..UiConfig::default()
    };
    let panel = SettingsPanel::new(&config);
    assert_eq!(
        panel.onion_skin.backend,
        OnionSkinBackend::Cpu,
        "必须镜像 UiConfig 的后端选择"
    );
    assert!(
        !panel.onion_skin.backend_locked,
        "backend_locked 是会话态，不来自 UiConfig"
    );
}

/// 未锁定：切换事件生效。
#[test]
fn test_onion_backend_event_applies_when_unlocked() {
    use lumino_core::storage::config::OnionSkinBackend;

    let mut panel = SettingsPanel::new(&UiConfig::default());
    panel.update(Event::OnionSkinBackendChanged(OnionSkinBackend::Cpu));
    assert_eq!(panel.onion_skin.backend, OnionSkinBackend::Cpu);
    panel.update(Event::OnionSkinBackendChanged(OnionSkinBackend::Gpu));
    assert_eq!(panel.onion_skin.backend, OnionSkinBackend::Gpu);
}

/// 已锁定（主窗口加载 MIDI）：事件被忽略，后端保持不变。
#[test]
fn test_onion_backend_event_ignored_when_locked() {
    use lumino_core::storage::config::OnionSkinBackend;

    let mut panel = SettingsPanel::new(&UiConfig::default());
    panel.onion_skin.backend_locked = true;
    panel.update(Event::OnionSkinBackendChanged(OnionSkinBackend::Cpu));
    assert_eq!(
        panel.onion_skin.backend,
        OnionSkinBackend::Gpu,
        "锁定后不得切换后端（用户硬约束：加载 MIDI 后禁止切换）"
    );

    // 从 CPU 起步、锁定后也不得切回 GPU（锁定语义是「禁止切换」，不是单向门）
    let config = UiConfig {
        onion_skin_backend: OnionSkinBackend::Cpu,
        ..UiConfig::default()
    };
    let mut panel = SettingsPanel::new(&config);
    panel.onion_skin.backend_locked = true;
    panel.update(Event::OnionSkinBackendChanged(OnionSkinBackend::Gpu));
    assert_eq!(panel.onion_skin.backend, OnionSkinBackend::Cpu);
}

// ── LGS 采样率（AUD-003）──

#[test]
fn test_lgs_sample_rate_event_accepts_standard_values() {
    let mut panel = SettingsPanel::new(&UiConfig::default());
    panel.update(Event::LgsSampleRateChanged(96_000));
    assert_eq!(panel.synth.lgs_sample_rate, 96_000);
    panel.update(Event::LgsSampleRateChanged(0));
    assert_eq!(panel.synth.lgs_sample_rate, 0, "0 = 跟随输出设备");
}

#[test]
fn test_lgs_sample_rate_event_ignores_invalid_value() {
    let mut panel = SettingsPanel::new(&UiConfig::default());
    let before = panel.synth.lgs_sample_rate;
    panel.update(Event::LgsSampleRateChanged(12_345));
    assert_eq!(
        panel.synth.lgs_sample_rate, before,
        "非标准档必须被忽略，避免脏事件进入引擎"
    );
}

// 洋葱皮页面的锁定/未锁定渲染由 egui 侧覆盖
// （`ui-egui/tests/settings_bands.rs`：锁定 → 只读行、未锁定 → 下拉行）；
// 本 crate 只剩状态机，上面几条 `OnionSkinBackendChanged` 用例即其语义门禁。
