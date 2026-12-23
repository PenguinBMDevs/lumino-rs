//! 设置「音频」页：模型构建 + 字段动作解析。
//!
//! 页面随合成器后端变化（XSynth / LGS / 系统 MIDI）；所有文案与数值文本在这里
//! 预计算，egui 只按行模型绘制。动作按 `AudioField` 回传，再映射到生产
//! `settings::Event`（与 上一代 页面同一批事件）。

use lumino_core::i18n::{Language, settings_translations};
use lumino_core::storage::config::{GpuLoadDisplay, SynthBackend};
use lumino_core::tr;
use lumino_ui_core::settings_event::OutputType;
use lumino_ui_egui::chrome::{AudioControlModel, AudioField, AudioPageModel, AudioRowModel};

mod actions;
mod pages;

pub(super) use actions::action_message;

use crate::root::Root;

/// 构造音频页模型。
pub(super) fn page(root: &Root) -> AudioPageModel {
    let settings = &root.settings;
    let language = settings.display.language;
    let translations = settings_translations(language);
    let synth = &settings.synth;
    let mut rows: Vec<AudioRowModel> = Vec::new();

    let builtin = matches!(synth.backend, SynthBackend::XSynth | SynthBackend::Lgs);
    let output_type = match synth.backend {
        SynthBackend::Lgs | SynthBackend::XSynth => 0,
        SynthBackend::Kdmapi => 1,
        SynthBackend::Maestro => 2,
        SynthBackend::System => 3,
        SynthBackend::None => 4,
    };
    let output_hint = match synth.backend {
        SynthBackend::Maestro => match language {
            Language::ZhCn => "Maestro 模式使用独立合成器宿主，音色库/参数在 Maestro 设置中配置",
            Language::EnUs => {
                "Maestro mode uses the external synthesizer host; SoundFonts and synth settings live in Maestro"
            }
        }
        .to_owned(),
        SynthBackend::None => match language {
            Language::ZhCn => "无输出模式：禁用所有 MIDI/音频播放输出，仅保留播放时钟与可视化",
            Language::EnUs => {
                "No output: disables all MIDI and audio playback outputs; playback clock and visuals still run"
            }
        }
        .to_owned(),
        _ => translations.kdmapi_hint.to_owned(),
    };
    rows.push(row(
        AudioField::OutputType,
        translations.synthesizer.to_owned(),
        output_hint,
        combo(
            vec![
                output_type_name(OutputType::Builtin, language),
                output_type_name(OutputType::Kdmapi, language),
                output_type_name(OutputType::Maestro, language),
                output_type_name(OutputType::System, language),
                output_type_name(OutputType::None, language),
            ],
            output_type,
        ),
        200.0,
    ));

    if builtin {
        builtin_rows(root, translations, &mut rows);
    }

    midi_rows(root, translations, &mut rows);

    match synth.backend {
        SynthBackend::XSynth => xsynth_rows(root, translations, &mut rows),
        SynthBackend::Lgs => pages::lgs_rows(root, translations, &mut rows),
        SynthBackend::Maestro => pages::maestro_rows(root, translations, &mut rows),
        SynthBackend::System => pages::system_rows(root, translations, &mut rows),
        SynthBackend::None => {}
        _ => {}
    }

    AudioPageModel {
        title: translations.audio_title.to_owned(),
        rows,
    }
}

/// 内置后端（XSynth / LGS）的引擎选择与音频输出设备行。
fn builtin_rows(
    root: &Root,
    translations: &lumino_core::i18n::SettingsTranslations,
    rows: &mut Vec<AudioRowModel>,
) {
    let settings = &root.settings;
    let language = settings.display.language;
    let synth = &settings.synth;

    let engine = usize::from(synth.backend == SynthBackend::Lgs);
    rows.push(row(
        AudioField::Engine,
        translations.builtin_engine.to_owned(),
        String::new(),
        combo(
            vec![
                engine_name(SynthBackend::XSynth, language),
                engine_name(SynthBackend::Lgs, language),
            ],
            engine,
        ),
        200.0,
    ));

    audio_output_rows(root, translations, rows);

    rows.push(row(
        AudioField::ScanAudioOutputs,
        translations.refresh.to_owned(),
        String::new(),
        AudioControlModel::Button,
        0.0,
    ));
}

