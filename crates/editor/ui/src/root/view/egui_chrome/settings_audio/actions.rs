//! 音频页字段动作 → 生产 `Message`（从 `settings_audio.rs` 拆出）。

use lumino_core::storage::config::{GpuLoadDisplay, SynthBackend};
use lumino_ui_core::settings_event::OutputType;
use lumino_ui_egui::chrome::AudioField;
use lumino_ui_egui::settings::SettingsAction;

use crate::Message;
use crate::root::Root;
use crate::settings::Event;

/// 字段动作 → 生产 `Message`。
pub(crate) fn action_message(root: &Root, action: &SettingsAction) -> Option<Message> {
    Some(match action {
        SettingsAction::AudioCombo { field, index } => combo_message(root, field, index)?,
        SettingsAction::AudioSlider { field, value } => slider_message(field, value)?,
        SettingsAction::AudioText { field, value } => match field {
            AudioField::SoundfontPath => {
                Message::Settings(Event::SoundfontPathChanged(value.clone()))
            }
            AudioField::XSynthMaxVoicesCustom => {
                Message::Settings(Event::XSynthMaxVoicesCustomInput(value.clone()))
            }
            _ => return None,
        },
        SettingsAction::AudioToggle { field, checked } => toggle_message(field, checked)?,
        SettingsAction::AudioButton { field } => button_message(field)?,
        _ => return None,
    })
}

/// 下拉框动作：输出类型、引擎、音频 / MIDI 设备与 LGS 显示模式。
fn combo_message(root: &Root, field: &AudioField, index: &usize) -> Option<Message> {
    let settings = &root.settings;
    Some(match field {
        AudioField::OutputType => {
            let output = match *index {
                0 => OutputType::Builtin,
                1 => OutputType::Kdmapi,
                2 => OutputType::Maestro,
                3 => OutputType::System,
                4 => OutputType::None,
                _ => return None,
            };
            Message::Settings(Event::OutputTypeChanged(output))
        }
        AudioField::Engine => {
            let backend = if *index == 0 {
                SynthBackend::XSynth
            } else {
                SynthBackend::Lgs
            };
            Message::Settings(Event::SynthBackendChanged(backend))
        }
        AudioField::AudioOutput => {
            let name = if *index == 0 {
                String::new()
            } else {
                settings
                    .synth
                    .audio_output_devices
                    .get(index - 1)
                    .cloned()
                    .unwrap_or_default()
            };
            Message::Settings(Event::AudioOutputSelected(name))
        }
        AudioField::MidiDevice => {
            let id = settings.midi.devices.get(*index).map(|(id, _)| *id)?;
            Message::Settings(Event::DeviceSelected(id))
        }
        AudioField::WinmmOutput => {
            let id = settings.midi.winmm_outputs.get(*index).map(|(id, _)| *id)?;
            Message::Settings(Event::WinmmOutputSelected(id))
        }
        AudioField::LgsOfflineBlock => {
            let value = [512usize, 1024, 2048, 4096, 8192].get(*index)?;
            Message::Settings(Event::LgsOfflineBlockSizeChanged(*value))
        }
        AudioField::LgsSampleRate => {
            // AUD-003：下标 0 = 跟随输出设备，其余对应标准档；自定义项返回 None（不改）。
            const RATES: [u32; 6] = [44_100, 48_000, 64_000, 88_200, 96_000, 192_000];
            let rate = if *index == 0 {
                0
            } else {
                *RATES.get(index - 1)?
            };
            Message::Settings(Event::LgsSampleRateChanged(rate))
        }
        AudioField::LgsGpuLoadDisplay => {
            let mode = match index {
                0 => GpuLoadDisplay::ShortAverage,
                _ => GpuLoadDisplay::Instant,
            };
            Message::Settings(Event::GpuLoadDisplayChanged(mode))
        }
        _ => return None,
    })
}

/// 滑杆动作：缓冲、复音上限、目标比例、力度与 LGS 块大小。
fn slider_message(field: &AudioField, value: &f32) -> Option<Message> {
    Some(match field {
        AudioField::XSynthBuffer => {
            Message::Settings(Event::XSynthBufferChanged(f64::from(*value)))
        }
        AudioField::XSynthMaxVoices => {
            let voices = if *value < 0.5 {
                None
            } else {
                Some(*value as usize)
            };
            Message::Settings(Event::XSynthMaxVoicesChanged(voices))
        }
        AudioField::XSynthGlobalLimit => {
            Message::Settings(Event::XSynthGlobalVoiceLimitChanged(*value as usize))
        }
        AudioField::XSynthRatio => {
            Message::Settings(Event::XSynthVoiceTargetRatioChanged(f64::from(*value)))
        }
        AudioField::XSynthVelocity => Message::Settings(Event::VelocityFilterThresholdChanged(
            value.round().to_string(),
        )),
        AudioField::LgsBlock => {
            let size = 1usize << (*value as u32);
            Message::Settings(Event::LgsBlockSizeChanged(size))
        }
        AudioField::LgsMaxVoices => Message::Settings(Event::LgsMaxVoicesChanged(*value as usize)),
        AudioField::LgsGlobalLimit => {
            Message::Settings(Event::LgsGlobalVoiceLimitChanged(*value as usize))
        }
        AudioField::LgsVelocity => Message::Settings(Event::LgsVelocityFilterChanged(*value as u8)),
        _ => return None,
    })
}

/// 开关动作。
fn toggle_message(field: &AudioField, checked: &bool) -> Option<Message> {
    Some(match field {
        AudioField::XSynthGate => Message::Settings(Event::XSynthSoftNpsGateChanged(*checked)),
        AudioField::LgsGate => Message::Settings(Event::LgsSoftNpsGateChanged(*checked)),
        AudioField::LgsGpuBufferStatus => {
            Message::Settings(Event::GpuBufferStatusEnabledChanged(*checked))
        }
        AudioField::LgsGpuGovernorMetrics => {
            Message::Settings(Event::GpuGovernorMetricsEnabledChanged(*checked))
        }
        _ => return None,
    })
}

/// 按钮动作：设备扫描与音色库浏览。
fn button_message(field: &AudioField) -> Option<Message> {
    Some(match field {
        AudioField::ScanAudioOutputs => Message::Settings(Event::ScanAudioOutputs),
        AudioField::ScanWinmmOutputs => Message::Settings(Event::ScanWinmmOutputs),
        AudioField::ScanMidiDevices => Message::Settings(Event::ScanMidiDevices),
        AudioField::BrowseSoundfont => Message::Settings(Event::BrowseSoundfont),
        _ => return None,
    })
}
