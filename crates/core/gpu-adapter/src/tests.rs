//! `lumino-gpu-adapter` 单元测试：纯函数选卡口径回归（不依赖真实 GPU）。

use super::*;

/// 构造测试用适配器信息（构造多卡场景；字段与 `wgpu::AdapterInfo` 对齐）。
fn adapter_info(name: &str, backend: wgpu::Backend, vendor: u32, device: u32) -> wgpu::AdapterInfo {
    wgpu::AdapterInfo {
        name: name.to_string(),
        vendor,
        device,
        device_type: wgpu::DeviceType::DiscreteGpu,
        device_pci_bus_id: String::new(),
        driver: String::new(),
        driver_info: String::new(),
        backend,
        subgroup_min_size: 0,
        subgroup_max_size: 0,
        transient_saves_memory: None,
        limit_bucket: None,
    }
}

/// 默认电源偏好必须是性能优先（独立显卡），不得退回 `None` 的枚举顺序第一张卡。
#[test]
fn test_default_power_preference_is_high_performance() {
    assert_eq!(
        DEFAULT_POWER_PREFERENCE,
        wgpu::PowerPreference::HighPerformance,
        "默认选卡必须性能优先（独立显卡）"
    );
    assert_eq!(
        choose_power_preference(None),
        wgpu::PowerPreference::HighPerformance,
        "未设置 WGPU_POWER_PREF 时必须回退 HighPerformance"
    );
}

/// `WGPU_POWER_PREF` 显式覆盖优先于默认偏好（含显式 `none`）。
#[test]
fn test_env_power_preference_overrides_default() {
    assert_eq!(
        choose_power_preference(Some(wgpu::PowerPreference::LowPower)),
        wgpu::PowerPreference::LowPower,
        "WGPU_POWER_PREF=low 必须覆盖默认偏好"
    );
    assert_eq!(
        choose_power_preference(Some(wgpu::PowerPreference::None)),
        wgpu::PowerPreference::None,
        "WGPU_POWER_PREF=none 是显式覆盖，不得被默认值吞掉"
    );
    assert_eq!(
        choose_power_preference(Some(wgpu::PowerPreference::HighPerformance)),
        wgpu::PowerPreference::HighPerformance
    );
}

/// 名称匹配：子串且忽略大小写，取首个命中。
#[test]
fn test_matching_adapter_name_is_case_insensitive_substring() {
    let infos = [
        adapter_info(
            "Intel(R) UHD Graphics",
            wgpu::Backend::Vulkan,
            0x8086,
            0x9a60,
        ),
        adapter_info(
            "NVIDIA GeForce RTX 4060",
            wgpu::Backend::Vulkan,
            0x10de,
            0x2882,
        ),
    ];
    assert_eq!(
        matching_adapter_name(&infos, "nvidia"),
        Some(1),
        "名称包含匹配应忽略大小写"
    );
    assert_eq!(
        matching_adapter_name(&infos, "RTX 4060"),
        Some(1),
        "子串匹配应命中完整型号"
    );
    assert_eq!(
        matching_adapter_name(&infos, "not-a-gpu"),
        None,
        "未命中应返回 None，由上层回退默认偏好"
    );
    assert_eq!(matching_adapter_name(&[], "nvidia"), None);
}

/// REND-021：重连必须选中与旧适配器相同的那张卡（iGPU + dGPU 机器上不得换绑）。
#[test]
fn test_matching_adapter_index_picks_same_card() {
    let igpu = adapter_info("Intel(R) UHD Graphics", wgpu::Backend::Dx12, 0x8086, 0x9a60);
    let dgpu = adapter_info(
        "NVIDIA GeForce RTX 4060",
        wgpu::Backend::Dx12,
        0x10de,
        0x2882,
    );
    let candidates = [igpu, dgpu.clone()];
    assert_eq!(
        matching_adapter_index(&candidates, &dgpu),
        Some(1),
        "重连必须命中旧适配器，而不是枚举顺序里的第一张卡"
    );
}

/// 只有一张卡且不是旧卡时不得瞎猜（返回 None → 由上层告警兜底）。
#[test]
fn test_matching_adapter_index_rejects_other_card() {
    let igpu = adapter_info("Intel(R) UHD Graphics", wgpu::Backend::Dx12, 0x8086, 0x9a60);
    let dgpu = adapter_info(
        "NVIDIA GeForce RTX 4060",
        wgpu::Backend::Dx12,
        0x10de,
        0x2882,
    );
    assert_eq!(matching_adapter_index(&[igpu], &dgpu), None);
}

/// 名称带驱动后缀变化时，按 (backend, vendor, device) 仍能认回同一型号硬件。
#[test]
fn test_matching_adapter_index_falls_back_to_identity_triple() {
    let previous = adapter_info("NVIDIA RTX 4060", wgpu::Backend::Dx12, 0x10de, 0x2882);
    let renamed = adapter_info(
        "NVIDIA GeForce RTX 4060 Laptop GPU",
        wgpu::Backend::Dx12,
        0x10de,
        0x2882,
    );
    assert_eq!(matching_adapter_index(&[renamed], &previous), Some(0));
}

/// 不同后端即不同适配器——即使名称/厂商/设备号相同也不得匹配。
#[test]
fn test_matching_adapter_index_requires_same_backend() {
    let previous = adapter_info("NVIDIA RTX 4060", wgpu::Backend::Dx12, 0x10de, 0x2882);
    let vulkan = adapter_info("NVIDIA RTX 4060", wgpu::Backend::Vulkan, 0x10de, 0x2882);
    assert_eq!(matching_adapter_index(&[vulkan], &previous), None);
}

/// 空枚举（设备丢失后枚举不到任何适配器）返回 None，由兜底路径负责告警。
#[test]
fn test_matching_adapter_index_empty_candidates() {
    let previous = adapter_info("NVIDIA RTX 4060", wgpu::Backend::Dx12, 0x10de, 0x2882);
    assert_eq!(matching_adapter_index(&[], &previous), None);
}
