//! 音频页：后端行镜像与字段动作翻译（从 `settings_page_tests.rs` 拆出）。

use super::*;
use lumino_core::storage::config::SynthBackend;
use lumino_ui_core::settings_event::OutputType;
use lumino_ui_egui::chrome::{AudioControlModel, AudioField, DialogModel, SettingsPageModel};
use lumino_ui_egui::settings::SettingsAction;

use crate::Message;

fn settings_root() -> Root {
    let theme = lumino_ui_core::Theme::TokyoNightStorm.to_string();
    let config = lumino_core::storage::config::UiConfig::default();
    Root::new_settings_dialog(&theme, &config)
}

fn settings_model(root: &mut Root) -> lumino_ui_egui::chrome::SettingsSnapshot {
    let model = root.egui_chrome_model();
    let Some(DialogModel::Settings(values)) = model.dialog else {
        panic!("已迁移页面应整窗接管");
    };
    *values
}

#[test]
fn audio_page_reflects_backend_and_maps_actions() {
    let mut root = settings_root();
    root.settings.selected_menu_index = 1;

    assert_xsynth_page(&mut root);
    assert_lgs_page(&mut root);
    assert_maestro_page(&mut root);
    assert_system_page(&mut root);
    assert_none_page(&mut root);
    assert_audio_actions(&mut root);
}
fn assert_xsynth_page(root: &mut Root) {
    // XSynth：顶层选择 + 引擎 + 设备 + 音色库 + 参数行。
    root.settings.synth.backend = SynthBackend::XSynth;
    let values = settings_model(root);
    let SettingsPageModel::Audio(page) = values.page else {
        panic!("第 1 页应为音频");
    };
    let fields: Vec<AudioField> = page.rows.iter().map(|row| row.field).collect();
    for field in [
        AudioField::OutputType,
        AudioField::Engine,
        AudioField::MidiDevice,
        AudioField::ScanMidiDevices,
        AudioField::SoundfontPath,
        AudioField::XSynthBuffer,
        AudioField::XSynthMaxVoices,
        AudioField::XSynthGlobalLimit,
        AudioField::XSynthRatio,
        AudioField::XSynthGate,
        AudioField::XSynthVelocity,
    ] {
        assert!(fields.contains(&field), "XSynth 页缺少 {field:?}");
    }
    assert!(!page.title.is_empty());
}

fn assert_lgs_page(root: &mut Root) {
    // LGS：块大小 / 离线块 / GPU 指标。
    root.settings.synth.backend = SynthBackend::Lgs;
    let values = settings_model(root);
    let SettingsPageModel::Audio(page) = values.page else {
        panic!("音频页");
    };
    let fields: Vec<AudioField> = page.rows.iter().map(|row| row.field).collect();
    for field in [
        AudioField::LgsBlock,
        AudioField::LgsOfflineBlock,
        AudioField::LgsMaxVoices,
        AudioField::LgsGlobalLimit,
        AudioField::LgsGate,
        AudioField::LgsGpuBufferStatus,
        AudioField::LgsGpuGovernorMetrics,
        AudioField::LgsGpuLoadDisplay,
    ] {
        assert!(fields.contains(&field), "LGS 页缺少 {field:?}");
    }
}

fn assert_maestro_page(root: &mut Root) {
    // Maestro：只显示说明行，不显示音色库/音频设备行（由 Maestro profile 管理）。
    root.settings.synth.backend = SynthBackend::Maestro;
    let values = settings_model(root);
    let SettingsPageModel::Audio(page) = values.page else {
        panic!("音频页");
    };
    let fields: Vec<AudioField> = page.rows.iter().map(|row| row.field).collect();
    assert!(
        fields.contains(&AudioField::MaestroHint),
        "Maestro 页缺少说明行"
    );
    assert!(
        !fields.contains(&AudioField::SoundfontPath),
        "Maestro 页不应显示 Lumino 音色库路径"
    );
}

fn assert_system_page(root: &mut Root) {
    // System：WinMM 输出。
    root.settings.synth.backend = SynthBackend::System;
    let values = settings_model(root);
    let SettingsPageModel::Audio(page) = values.page else {
        panic!("音频页");
    };
    assert!(
        page.rows
            .iter()
            .any(|row| row.field == AudioField::WinmmOutput),
        "系统 MIDI 页应有 WinMM 输出选择"
    );
}

fn assert_none_page(root: &mut Root) {
    // None：只保留顶层输出类型选择（禁用所有播放输出），不显示后端专属行。
    root.settings.synth.backend = SynthBackend::None;
    let values = settings_model(root);
    let SettingsPageModel::Audio(page) = values.page else {
        panic!("音频页");
    };
    let fields: Vec<AudioField> = page.rows.iter().map(|row| row.field).collect();
    assert!(fields.contains(&AudioField::OutputType));
    assert!(!fields.contains(&AudioField::SoundfontPath));
    assert!(!fields.contains(&AudioField::Engine));
    assert!(!fields.contains(&AudioField::WinmmOutput));
    assert!(!fields.contains(&AudioField::MaestroHint));
    let row = page
        .rows
        .iter()
        .find(|row| row.field == AudioField::OutputType)
        .expect("应有输出类型行");
    match &row.control {
        AudioControlModel::Combo { options, selected } => {
            assert_eq!(options.len(), 5, "输出类型含 无 (None) 共 5 项");
            assert_eq!(*selected, 4, "无输出模式应选中第 5 项");
            assert!(
                options[4].contains("None"),
                "无输出项文案应包含 None: {}",
                options[4]
            );
        }
        other => panic!("输出类型应为下拉框: {other:?}"),
    }
}

