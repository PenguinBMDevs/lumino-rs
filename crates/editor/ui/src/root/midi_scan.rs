//! MIDI 设备枚举的「请求-注入」状态（H-D1a）。
//!
//! 枚举会创建 midir / WinMM 客户端并阻塞，只能在 Runner 的后台线程执行；
//! Root 只保存两个请求位与最近一次结果快照。Runner 每帧读取请求位、在后台
//! 枚举，完成后调用 [`Root::apply_midi_devices`] / [`Root::apply_winmm_outputs`]
//! 注入主窗与所有对话框窗口。
//!
//! 为什么不在这里起线程：Root 是「窗口内 UI 组合」，迁移前它持有两个
//! `Receiver` 并由 Host 轮询；设置窗是独立 Root，扫描结果写回对话框后关窗即丢，
//! 主窗永远拿不到最新设备表。请求位是纯状态，跨窗口路由由 Runner 负责。

use std::sync::Arc;

use lumino_core::storage::config::SynthBackend;

use crate::root::Root;

/// 待执行的 MIDI 设备枚举请求。
///
/// 只表达「有人想要最新列表」，不表达「扫描中」；在途状态由 Runner 的
/// `DeviceScanService` 持有。请求位在结果注入时清除。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MidiScanRequests {
    /// WinMM 播表（输出设备）枚举
    pub winmm_outputs: bool,
    /// MIDI 输入设备枚举
    pub inputs: bool,
}

impl MidiScanRequests {
    /// 合并另一窗口的请求（主窗 OR 对话框）。
    pub fn merge(self, other: Self) -> Self {
        Self {
            winmm_outputs: self.winmm_outputs || other.winmm_outputs,
            inputs: self.inputs || other.inputs,
        }
    }

    /// 是否没有任何待执行请求。
    pub fn is_empty(self) -> bool {
        !self.winmm_outputs && !self.inputs
    }
}

impl Root {
    /// 请求枚举 WinMM 播表（输出设备），由 Runner 在后台执行。
    ///
    /// 仅对 System 后端有意义：非 System 后端直接返回（守卫，防误触发）。
    /// 请求在途时忽略重复请求；结果经 [`Root::apply_winmm_outputs`] 注入。
    pub fn request_winmm_outputs_scan(&mut self) {
        if self.settings.synth.backend != SynthBackend::System {
            tracing::debug!("WinMM 播表扫描：当前后端非 System，跳过");
            return;
        }
        if self.jobs.midi_scan_requests.winmm_outputs {
            tracing::debug!("WinMM 播表扫描已在进行中，忽略重复请求");
            return;
        }
        self.jobs.midi_scan_requests.winmm_outputs = true;
    }

    /// 请求枚举 MIDI 输入设备，由 Runner 在后台执行。
    ///
    /// 枚举会触发 midir 惰性创建，必须离开 UI 线程。未注入 API 时置空列表
    /// 并直接返回（与迁移前一致）；请求在途时忽略重复请求。
    pub fn request_midi_devices_scan(&mut self) {
        if self.midi.api.is_none() {
            tracing::debug!("MIDI 输入设备扫描：API 未注入，置空设备列表");
            self.settings.midi.devices = Vec::new();
            self.settings.midi.selected_device = None;
            return;
        }
        if self.jobs.midi_scan_requests.inputs {
            tracing::debug!("MIDI 输入设备扫描已在进行中，忽略重复请求");
            return;
        }
        self.jobs.midi_scan_requests.inputs = true;
    }

    /// 当前待执行的枚举请求（Runner 每帧读取，主窗与对话框各自持有）。
    pub fn midi_scan_requests(&self) -> MidiScanRequests {
        self.jobs.midi_scan_requests
    }

    /// 供 Runner 的枚举线程复用同一个输入 API（不新建 midir 客户端）。
    ///
    /// 输入 API 由主窗 Root 持有（录制也要用）；扫描线程只读调用
    /// `Api::inputs()`，`Arc` 克隆共享同一实例。
    pub fn midi_input_api(&self) -> Option<Arc<dyn lumino_midi_io::Api>> {
        self.midi.api.as_ref().map(Arc::clone)
    }

    /// 注入 MIDI 输入设备枚举结果（Runner 扫描完成后调用）。
    ///
    /// 返回列表或选中项是否变化（供 Host 判断是否需要置脏重绘）。已选设备
    /// 失效（拔掉 / 换端口）时回落到首个；`None` 表示无可用设备。
    pub fn apply_midi_devices(&mut self, devices: Vec<(u32, String)>) -> bool {
        self.jobs.midi_scan_requests.inputs = false;
        tracing::info!("扫描到 {} 个 MIDI 输入设备", devices.len());
        let changed = self.settings.midi.devices != devices;
        self.settings.midi.devices = devices.clone();

        let valid_selection = self
            .settings
            .midi
            .selected_device
            .is_some_and(|sel| devices.iter().any(|(id, _)| *id == sel));
        let selection_changed = if valid_selection {
            false
        } else {
            let next = devices.first().map(|(id, _)| *id);
            let changed = self.settings.midi.selected_device != next;
            self.settings.midi.selected_device = next;
            changed
        };
        changed || selection_changed
    }

    /// 注入 WinMM 播表（输出设备）枚举结果（Runner 扫描完成后调用）。
    ///
    /// 返回列表或选中项是否变化（供 Host 判断是否需要置脏重绘）。
    pub fn apply_winmm_outputs(&mut self, list: Vec<(u32, String)>) -> bool {
        self.jobs.midi_scan_requests.winmm_outputs = false;
        tracing::info!("扫描到 {} 个 WinMM 输出设备(播表)", list.len());
        let changed = self.settings.midi.winmm_outputs != list;
        self.settings.midi.winmm_outputs = list.clone();

        // 校验已选设备是否仍然有效；失效则回落到第一个（None = 使用系统默认）
        let mut selection_changed = false;
        if let Some(sel) = self.settings.midi.selected_winmm_output
            && !list.iter().any(|(id, _)| *id == sel)
        {
            self.settings.midi.selected_winmm_output = list.first().map(|(id, _)| *id);
            selection_changed = true;
        }
        changed || selection_changed
    }
}

#[cfg(test)]
mod tests;
