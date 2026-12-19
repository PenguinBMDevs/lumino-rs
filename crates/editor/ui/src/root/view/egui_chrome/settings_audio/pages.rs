//! 音频页 LGS / 系统 MIDI 行（从 `settings_audio.rs` 拆出）。

use lumino_core::i18n::Language;
use lumino_core::storage::config::GpuLoadDisplay;
use lumino_core::tr;
use lumino_ui_egui::chrome::{AudioControlModel, AudioField, AudioRowModel};

use super::{combo, load_display_name, row, slider};
use crate::root::Root;

pub(super) fn lgs_rows(
    root: &Root,
    translations: &lumino_core::i18n::SettingsTranslations,
    rows: &mut Vec<AudioRowModel>,
) {
    lgs_source_rows(root, translations, rows);
    lgs_sample_rate_rows(root, translations, rows);
    lgs_buffer_rows(root, translations, rows);
    lgs_voice_rows(root, translations, rows);
    lgs_gate_rows(root, translations, rows);
    lgs_gpu_rows(root, translations, rows);
}

/// 音色库路径与浏览入口。
fn lgs_source_rows(
    root: &Root,
    translations: &lumino_core::i18n::SettingsTranslations,
    rows: &mut Vec<AudioRowModel>,
) {
    let settings = &root.settings;
    let synth = &settings.synth;

    rows.push(row(
        AudioField::SoundfontPath,
        translations.soundfont.to_owned(),
        translations.lgs_hint.to_owned(),
        AudioControlModel::Text {
            value: synth.soundfont_path.clone(),
            placeholder: translations.soundfont_placeholder.to_owned(),
        },
        300.0,
    ));
    rows.push(row(
        AudioField::BrowseSoundfont,
        translations.browse.to_owned(),
        String::new(),
        AudioControlModel::Button,
        0.0,
    ));
}

/// 内部渲染采样率与输出设备协商率（AUD-003）。
fn lgs_sample_rate_rows(
    root: &Root,
    translations: &lumino_core::i18n::SettingsTranslations,
    rows: &mut Vec<AudioRowModel>,
) {
    const RATES: [u32; 6] = [44_100, 48_000, 64_000, 88_200, 96_000, 192_000];

    let settings = &root.settings;
    let synth = &settings.synth;

    let current = if synth.lgs_sample_rate == 0 {
        translations.lgs_sample_rate_follow_device.to_owned()
    } else {
        format!("{} Hz", synth.lgs_sample_rate)
    };
    let follow_label = match synth.device_sample_rate {
        Some(rate) => format!("{} ({rate} Hz)", translations.lgs_sample_rate_follow_device),
        None => translations.lgs_sample_rate_follow_device.to_owned(),
    };
    let mut options = Vec::with_capacity(RATES.len() + 1);
    options.push(follow_label);
    options.extend(RATES.iter().map(|rate| format!("{rate} Hz")));
    let selected = if synth.lgs_sample_rate == 0 {
        0
    } else if let Some(index) = RATES.iter().position(|rate| *rate == synth.lgs_sample_rate) {
        index + 1
    } else {
        // 手改配置的非标准档：追加为自定义项，保持显示与存储一致
        options.push(format!("{} Hz", synth.lgs_sample_rate));
        options.len() - 1
    };
    rows.push(row(
        AudioField::LgsSampleRate,
        format!("{} {current}", translations.lgs_sample_rate),
        translations.lgs_sample_rate_hint.to_owned(),
        combo(options, selected),
        200.0,
    ));

    let device_rate = match synth.device_sample_rate {
        Some(rate) => format!("{rate} Hz"),
        None => translations.lgs_device_sample_rate_unknown.to_owned(),
    };
    rows.push(row(
        AudioField::LgsDeviceRate,
        translations.lgs_device_sample_rate.to_owned(),
        translations.lgs_device_sample_rate_hint.to_owned(),
        AudioControlModel::Static {
            text: device_rate,
            dim: true,
        },
        160.0,
    ));
}

/// 实时块大小与离线导出块大小。
fn lgs_buffer_rows(
    root: &Root,
    translations: &lumino_core::i18n::SettingsTranslations,
    rows: &mut Vec<AudioRowModel>,
) {
    let settings = &root.settings;
    let synth = &settings.synth;

    let block_index = ((synth.lgs_block_size as f64).log2().round() as f32).clamp(6.0, 13.0);
    rows.push(row(
        AudioField::LgsBlock,
        format!("{}: {}", translations.lgs_buffer, synth.lgs_block_size),
        translations.lgs_buffer_hint.to_owned(),
        slider(block_index, 6.0, 13.0, 1.0),
        200.0,
    ));

    let offline_options = [512usize, 1024, 2048, 4096, 8192];
    let offline_selected = offline_options
        .iter()
        .position(|value| *value == synth.lgs_offline_block_size)
        .unwrap_or(2);
    rows.push(row(
        AudioField::LgsOfflineBlock,
        format!(
            "{}: {}",
            translations.lgs_offline_buffer, synth.lgs_offline_block_size
        ),
        translations.lgs_offline_buffer_hint.to_owned(),
        combo(
            offline_options
                .iter()
                .map(usize::to_string)
                .collect::<Vec<_>>(),
            offline_selected,
        ),
        160.0,
    ));
}

