//! `UiConfig` 序列化 / 默认值契约测试。
//!
//! 独立文件：`config.rs` 已超过 600 行上限（AGENTS.md 文件长度红线），
//! 测试整体搬到同目录子模块，**不改变任何用例**。

use super::*;

/// DRAW-038：已看过的帮助 tip 必须能落盘/读回；旧配置缺字段默认为空。
#[test]
fn test_seen_help_tips_roundtrip_and_default() {
    let mut config = UiConfig {
        seen_help_tips: vec!["curve".into(), "text".into()],
        ..UiConfig::default()
    };
    let json = serde_json::to_string(&config).expect("序列化");
    let restored: UiConfig = serde_json::from_str(&json).expect("反序列化");
    assert_eq!(restored.seen_help_tips, vec!["curve", "text"]);

    config.seen_help_tips.clear();
    let mut value = serde_json::to_value(&config).expect("序列化");
    value
        .as_object_mut()
        .expect("对象")
        .remove("seen_help_tips");
    let restored: UiConfig = serde_json::from_value(value).expect("旧配置应可读");
    assert!(restored.seen_help_tips.is_empty());
}

/// REF-LGS-009：离线导出块长默认 2048；旧配置缺字段时同样回落到 2048
/// （不破坏老 `config.json`）。
#[test]
fn test_lgs_offline_block_size_default_and_legacy() {
    assert_eq!(
        UiConfig::default().lgs_offline_block_size,
        2048,
        "离线导出块长默认应为 2048"
    );

    let mut value = serde_json::to_value(UiConfig::default()).expect("UiConfig 应能序列化");
    let removed = value
        .as_object_mut()
        .expect("UiConfig 序列化结果应为 JSON 对象")
        .remove("lgs_offline_block_size");
    assert!(
        removed.is_some(),
        "默认配置应写出 lgs_offline_block_size 键"
    );

    let restored: UiConfig = serde_json::from_value(value).expect("旧配置应能反序列化");
    assert_eq!(
        restored.lgs_offline_block_size, 2048,
        "旧配置缺字段应回落到默认 2048"
    );
}

/// 旧配置（UI-010 之前写入的 `config.json`）缺少 `gpu_last_check_time`：
/// 反序列化不得失败，字段落为 `None`，由调用方按"缓存过期"处理。
#[test]
fn test_legacy_config_without_gpu_check_time_deserializes_to_none() {
    let mut value = serde_json::to_value(UiConfig::default()).expect("UiConfig 应能序列化为 JSON");
    let removed = value
        .as_object_mut()
        .expect("UiConfig 序列化结果应为 JSON 对象")
        .remove("gpu_last_check_time");
    assert!(removed.is_some(), "默认配置应写出 gpu_last_check_time 键");

    let restored: UiConfig =
        serde_json::from_value(value).expect("缺时间戳字段的旧配置应能反序列化");
    assert_eq!(
        restored.gpu_last_check_time, None,
        "旧配置缺时间戳字段应落为 None（按缓存过期处理）"
    );
}

/// 新写入的时间戳可正确往返，供启动 TTL 判定读取。
#[test]
fn test_gpu_check_time_serde_roundtrip() {
    let config = UiConfig {
        gpu_last_check_time: Some(1_700_000_000),
        ..UiConfig::default()
    };
    let json = serde_json::to_string(&config).expect("UiConfig 应能序列化");
    let restored: UiConfig = serde_json::from_str(&json).expect("UiConfig 应能反序列化");
    assert_eq!(restored.gpu_last_check_time, Some(1_700_000_000));
}

/// Domino 互粘开关默认关闭：全新配置不得为用不到的 Domino 编码付费。
#[test]
fn test_domino_clipboard_defaults_to_disabled() {
    assert!(
        !UiConfig::default().domino_clipboard_enabled,
        "Domino 剪贴板互粘开关默认应为关闭"
    );
}

/// 旧配置（UI-016 之前写入的 `config.json`）缺少 `domino_clipboard_enabled`：
/// 反序列化不得失败，字段落为 `false`（关闭），保证升级后不为 Domino 编码付费。
#[test]
fn test_legacy_config_without_domino_clipboard_deserializes_to_false() {
    let mut value = serde_json::to_value(UiConfig::default()).expect("UiConfig 应能序列化为 JSON");
    let removed = value
        .as_object_mut()
        .expect("UiConfig 序列化结果应为 JSON 对象")
        .remove("domino_clipboard_enabled");
    assert!(
        removed.is_some(),
        "默认配置应写出 domino_clipboard_enabled 键"
    );

    let restored: UiConfig =
        serde_json::from_value(value).expect("缺 Domino 开关字段的旧配置应能反序列化");
    assert!(
        !restored.domino_clipboard_enabled,
        "旧配置缺该字段应落为 false（关闭）"
    );
}

/// 开启状态可正确往返，供设置面板与持久化读取。
#[test]
fn test_domino_clipboard_serde_roundtrip() {
    let config = UiConfig {
        domino_clipboard_enabled: true,
        ..UiConfig::default()
    };
    let json = serde_json::to_string(&config).expect("UiConfig 应能序列化");
    let restored: UiConfig = serde_json::from_str(&json).expect("UiConfig 应能反序列化");
    assert!(restored.domino_clipboard_enabled);
}

