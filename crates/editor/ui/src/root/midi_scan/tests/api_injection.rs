//! H-D1a：输入 API 注入语义（`set_midi_api` 只注入，不触发枚举）。
//!
//! omv2 等环境下 WinMM 接口可能在原生层崩溃（AV——后台线程同样杀进程），
//! 因此 `set_midi_api` 只注入 API；枚举由用户主动路径置请求位，Runner 执行。

use super::common::{FakeApi, create_root};

/// 注入 API 只保存句柄，不得触发枚举或置请求位。
#[test]
fn set_midi_api_does_not_request_device_scan() {
    let mut root = create_root();
    assert!(root.settings.midi.devices.is_empty(), "初始设备列表应为空");

    root.set_midi_api(Box::new(FakeApi));

    assert!(
        root.settings.midi.devices.is_empty(),
        "注入 API 后不得自动枚举设备（启动路径零触碰）"
    );
    assert!(
        !root.midi_scan_requests().inputs,
        "注入 API 后不得置设备枚举请求位"
    );
}

/// 注入后 `midi_input_api` 必须返回同一个共享实例（供 Runner 扫描线程复用）。
#[test]
fn midi_input_api_shares_injected_instance() {
    let mut root = create_root();
    assert!(root.midi_input_api().is_none(), "未注入时应为 None");

    root.set_midi_api(Box::new(FakeApi));

    assert!(
        root.midi_input_api().is_some(),
        "注入后应能克隆出同一个 API 句柄"
    );
}

/// 显式请求 + 结果注入：设备列表与选中项按写回规则落地。
#[test]
fn explicit_request_then_inject_writes_back() {
    let mut root = create_root();
    root.set_midi_api(Box::new(FakeApi));

    root.request_midi_devices_scan();
    assert!(root.midi_scan_requests().inputs, "显式请求应置枚举请求位");

    // 模拟 Runner 扫描完成后的注入（线程行为由 Runner 的 DeviceScanService 覆盖）。
    root.apply_midi_devices(vec![
        (7, "loopMIDI Port".to_string()),
        (9, "Fake Keyboard".to_string()),
    ]);

    assert_eq!(root.settings.midi.devices.len(), 2);
    assert_eq!(root.settings.midi.devices[0].1, "loopMIDI Port");
    assert_eq!(
        root.settings.midi.selected_device,
        Some(7),
        "应自动选中首个设备"
    );
}