/// 每键复音与全局复音上限。
fn lgs_voice_rows(
    root: &Root,
    translations: &lumino_core::i18n::SettingsTranslations,
    rows: &mut Vec<AudioRowModel>,
) {
    let settings = &root.settings;
    let synth = &settings.synth;

    let voices = if synth.lgs_max_voices_per_key == 0 {
        tr!("不限制").to_string()
    } else {
        synth.lgs_max_voices_per_key.to_string()
    };
    rows.push(row(
        AudioField::LgsMaxVoices,
        format!("{}: {voices}", translations.max_voices),
        translations.max_voices_hint.to_owned(),
        slider(synth.lgs_max_voices_per_key as f32, 0.0, 128.0, 1.0),
        160.0,
    ));

    let global = match synth.lgs_global_voice_limit {
        None => format!(
            "{} ({})",
            translations.global_voice_limit_auto,
            lumino_core::storage::config::LGS_AUTO_MAX_VOICES
        ),
        Some(value) => value.to_string(),
    };
    rows.push(row(
        AudioField::LgsGlobalLimit,
        format!("{}: {global}", translations.global_voice_limit),
        translations.global_voice_limit_hint.to_owned(),
        slider(
            synth.lgs_global_voice_limit.unwrap_or(0) as f32,
            0.0,
            65536.0,
            1024.0,
        ),
        200.0,
    ));
}

/// 软 NPS 门限与力度过滤。
fn lgs_gate_rows(
    root: &Root,
    translations: &lumino_core::i18n::SettingsTranslations,
    rows: &mut Vec<AudioRowModel>,
) {
    let settings = &root.settings;
    let synth = &settings.synth;

    rows.push(row(
        AudioField::LgsGate,
        translations.lgs_nps_gate.to_owned(),
        translations.lgs_nps_gate_hint.to_owned(),
        AudioControlModel::Checkbox {
            checked: synth.lgs_soft_nps_gate,
        },
        0.0,
    ));
    rows.push(row(
        AudioField::LgsVelocity,
        format!(
            "{}: {}",
            translations.velocity_filter, synth.lgs_velocity_filter_threshold
        ),
        translations.velocity_filter_hint.to_owned(),
        slider(
            f32::from(synth.lgs_velocity_filter_threshold),
            0.0,
            127.0,
            1.0,
        ),
        200.0,
    ));
}

/// GPU 诊断开关与负载显示方式。
fn lgs_gpu_rows(
    root: &Root,
    translations: &lumino_core::i18n::SettingsTranslations,
    rows: &mut Vec<AudioRowModel>,
) {
    let settings = &root.settings;
    let synth = &settings.synth;

    rows.push(row(
        AudioField::LgsGpuBufferStatus,
        translations.gpu_buffer_status.to_owned(),
        translations.gpu_buffer_status_hint.to_owned(),
        AudioControlModel::Checkbox {
            checked: synth.gpu_buffer_status_enabled,
        },
        0.0,
    ));
    rows.push(row(
        AudioField::LgsGpuGovernorMetrics,
        translations.gpu_governor_metrics.to_owned(),
        translations.gpu_governor_metrics_hint.to_owned(),
        AudioControlModel::Checkbox {
            checked: synth.gpu_governor_metrics_enabled,
        },
        0.0,
    ));
    let load_options = [GpuLoadDisplay::ShortAverage, GpuLoadDisplay::Instant];
    let load_selected = load_options
        .iter()
        .position(|mode| *mode == synth.gpu_load_display)
        .unwrap_or(0);
    rows.push(row(
        AudioField::LgsGpuLoadDisplay,
        translations.gpu_load_display.to_owned(),
        translations.gpu_load_display_hint.to_owned(),
        combo(
            load_options
                .iter()
                .map(|mode| load_display_name(*mode, settings.display.language))
                .collect(),
            load_selected,
        ),
        160.0,
    ));
}

pub(super) fn system_rows(
    root: &Root,
    translations: &lumino_core::i18n::SettingsTranslations,
    rows: &mut Vec<AudioRowModel>,
) {
    let midi = &root.settings.midi;
    if midi.winmm_outputs.is_empty() {
        rows.push(row(
            AudioField::WinmmOutput,
            translations.winmm_output_device.to_owned(),
            translations.system_hint.to_owned(),
            AudioControlModel::Static {
                text: translations.winmm_no_device.to_owned(),
                dim: true,
            },
            200.0,
        ));
    } else {
        let options: Vec<String> = midi
            .winmm_outputs
            .iter()
            .map(|(_, name)| name.clone())
            .collect();
        let selected = midi
            .selected_winmm_output
            .and_then(|id| {
                midi.winmm_outputs
                    .iter()
                    .position(|(output, _)| *output == id)
            })
            .unwrap_or(0);
        rows.push(row(
            AudioField::WinmmOutput,
            translations.winmm_output_device.to_owned(),
            translations.system_hint.to_owned(),
            combo(options, selected),
            200.0,
        ));
    }
    rows.push(row(
        AudioField::ScanWinmmOutputs,
        translations.refresh.to_owned(),
        String::new(),
        AudioControlModel::Button,
        0.0,
    ));
}

/// Maestro 行：音色库、合成参数与音频设备都在 Maestro 的应用 profile 中配置。
pub(super) fn maestro_rows(
    root: &Root,
    _t: &lumino_core::i18n::SettingsTranslations,
    rows: &mut Vec<AudioRowModel>,
) {
    let (label, text) = match root.settings.display.language {
        Language::ZhCn => (
            "Maestro",
            "音色库 / 合成参数 / 音频设备由 Maestro 管理（首次打开会自动创建 dev.penguin.lumino 配置）",
        ),
        Language::EnUs => (
            "Maestro",
            "SoundFonts, synth settings and audio device are managed by Maestro (a dev.penguin.lumino profile is created on first use)",
        ),
    };
    rows.push(row(
        AudioField::MaestroHint,
        label.to_owned(),
        text.to_owned(),
        AudioControlModel::Static {
            text: String::new(),
            dim: true,
        },
        0.0,
    ));
}