/// 音频播放输出设备行。
fn audio_output_rows(
    root: &Root,
    translations: &lumino_core::i18n::SettingsTranslations,
    rows: &mut Vec<AudioRowModel>,
) {
    let settings = &root.settings;
    let synth = &settings.synth;

    // 音频播放输出设备：默认项 + 扫描结果。
    if synth.audio_output_devices.is_empty() {
        rows.push(row(
            AudioField::AudioOutput,
            translations.audio_output_device.to_owned(),
            translations.audio_output_hint.to_owned(),
            AudioControlModel::Static {
                text: translations.audio_output_no_device.to_owned(),
                dim: true,
            },
            200.0,
        ));
    } else {
        let mut options = vec![translations.audio_output_default.to_owned()];
        options.extend(synth.audio_output_devices.iter().cloned());
        let selected = synth
            .selected_audio_output_device
            .as_ref()
            .and_then(|name| {
                synth
                    .audio_output_devices
                    .iter()
                    .position(|device| device == name)
                    .map(|index| index + 1)
            })
            .unwrap_or(0);
        rows.push(row(
            AudioField::AudioOutput,
            translations.audio_output_device.to_owned(),
            translations.audio_output_hint.to_owned(),
            combo(options, selected),
            200.0,
        ));
    }
}

/// MIDI 输入设备行与扫描入口。
fn midi_rows(
    root: &Root,
    translations: &lumino_core::i18n::SettingsTranslations,
    rows: &mut Vec<AudioRowModel>,
) {
    let settings = &root.settings;
    let midi = &settings.midi;

    // MIDI 输入设备。
    if midi.devices.is_empty() {
        rows.push(row(
            AudioField::MidiDevice,
            translations.midi_input_device.to_owned(),
            String::new(),
            AudioControlModel::Static {
                text: translations.no_device.to_owned(),
                dim: true,
            },
            200.0,
        ));
    } else {
        let options: Vec<String> = midi.devices.iter().map(|(_, name)| name.clone()).collect();
        let selected = midi
            .selected_device
            .and_then(|id| midi.devices.iter().position(|(device, _)| *device == id))
            .unwrap_or(0);
        rows.push(row(
            AudioField::MidiDevice,
            translations.midi_input_device.to_owned(),
            String::new(),
            combo(options, selected),
            200.0,
        ));
    }

    // 输入设备扫描是用户主动路径：设备列表为空时也必须保留刷新入口，
    // 否则首次进入设置页只能看到「无可用设备」且无法自救。
    rows.push(row(
        AudioField::ScanMidiDevices,
        translations.refresh.to_owned(),
        String::new(),
        AudioControlModel::Button,
        0.0,
    ));
}