fn assert_audio_actions(root: &mut Root) {
    // 动作 → 生产 Message（AUD-009：2 = Maestro，3 = System，4 = None）。
    assert!(matches!(
        root.settings_action_message(&SettingsAction::AudioCombo {
            field: AudioField::OutputType,
            index: 2,
        }),
        Some(Message::Settings(
            crate::settings::Event::OutputTypeChanged(OutputType::Maestro)
        ))
    ));
    assert!(matches!(
        root.settings_action_message(&SettingsAction::AudioCombo {
            field: AudioField::OutputType,
            index: 3,
        }),
        Some(Message::Settings(
            crate::settings::Event::OutputTypeChanged(OutputType::System)
        ))
    ));
    assert!(matches!(
        root.settings_action_message(&SettingsAction::AudioCombo {
            field: AudioField::OutputType,
            index: 4,
        }),
        Some(Message::Settings(
            crate::settings::Event::OutputTypeChanged(OutputType::None)
        ))
    ));
    assert!(
        root.settings_action_message(&SettingsAction::AudioCombo {
            field: AudioField::OutputType,
            index: 5,
        })
        .is_none(),
        "越界输出类型下标不得映射"
    );
    assert!(matches!(
        root.settings_action_message(&SettingsAction::AudioCombo {
            field: AudioField::Engine,
            index: 1,
        }),
        Some(Message::Settings(
            crate::settings::Event::SynthBackendChanged(SynthBackend::Lgs)
        ))
    ));
    assert!(matches!(
        root.settings_action_message(&SettingsAction::AudioSlider {
            field: AudioField::XSynthBuffer,
            value: 20.0,
        }),
        Some(Message::Settings(crate::settings::Event::XSynthBufferChanged(
            value
        ))) if (value - 20.0).abs() < f64::EPSILON
    ));
    assert!(matches!(
        root.settings_action_message(&SettingsAction::AudioSlider {
            field: AudioField::LgsBlock,
            value: 10.0,
        }),
        Some(Message::Settings(
            crate::settings::Event::LgsBlockSizeChanged(1024)
        ))
    ));
    assert!(matches!(
        root.settings_action_message(&SettingsAction::AudioToggle {
            field: AudioField::XSynthGate,
            checked: true,
        }),
        Some(Message::Settings(
            crate::settings::Event::XSynthSoftNpsGateChanged(true)
        ))
    ));
    assert!(matches!(
        root.settings_action_message(&SettingsAction::AudioButton {
            field: AudioField::BrowseSoundfont,
        }),
        Some(Message::Settings(crate::settings::Event::BrowseSoundfont))
    ));
    assert!(matches!(
        root.settings_action_message(&SettingsAction::AudioButton {
            field: AudioField::ScanMidiDevices,
        }),
        Some(Message::Settings(crate::settings::Event::ScanMidiDevices))
    ));
    assert!(matches!(
        root.settings_action_message(&SettingsAction::AudioText {
            field: AudioField::SoundfontPath,
            value: "C:/sf2/demo.sf2".to_owned(),
        }),
        Some(Message::Settings(
            crate::settings::Event::SoundfontPathChanged(path)
        )) if path == "C:/sf2/demo.sf2"
    ));
}

/// AUD-003：LGS 页展示内部渲染率下拉与设备协商率只读行。
#[test]
fn lgs_page_shows_sample_rate_and_device_rate_rows() {
    let mut root = settings_root();
    root.settings.selected_menu_index = 1;
    root.settings.synth.backend = SynthBackend::Lgs;
    root.settings.synth.lgs_sample_rate = 48_000;
    root.settings.synth.device_sample_rate = Some(44_100);

    let values = settings_model(&mut root);
    let SettingsPageModel::Audio(page) = values.page else {
        panic!("第 1 页应为音频");
    };

    let sample_rate = page
        .rows
        .iter()
        .find(|row| row.field == AudioField::LgsSampleRate)
        .expect("LGS 页应有内部渲染采样率行");
    assert!(
        sample_rate.label.contains("48000 Hz"),
        "标签应回显当前内部率: {}",
        sample_rate.label
    );

    let device_rate = page
        .rows
        .iter()
        .find(|row| row.field == AudioField::LgsDeviceRate)
        .expect("LGS 页应有设备协商率只读行");
    match &device_rate.control {
        AudioControlModel::Static { text, .. } => assert_eq!(text, "44100 Hz"),
        other => panic!("设备率应为只读静态行: {other:?}"),
    }
}

/// AUD-003：下拉下标 → 采样率事件（0 = 跟随设备，其余为标准档）。
#[test]
fn lgs_sample_rate_combo_maps_standard_rates() {
    let root = settings_root();
    for (index, expected) in [
        (0usize, 0u32),
        (1, 44_100),
        (2, 48_000),
        (3, 64_000),
        (4, 88_200),
        (5, 96_000),
        (6, 192_000),
    ] {
        assert!(
            matches!(
                root.settings_action_message(&SettingsAction::AudioCombo {
                    field: AudioField::LgsSampleRate,
                    index,
                }),
                Some(Message::Settings(
                    crate::settings::Event::LgsSampleRateChanged(rate)
                )) if rate == expected
            ),
            "下标 {index} 应映射为 {expected} Hz"
        );
    }
}
