//! wgpu 适配器（选卡）统一入口：全仓生产路径共用的唯一选卡口径。
//!
//! 此前选卡口径分散在 gfx 上下文初建/重连、启动 GPU 检测、gpu-synth 与
//! ui-runtime 探针五处：只有检测与 gpu-synth 显式写了
//! `PowerPreference::HighPerformance`，主窗口走
//! `initialize_adapter_from_env_or_default`，环境变量未设置时退化为
//! `PowerPreference::None`——wgpu-core 不做排序、直接取枚举顺序第一张卡，
//! 混显笔记本上可能落到核显。本模块把口径收敛为一处：
//!
//! 1. `WGPU_ADAPTER_NAME`：按名称包含（忽略大小写）显式指定，排障 / 多卡切换用；
//! 2. 默认电源偏好 [`PowerPreference::HighPerformance`]：独立显卡优先
//!    （wgpu-core 按 `DiscreteGpu → IntegratedGpu → Other → VirtualGpu → Cpu`
//!    排序，没有独显时自动回退核显，不会硬失败）；
//!    `WGPU_POWER_PREF`（`low` / `high` / `none`）可覆盖默认偏好，便于真机 A/B。
//!
//! 重连路径额外具备「沿用原适配器身份」一级，见 [`select_reconnect_adapter`]。

use wgpu::{
    Adapter, AdapterInfo, Instance, PowerPreference, RequestAdapterError, RequestAdapterOptions,
    Surface,
};

/// 默认电源偏好：性能优先（独立显卡）。
pub const DEFAULT_POWER_PREFERENCE: PowerPreference = PowerPreference::HighPerformance;

/// 解析本次选卡使用的电源偏好：`WGPU_POWER_PREF` 覆盖 > 默认 [`DEFAULT_POWER_PREFERENCE`]。
#[must_use]
pub fn power_preference() -> PowerPreference {
    choose_power_preference(PowerPreference::from_env())
}

/// 纯函数：环境变量覆盖优先，未设置时默认性能最优（独立显卡）。
fn choose_power_preference(env_override: Option<PowerPreference>) -> PowerPreference {
    env_override.unwrap_or(DEFAULT_POWER_PREFERENCE)
}

/// 统一选卡入口（主窗口 / 浮窗 / 对话框 / 启动检测 / gpu-synth / ui-runtime 探针共用）。
///
/// 选卡顺序：`WGPU_ADAPTER_NAME` 显式指定 > 默认电源偏好（`HighPerformance`，
/// 可被 `WGPU_POWER_PREF` 覆盖）。`WGPU_ADAPTER_NAME` 未命中时不 panic，
/// 打告警并回退默认偏好（wgpu 自带 `initialize_adapter_from_env` 在未命中时会
/// `expect` panic，不能直接复用）。
///
/// # 参数
/// * `instance` — 用于选卡的 wgpu 实例（后端集合由实例自身决定）
/// * `compatible_surface` — 需要兼容的 surface；窗口路径传 `Some`，无头路径传 `None`
/// * `stage` — 日志阶段标签（写入 `选卡完成` 日志的 `stage` 字段）
///
/// # 错误
/// 仅当默认偏好路径下没有任何可用适配器时返回 [`RequestAdapterError`]。
pub async fn select_adapter(
    instance: &Instance,
    compatible_surface: Option<&Surface<'_>>,
    stage: &str,
) -> Result<Adapter, RequestAdapterError> {
    match select_by_env_name(instance, compatible_surface).await {
        EnvAdapter::Found(adapter) => {
            tracing::info!(stage, "按 WGPU_ADAPTER_NAME 选卡");
            log_adapter_selection(stage, &adapter);
            return Ok(adapter);
        }
        EnvAdapter::NotFound(desired) => {
            tracing::warn!(
                stage,
                desired = %desired,
                "选卡：WGPU_ADAPTER_NAME 指定的适配器不可用，回退默认偏好"
            );
        }
        EnvAdapter::NotSet => {}
    }

    select_by_default_preference(instance, compatible_surface, stage).await
}

