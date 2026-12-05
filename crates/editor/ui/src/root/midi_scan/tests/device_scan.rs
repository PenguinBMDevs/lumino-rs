//! H-D1a：设备枚举的请求位与结果注入（Root 侧纯状态行为）。
//!
//! 枚举线程已移到 Runner；这里只覆盖 Root 的守卫、去重、写回与失效回落。

use super::common::create_root;
use lumino_core::storage::config::SynthBackend;

/// 非 System 后端：播表请求被守卫拦截。
#[test]
fn winmm_request_guard_skips_non_system_backend() {
    let mut root = create_root();
    assert_eq!(
        root.settings.synth.backend,
        SynthBackend::XSynth,
        "默认配置应为 XSynth 后端"
    );

    root.request_winmm_outputs_scan();

    assert!(
        !root.midi_scan_requests().winmm_outputs,
        "非 System 后端不得请求 WinMM 播表枚举"
    );
}

/// System 后端：请求位置位；重复请求保持幂等。
#[test]
fn winmm_request_sets_flag_for_system_backend() {
    let mut root = create_root();
    root.settings.synth.backend = SynthBackend::System;

    root.request_winmm_outputs_scan();
    assert!(
        root.midi_scan_requests().winmm_outputs,
        "System 后端应置播表请求位"
    );

    root.request_winmm_outputs_scan();
    assert!(
        root.midi_scan_requests().winmm_outputs,
        "重复请求不得清除在途请求位"
    );
}

/// 注入播表结果：列表更新 + 失效选中回落到第一个。
#[test]
fn apply_winmm_outputs_writes_back_and_falls_back_selection() {
    let mut root = create_root();
    root.settings.midi.selected_winmm_output = Some(99); // 已失效的设备
    root.request_winmm_outputs_scan();

    let changed = root.apply_winmm_outputs(vec![
        (3, "VirtualMIDISynth".to_string()),
        (5, "GS Wavetable".to_string()),
    ]);

    assert!(changed, "列表与选中项变化应上报需要重绘");
    assert!(
        !root.midi_scan_requests().winmm_outputs,
        "注入结果后应清除请求位"
    );
    assert_eq!(root.settings.midi.winmm_outputs.len(), 2);
    assert_eq!(
        root.settings.midi.selected_winmm_output,
        Some(3),
        "失效选中应回落到第一个设备"
    );
}

/// 注入输入设备结果：列表更新 + 自动选中首个。
#[test]
fn apply_midi_devices_writes_back_and_auto_selects() {
    let mut root = create_root();
    root.set_midi_api(Box::new(super::common::FakeApi));
    root.request_midi_devices_scan();
    assert!(root.settings.midi.selected_device.is_none());

    let changed = root.apply_midi_devices(vec![(7, "loopMIDI Port".to_string())]);

    assert!(changed);
    assert!(!root.midi_scan_requests().inputs, "注入结果后应清除请求位");
    assert_eq!(
        root.settings.midi.devices,
        vec![(7, "loopMIDI Port".to_string())]
    );
    assert_eq!(
        root.settings.midi.selected_device,
        Some(7),
        "应自动选中首个输入设备"
    );
}

/// 无变化时注入返回 false，避免设置页每 3 秒自动刷新都触发无意义重绘。
#[test]
fn apply_midi_devices_unchanged_reports_false() {
    let mut root = create_root();
    root.settings.midi.devices = vec![(7, "loopMIDI Port".to_string())];
    root.settings.midi.selected_device = Some(7);

    assert!(
        !root.apply_midi_devices(vec![(7, "loopMIDI Port".to_string())]),
        "列表与选中项均未变化时不应标记重绘"
    );
}

/// 已选设备消失（拔掉 / 换端口）时回落到首个可用设备。
#[test]
fn apply_midi_devices_falls_back_stale_selection() {
    let mut root = create_root();
    root.settings.midi.selected_device = Some(99);

    let changed = root.apply_midi_devices(vec![(7, "loopMIDI Port".to_string())]);

    assert!(changed, "失效回落应上报需要重绘");
    assert_eq!(
        root.settings.midi.selected_device,
        Some(7),
        "失效选中应回落到首个设备"
    );
}

/// 未注入 API：输入设备请求直接置空列表，不建立请求位。
#[test]
fn midi_devices_request_without_api_clears_list() {
    let mut root = create_root();
    root.settings.midi.devices = vec![(1, "Stale".to_string())];
    root.settings.midi.selected_device = Some(1);

    root.request_midi_devices_scan();

    assert!(!root.midi_scan_requests().inputs, "无 API 不应置请求位");
    assert!(
        root.settings.midi.devices.is_empty(),
        "无 API 时应置空设备列表"
    );
    assert!(
        root.settings.midi.selected_device.is_none(),
        "无 API 时应清除失效的设备选中项"
    );
}

/// 打开设置窗：输入设备请求位立刻置位（生产触发点）。
#[test]
fn open_settings_dialog_requests_input_scan() {
    let mut root = create_root();
    root.set_midi_api(Box::new(super::common::FakeApi));

    root.set_dialog_open(crate::state::root_state::DialogType::Settings, true);

    assert!(
        root.midi_scan_requests().inputs,
        "打开设置窗应请求 MIDI 输入设备枚举"
    );
}
