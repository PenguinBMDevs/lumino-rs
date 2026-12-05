//! MIDI 设备枚举的请求汇总与结果注入（H-D1a）。
//!
//! 设置窗是独立 `Host` + 独立 `Root`，设备枚举的请求与结果必须按窗口路由：
//! Runner 每帧汇总主窗与所有对话框的请求，扫描完成后把结果注入每个窗口。
//! 与 [`DialogManager::sync_cloud_to_dialogs`] / `apply_gpu_check_state` 同构；
//! 对话框关闭即从 `dialogs` 移除，注入自然跳过。

use lumino_ui::root::MidiScanRequests;

use super::DialogManager;

impl DialogManager {
    /// 汇总所有已就绪对话框 Root 的枚举请求。
    ///
    /// 只在设置窗打开 / 刷新时非空；未就绪的对话框在 UI 初始化时由
    /// `set_settings_dialog_open` 自行置位，无需在这里等待。
    pub fn midi_scan_requests(&self) -> MidiScanRequests {
        self.dialogs
            .values()
            .filter_map(|dialog| dialog.ui())
            .map(|ui| ui.root().midi_scan_requests())
            .fold(MidiScanRequests::default(), MidiScanRequests::merge)
    }

    /// 把 MIDI 输入设备枚举结果注入所有已就绪对话框。
    ///
    /// 返回遍历到的窗口数（供 Runner 日志）；值未变化的窗口不会重绘
    /// （由 `Host::apply_midi_devices` 内部判断）。
    pub fn apply_midi_devices_all(&mut self, devices: &[(u32, String)]) -> usize {
        let mut applied = 0;
        for dialog in self.dialogs.values_mut() {
            if let Some(ui) = dialog.ui_mut() {
                ui.apply_midi_devices(devices.to_vec());
                applied += 1;
            }
        }
        applied
    }

    /// 把 WinMM 播表枚举结果注入所有已就绪对话框。
    pub fn apply_winmm_outputs_all(&mut self, list: &[(u32, String)]) -> usize {
        let mut applied = 0;
        for dialog in self.dialogs.values_mut() {
            if let Some(ui) = dialog.ui_mut() {
                ui.apply_winmm_outputs(list.to_vec());
                applied += 1;
            }
        }
        applied
    }
}