/// 重连选卡：`WGPU_ADAPTER_NAME` 指定 > 原适配器身份匹配 > 默认偏好（带告警）。
///
/// 初建路径用 `compatible_surface` 把「能呈现到主窗口」作为硬约束；重连 worker
/// 没有 surface 可传，因此把约束升级为「与旧适配器同一张卡」：同会话内
/// [`wgpu::AdapterInfo`] 不会漂移，全等匹配即等价于原设备（REND-021）。
///
/// 找不到原卡时**必须留下痕迹**（消灭静默换绑），再回退默认偏好。
pub async fn select_reconnect_adapter(
    instance: &Instance,
    previous: &AdapterInfo,
) -> Result<Adapter, RequestAdapterError> {
    // ① 用户显式指定优先（与初建同源：`WGPU_ADAPTER_NAME`，重连不得覆盖）。
    match select_by_env_name(instance, None).await {
        EnvAdapter::Found(adapter) => {
            log_adapter_selection("重连（WGPU_ADAPTER_NAME 指定）", &adapter);
            return Ok(adapter);
        }
        EnvAdapter::NotFound(desired) => {
            tracing::warn!(
                desired = %desired,
                "重连选卡：WGPU_ADAPTER_NAME 指定的适配器不可用，回退默认偏好"
            );
            return select_by_default_preference(instance, None, "重连（默认偏好）").await;
        }
        EnvAdapter::NotSet => {}
    }

    // ② 原适配器身份匹配：同一张卡。
    let candidates = instance.enumerate_adapters(wgpu::Backends::all()).await;
    let infos: Vec<AdapterInfo> = candidates.iter().map(Adapter::get_info).collect();
    if let Some(index) = matching_adapter_index(&infos, previous)
        && let Some(adapter) = candidates.into_iter().nth(index)
    {
        log_adapter_selection("重连（沿用原适配器）", &adapter);
        return Ok(adapter);
    }

    // ③ 兜底：找不到原卡时留下痕迹后再回退默认偏好。
    tracing::warn!(
        previous = %previous.name,
        previous_backend = ?previous.backend,
        "重连选卡：未找到原适配器（重连无 surface 兼容约束），可能换绑到其它适配器"
    );
    select_by_default_preference(instance, None, "重连（默认偏好）").await
}

/// `WGPU_ADAPTER_NAME` 的解析结果（区分「未设置」与「设置了但没命中」）。
enum EnvAdapter {
    /// 未设置 `WGPU_ADAPTER_NAME`
    NotSet,
    /// 命中指定名称（且满足 surface 兼容约束）
    Found(Adapter),
    /// 已设置但未命中（携带原始名称用于告警）
    NotFound(String),
}

/// 按 `WGPU_ADAPTER_NAME` 选卡（名称包含匹配、忽略大小写，需满足 surface 兼容约束）。
async fn select_by_env_name(
    instance: &Instance,
    compatible_surface: Option<&Surface<'_>>,
) -> EnvAdapter {
    let Ok(desired) = std::env::var("WGPU_ADAPTER_NAME") else {
        return EnvAdapter::NotSet;
    };
    let adapters = instance.enumerate_adapters(wgpu::Backends::all()).await;
    let compatible: Vec<Adapter> = adapters
        .into_iter()
        .filter(|adapter| {
            compatible_surface.is_none_or(|surface| adapter.is_surface_supported(surface))
        })
        .collect();
    let infos: Vec<AdapterInfo> = compatible.iter().map(Adapter::get_info).collect();
    match matching_adapter_name(&infos, &desired) {
        Some(index) => match compatible.into_iter().nth(index) {
            Some(adapter) => EnvAdapter::Found(adapter),
            None => EnvAdapter::NotFound(desired),
        },
        None => EnvAdapter::NotFound(desired),
    }
}

/// 按默认电源偏好（或 `WGPU_POWER_PREF` 覆盖值）用 `request_adapter` 选卡并打日志。
async fn select_by_default_preference(
    instance: &Instance,
    compatible_surface: Option<&Surface<'_>>,
    stage: &str,
) -> Result<Adapter, RequestAdapterError> {
    let preference = power_preference();
    tracing::info!(stage, power_preference = ?preference, "按电源偏好选卡");
    let adapter = instance
        .request_adapter(&RequestAdapterOptions {
            power_preference: preference,
            force_fallback_adapter: false,
            compatible_surface,
            apply_limit_buckets: false,
        })
        .await?;
    log_adapter_selection(stage, &adapter);
    Ok(adapter)
}

/// 统一的适配器日志口径（初建、重连、检测、合成器共用，保证字段一致、可对比）。
pub(crate) fn log_adapter_selection(stage: &str, adapter: &Adapter) {
    let info = adapter.get_info();
    tracing::info!(
        stage,
        adapter = %info.name,
        backend = ?info.backend,
        device_type = ?info.device_type,
        vendor = info.vendor,
        device = info.device,
        "选卡完成"
    );
}

/// 在候选信息里找名称包含 `desired`（忽略大小写）的第一张适配器（纯函数，供单测）。
fn matching_adapter_name(candidates: &[AdapterInfo], desired: &str) -> Option<usize> {
    let needle = desired.to_lowercase();
    candidates
        .iter()
        .position(|info| info.name.to_lowercase().contains(&needle))
}

/// 在候选里找与 `previous` 相同适配器的下标（纯函数，供单测）。
///
/// 先要求 [`wgpu::AdapterInfo`] 全等（同会话内不会漂移）；再退化为
/// `(backend, vendor, device)` 三元组——名称可能带驱动后缀，但同一后端下
/// vendor/device 相同即同一型号硬件（同型号多张卡彼此等价，取首张）。
fn matching_adapter_index(candidates: &[AdapterInfo], previous: &AdapterInfo) -> Option<usize> {
    candidates
        .iter()
        .position(|info| info == previous)
        .or_else(|| {
            candidates.iter().position(|info| {
                info.backend == previous.backend
                    && info.vendor == previous.vendor
                    && info.device == previous.device
            })
        })
}

#[cfg(test)]
mod tests;