/// 旧配置缺少 GPU 缓冲状态指示器字段时应回落默认
/// （总开关/GOV 段 = 开，LOAD 口径 = 3 秒平均），不得导致反序列化失败。
#[test]
fn test_legacy_config_without_gpu_status_defaults() {
    let mut value = serde_json::to_value(UiConfig::default()).expect("UiConfig 应能序列化为 JSON");
    let obj = value
        .as_object_mut()
        .expect("UiConfig 序列化结果应为 JSON 对象");
    for key in [
        "gpu_buffer_status_enabled",
        "gpu_governor_metrics_enabled",
        "gpu_load_display",
    ] {
        assert!(
            obj.remove(key).is_some(),
            "默认配置应写出 {key} 键（以便本用例验证缺字段行为）"
        );
    }

    let restored: UiConfig =
        serde_json::from_value(value).expect("缺 GPU 指示器字段的旧配置应能反序列化");
    assert!(restored.gpu_buffer_status_enabled, "缺字段应落为默认开启");
    assert!(
        restored.gpu_governor_metrics_enabled,
        "缺字段应落为默认开启"
    );
    assert_eq!(
        restored.gpu_load_display,
        GpuLoadDisplay::ShortAverage,
        "缺字段应落为 3 秒平均"
    );
}

/// LOAD 口径可正确往返（瞬时模式持久化）。
#[test]
fn test_gpu_load_display_serde_roundtrip() {
    let config = UiConfig {
        gpu_load_display: GpuLoadDisplay::Instant,
        gpu_buffer_status_enabled: false,
        ..UiConfig::default()
    };
    let json = serde_json::to_string(&config).expect("UiConfig 应能序列化");
    let restored: UiConfig = serde_json::from_str(&json).expect("UiConfig 应能反序列化");
    assert_eq!(restored.gpu_load_display, GpuLoadDisplay::Instant);
    assert!(!restored.gpu_buffer_status_enabled);
}

/// 「无面板」第一屏不透明度：默认 20%，旧配置缺字段时回填 20%。
#[test]
fn test_first_screen_opacity_default_and_legacy() {
    assert!(
        (UiConfig::default().first_screen_opacity - 0.2).abs() < f32::EPSILON,
        "第一屏不透明度默认应为 20%"
    );

    let mut value = serde_json::to_value(UiConfig::default()).expect("UiConfig 应能序列化为 JSON");
    let removed = value
        .as_object_mut()
        .expect("序列化结果应为对象")
        .remove("first_screen_opacity");
    assert!(
        removed.is_some(),
        "默认配置应写出 first_screen_opacity 字段"
    );

    let restored: UiConfig = serde_json::from_value(value).expect("缺少新字段的旧配置应能反序列化");
    assert!(
        (restored.first_screen_opacity - 0.2).abs() < f32::EPSILON,
        "旧配置缺字段应回填 20%"
    );
}

/// 力度颜色显示：默认开启（1-127 → 亮度 50-100%，保留色相与饱和度），旧配置缺字段时同样回填为开启。
#[test]
fn test_velocity_color_enabled_default_and_legacy() {
    assert!(
        UiConfig::default().velocity_color_enabled,
        "力度颜色显示默认应为开启"
    );

    let mut value = serde_json::to_value(UiConfig::default()).expect("UiConfig 应能序列化为 JSON");
    let removed = value
        .as_object_mut()
        .expect("序列化结果应为对象")
        .remove("velocity_color_enabled");
    assert!(
        removed.is_some(),
        "默认配置应写出 velocity_color_enabled 字段"
    );

    let restored: UiConfig = serde_json::from_value(value).expect("缺少新字段的旧配置应能反序列化");
    assert!(
        restored.velocity_color_enabled,
        "旧配置缺字段应按默认开启回填"
    );
}

/// 事件列表批量选中自动适配视图：默认关闭，旧配置缺字段时回填为关闭。
#[test]
fn test_event_list_auto_fit_selection_default_and_legacy() {
    assert!(
        !UiConfig::default().event_list_auto_fit_selection,
        "事件列表批量选中自动适配视图默认应为关闭"
    );

    let mut value = serde_json::to_value(UiConfig::default()).expect("UiConfig 应能序列化为 JSON");
    let removed = value
        .as_object_mut()
        .expect("序列化结果应为对象")
        .remove("event_list_auto_fit_selection");
    assert!(
        removed.is_some(),
        "默认配置应写出 event_list_auto_fit_selection 字段"
    );

    let restored: UiConfig = serde_json::from_value(value).expect("缺少新字段的旧配置应能反序列化");
    assert!(
        !restored.event_list_auto_fit_selection,
        "旧配置缺字段应按默认关闭回填"
    );
}

/// 文件菜单「最近打开」：新字段可往返；旧配置缺 `recent_files` 时落为空列表。
#[test]
fn test_recent_files_roundtrip_and_legacy_default() {
    let config = UiConfig {
        recent_files: vec![RecentFile {
            path: r"C:\Music\song.mid".to_string(),
            opened_at: 1_700_000_000,
        }],
        ..UiConfig::default()
    };
    let json = serde_json::to_string(&config).expect("序列化");
    let restored: UiConfig = serde_json::from_str(&json).expect("反序列化");
    assert_eq!(restored.recent_files, config.recent_files);

    let mut value = serde_json::to_value(UiConfig::default()).expect("序列化");
    let removed = value
        .as_object_mut()
        .expect("序列化结果应为对象")
        .remove("recent_files");
    assert!(removed.is_some(), "默认配置应写出 recent_files 字段");
    let restored: UiConfig = serde_json::from_value(value).expect("缺字段的旧配置应能反序列化");
    assert!(restored.recent_files.is_empty(), "旧配置应落为空列表");
}

/// AUD-003：LGS 默认采样率为 48 kHz 标准档；默认配置写入当前 schema 版本。
#[test]
fn test_lgs_sample_rate_default_is_standard_48k() {
    assert_eq!(UiConfig::default().lgs_sample_rate, 48_000);
    let config = Config::default();
    assert_eq!(config.schema_version, CONFIG_SCHEMA_VERSION);
    assert_eq!(config.ui.lgs_sample_rate, 48_000);
}

mod autosave;
mod onion_backend;