fn xsynth_rows(
    root: &Root,
    translations: &lumino_core::i18n::SettingsTranslations,
    rows: &mut Vec<AudioRowModel>,
) {
    let settings = &root.settings;
    let synth = &settings.synth;

    rows.push(row(
        AudioField::SoundfontPath,
        translations.soundfont.to_owned(),
        translations.xsynth_hint.to_owned(),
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

    xsynth_voice_rows(root, translations, rows);

    xsynth_limit_rows(root, translations, rows);
    xsynth_gate_rows(root, translations, rows);
}

/// 缓冲延迟与每键复音上限行。
fn xsynth_voice_rows(
    root: &Root,
    translations: &lumino_core::i18n::SettingsTranslations,
    rows: &mut Vec<AudioRowModel>,
) {
    let settings = &root.settings;
    let synth = &settings.synth;

    // AUD-003：XSynth 未解耦内部采样率，明确标注「跟随设备」，避免与 LGS 混淆。
    rows.push(row(
        AudioField::XSynthSampleRate,
        translations.xsynth_sample_rate.to_owned(),
        translations.xsynth_sample_rate_hint.to_owned(),
        AudioControlModel::Static {
            text: tr!("跟随设备").to_string(),
            dim: true,
        },
        160.0,
    ));

    rows.push(row(
        AudioField::XSynthBuffer,
        format!(
            "{}: {:.1} ms",
            translations.buffer_latency, synth.xsynth_buffer_ms
        ),
        String::new(),
        slider(synth.xsynth_buffer_ms as f32, 5.0, 100.0, 1.0),
        200.0,
    ));

    let voices = match synth.xsynth_max_voices_per_key {
        None => tr!("不限制").to_string(),
        Some(value) => value.to_string(),
    };
    rows.push(row(
        AudioField::XSynthMaxVoices,
        format!("{}: {voices}", translations.max_voices),
        translations.max_voices_hint.to_owned(),
        slider(
            match synth.xsynth_max_voices_per_key {
                None => 0.0,
                Some(value) => (value as f32).clamp(0.0, 64.0),
            },
            0.0,
            64.0,
            1.0,
        ),
        160.0,
    ));
    rows.push(row(
        AudioField::XSynthMaxVoicesCustom,
        String::new(),
        String::new(),
        AudioControlModel::Text {
            value: voices,
            placeholder: tr!("0=不限制 1-128").to_string(),
        },
        80.0,
    ));
}

/// 全局复音上限与目标比例行。
fn xsynth_limit_rows(
    root: &Root,
    translations: &lumino_core::i18n::SettingsTranslations,
    rows: &mut Vec<AudioRowModel>,
) {
    let settings = &root.settings;
    let synth = &settings.synth;

    let global = match synth.xsynth_global_voice_limit {
        None => format!("{} (10000)", translations.global_voice_limit_auto),
        Some(value) => value.to_string(),
    };
    rows.push(row(
        AudioField::XSynthGlobalLimit,
        format!("{}: {global}", translations.global_voice_limit),
        translations.global_voice_limit_hint.to_owned(),
        slider(
            synth.xsynth_global_voice_limit.unwrap_or(0) as f32,
            0.0,
            20000.0,
            500.0,
        ),
        200.0,
    ));

    rows.push(row(
        AudioField::XSynthRatio,
        format!(
            "{}: {:.3}",
            translations.voice_target_ratio, synth.xsynth_voice_target_ratio
        ),
        translations.voice_target_ratio_hint.to_owned(),
        slider(
            ((synth.xsynth_voice_target_ratio * 1000.0).round() / 1000.0) as f32,
            0.50,
            0.90,
            0.001,
        ),
        200.0,
    ));
}

/// 软 NPS 门限与力度过滤行。
fn xsynth_gate_rows(
    root: &Root,
    translations: &lumino_core::i18n::SettingsTranslations,
    rows: &mut Vec<AudioRowModel>,
) {
    let settings = &root.settings;
    let synth = &settings.synth;

    rows.push(row(
        AudioField::XSynthGate,
        translations.soft_nps_gate.to_owned(),
        translations.soft_nps_gate_hint.to_owned(),
        AudioControlModel::Checkbox {
            checked: synth.xsynth_soft_nps_gate,
        },
        0.0,
    ));
    rows.push(row(
        AudioField::XSynthVelocity,
        format!(
            "{}: {}",
            translations.velocity_filter, settings.midi.velocity_filter_threshold
        ),
        translations.velocity_filter_hint.to_owned(),
        slider(
            f32::from(settings.midi.velocity_filter_threshold),
            0.0,
            127.0,
            1.0,
        ),
        200.0,
    ));
}

fn row(
    field: AudioField,
    label: String,
    hint: String,
    control: AudioControlModel,
    width: f32,
) -> AudioRowModel {
    AudioRowModel {
        field,
        label,
        hint,
        control,
        width,
    }
}

fn combo(options: Vec<String>, selected: usize) -> AudioControlModel {
    AudioControlModel::Combo { options, selected }
}

fn slider(value: f32, min: f32, max: f32, step: f64) -> AudioControlModel {
    AudioControlModel::Slider {
        value,
        min,
        max,
        step,
    }
}

fn output_type_name(output: OutputType, language: Language) -> String {
    match output {
        OutputType::Builtin => match language {
            Language::ZhCn => "内置合成器",
            Language::EnUs => "Built-in Synth",
        },
        OutputType::Kdmapi => "KDMAPI",
        OutputType::Maestro => "Maestro",
        OutputType::System => match language {
            Language::ZhCn => "系统 MIDI",
            Language::EnUs => "System MIDI",
        },
        OutputType::None => match language {
            Language::ZhCn => "无 (None)",
            Language::EnUs => "None",
        },
    }
    .to_owned()
}

fn engine_name(backend: SynthBackend, _language: Language) -> String {
    match backend {
        SynthBackend::Lgs => "LGS (GPU)",
        _ => "XSynth (Realtime)",
    }
    .to_owned()
}

fn load_display_name(mode: GpuLoadDisplay, language: Language) -> String {
    match (mode, language) {
        (GpuLoadDisplay::ShortAverage, Language::ZhCn) => "3 秒平均",
        (GpuLoadDisplay::ShortAverage, Language::EnUs) => "3s average",
        (GpuLoadDisplay::Instant, Language::ZhCn) => "瞬时",
        (GpuLoadDisplay::Instant, Language::EnUs) => "Instant",
    }
    .to_owned()
}
