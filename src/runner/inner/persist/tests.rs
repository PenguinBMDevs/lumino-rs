//! 配置落盘守卫的真值表测试
//!
//! 抽出独立文件的原因：`persist.rs` 已接近 600 行上限（AGENTS.md 文件长度约束），
//! 把「纯函数守卫」的用例放这里，主文件只保留实现与调用点。

use super::{RunnerInner, should_persist_language, should_persist_onion_backend};
use lumino_core::LanguagePreference;
use lumino_core::storage::config::{OnionSkinBackend, SynthBackend, UiConfig};
use lumino_ui::settings::SettingsPanel;

/// 设置保存流程的 diff 判定：面板从当前配置构造后，未改动不得产生 diff。
///
/// 这是「设置保存每帧误判 → 每帧写盘」的回归闸：`SettingsPanel::new` 必须与
/// `UiConfig` 的默认值逐字段对齐，否则一次打开设置就会触发落盘。
#[test]
fn test_config_diff_none_for_unchanged_panel() {
    let config = UiConfig::default();
    let panel = SettingsPanel::new(&config);

    let diff = RunnerInner::config_diff(&panel, &config, &config.theme, true);

    assert!(diff.is_none(), "面板与配置一致时不得触发保存");
}

/// 力度颜色显示开关变化必须进入 diff（漏接会让设置确认后不落盘、重启丢值）。
#[test]
fn test_config_diff_detects_velocity_color_toggle() {
    let config = UiConfig::default();
    let mut panel = SettingsPanel::new(&config);
    panel.display.velocity_color_enabled = !config.velocity_color_enabled;

    let diff = RunnerInner::config_diff(&panel, &config, &config.theme, false);
    assert!(diff.is_some(), "力度颜色显示开关变化必须产生 diff");
}

/// 事件列表批量选中自动适配视图开关变化必须进入 diff（漏接会导致重启丢值）。
#[test]
fn test_config_diff_detects_event_list_auto_fit_toggle() {
    let config = UiConfig::default();
    let mut panel = SettingsPanel::new(&config);
    panel.editing.event_list_auto_fit_selection = !config.event_list_auto_fit_selection;

    let diff = RunnerInner::config_diff(&panel, &config, &config.theme, false);
    assert!(diff.is_some(), "事件列表自动适配视图开关变化必须产生 diff");
}

/// 合成器后端切换必须进入 diff，并标记 `synth_changed`
#[test]
fn test_config_diff_detects_synth_backend_switch() {
    let config = UiConfig::default();
    let mut panel = SettingsPanel::new(&config);
    panel.synth.backend = SynthBackend::Lgs;

    let diff = RunnerInner::config_diff(&panel, &config, &config.theme, false)
        .expect("后端切换必须产生 diff");

    assert!(diff.synth_changed, "后端切换必须标记 synth_changed");
}

/// LGS 响度过滤阈值只在「当前或此前是 LGS」时才算变更
#[test]
fn test_config_diff_lgs_filter_requires_lgs_session() {
    let config = UiConfig {
        preferred_backend: SynthBackend::System,
        ..Default::default()
    };
    let mut panel = SettingsPanel::new(&config);
    panel.synth.lgs_velocity_filter_threshold =
        config.lgs_velocity_filter_threshold.wrapping_add(1);

    assert!(
        RunnerInner::config_diff(&panel, &config, &config.theme, false).is_none(),
        "非 LGS 会话不得因 LGS 阈值变化触发重建"
    );

    let config = UiConfig {
        preferred_backend: SynthBackend::Lgs,
        ..Default::default()
    };
    let mut panel = SettingsPanel::new(&config);
    panel.synth.lgs_velocity_filter_threshold =
        config.lgs_velocity_filter_threshold.wrapping_add(1);

    let diff = RunnerInner::config_diff(&panel, &config, &config.theme, false)
        .expect("LGS 会话下阈值变化必须产生 diff");
    assert!(diff.lgs_changed, "LGS 阈值变化必须标记 lgs_changed");
}

/// WinMM 输出设备只在 System 后端下才需要重建输出连接
#[test]
fn test_config_diff_winmm_only_for_system_backend() {
    let config = UiConfig {
        preferred_backend: SynthBackend::XSynth,
        system_output_device_id: Some(1),
        ..Default::default()
    };
    let mut panel = SettingsPanel::new(&config);
    panel.midi.selected_winmm_output = Some(2);

    assert!(
        RunnerInner::config_diff(&panel, &config, &config.theme, false).is_none(),
        "非 System 后端不得因输出设备变化触发重建"
    );

    let config = UiConfig {
        preferred_backend: SynthBackend::System,
        system_output_device_id: Some(1),
        ..Default::default()
    };
    let mut panel = SettingsPanel::new(&config);
    panel.midi.selected_winmm_output = Some(2);

    let diff = RunnerInner::config_diff(&panel, &config, &config.theme, false)
        .expect("System 后端输出设备变化必须产生 diff");
    assert!(diff.winmm_changed, "System 输出变化必须标记 winmm_changed");
}

/// 洋葱皮后端差异只在「允许落盘」时才进入 diff
#[test]
fn test_config_diff_onion_backend_requires_persist_guard() {
    let config = UiConfig::default();
    let mut panel = SettingsPanel::new(&config);
    panel.onion_skin.backend = OnionSkinBackend::Cpu;

    assert!(
        RunnerInner::config_diff(&panel, &config, &config.theme, false).is_none(),
        "锁定态下洋葱皮后端差异不得落盘"
    );
    assert!(
        RunnerInner::config_diff(&panel, &config, &config.theme, true).is_some(),
        "允许落盘时洋葱皮后端变化必须产生 diff"
    );
}

/// 语言偏好从「跟随系统」改为「固定语言」必须进入 diff
#[test]
fn test_config_diff_language_preference_change() {
    let config = UiConfig::default();
    let mut panel = SettingsPanel::new(&config);
    panel.display.language_preference = LanguagePreference::Fixed(config.language);

    let diff = RunnerInner::config_diff(&panel, &config, &config.theme, false)
        .expect("偏好变化必须产生 diff");

    assert!(diff.language_changed, "偏好变化必须标记 language_changed");
}

/// UI-020：语言落盘守卫真值表——env 来源且未改语言时不落盘，其余照常。
#[test]
fn test_should_persist_language_guard() {
    assert!(
        should_persist_language(false, false),
        "非 env 来源：照常落盘"
    );
    assert!(
        should_persist_language(false, true),
        "非 env 来源：照常落盘"
    );
    assert!(
        !should_persist_language(true, false),
        "env 来源且未改语言：不得物化（老配置场景的核心守卫）"
    );
    assert!(
        should_persist_language(true, true),
        "env 来源但用户显式改语言：照常落盘意图"
    );
}

/// 洋葱皮后端落盘守卫真值表。
///
/// 三层闸的第三层：只要「面板锁定」或「主窗口已加载真实 MIDI」任一成立就不写。
///
/// 判据是 `midi_loaded`（会话锁）而**不是**「有没有文档」：启动/新建/关闭工程都会挂
/// 一份 2 轨空白 `MidiDocument`，若按「有文档」判，空白工程里选的后端永远存不下来。
#[test]
fn test_should_persist_onion_backend_guard() {
    assert!(
        should_persist_onion_backend(false, false),
        "未锁定 + 空白工程（未加载 MIDI）：必须落盘——用户的空白工程选择要能保存"
    );
    assert!(
        !should_persist_onion_backend(true, false),
        "面板已锁定：不落盘"
    );
    assert!(
        !should_persist_onion_backend(false, true),
        "字段过期（设置对话框先开、MIDI 后载）：主窗口已加载真实 MIDI 即不落盘——兜底的核心"
    );
    assert!(
        !should_persist_onion_backend(true, true),
        "双重锁定：不落盘"
    );
}
