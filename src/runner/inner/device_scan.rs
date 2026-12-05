//! H-D1a：MIDI 设备枚举的「请求-注入」路由。
//!
//! 设备枚举的阻塞点在 Runner（见 [`crate::runner::device_scan`]）：Root 只置请求位，
//! 本模块每帧汇总主窗与所有对话框的请求、启动后台枚举，并在完成后把结果注入
//! 每个窗口。设置窗是独立 `Host` + 独立 `Root`，只写主窗会让设置页永远「无设备」；
//! 只写对话框则关窗即丢——所以注入必须遍历全部窗口。

use super::RunnerInner;
use lumino_ui::root::MidiScanRequests;

impl RunnerInner {
    /// 每帧一步：先收割已完成枚举并注入所有窗口，再按请求启动新枚举。
    ///
    /// 顺序不能反：注入会清除请求位，先收割可让「扫描期间新产生的请求」在同一帧
    /// 重新判断；反序会把新请求误当成在途而丢掉。
    pub(crate) fn step_midi_device_scans(&mut self) {
        self.drain_midi_device_scan_results();

        let requests = self.collect_midi_scan_requests();
        if requests.inputs && !self.midi_state.device_scan.inputs_busy() {
            // 输入 API 由主窗 Root 持有（录制共用），扫描线程复用同一个 Arc，
            // 不新建 midir 客户端。
            match self.window_state.window.ui().root().midi_input_api() {
                Some(api) => self.midi_state.device_scan.start_inputs(api),
                None => {
                    tracing::debug!("MIDI 输入设备枚举：主窗未注入 API，跳过本次请求");
                }
            }
        }
        if requests.winmm_outputs && !self.midi_state.device_scan.outputs_busy() {
            self.midi_state.device_scan.start_outputs();
        }
    }

    /// 汇总主窗与已就绪对话框的枚举请求。
    fn collect_midi_scan_requests(&self) -> MidiScanRequests {
        self.window_state
            .window
            .ui()
            .root()
            .midi_scan_requests()
            .merge(self.window_state.dialog_manager.midi_scan_requests())
    }

    /// 收割一轮结果并注入主窗 + 所有对话框。
    ///
    /// 主窗始终注入（成为权威快照，修复「设置窗扫描结果关窗即丢」）；
    /// 对话框全量注入，未渲染设备列表的 Root 只是多一份一致快照。
    fn drain_midi_device_scan_results(&mut self) {
        let Some(results) = self.midi_state.device_scan.try_finish() else {
            return;
        };

        if let Some(devices) = results.inputs {
            self.window_state
                .window
                .ui_mut()
                .apply_midi_devices(devices.clone());
            let dialogs = self
                .window_state
                .dialog_manager
                .apply_midi_devices_all(&devices);
            tracing::info!(
                "MIDI 输入设备枚举完成：{} 个设备，注入主窗 + {} 个对话框",
                devices.len(),
                dialogs
            );
        }
        if let Some(outputs) = results.outputs {
            self.window_state
                .window
                .ui_mut()
                .apply_winmm_outputs(outputs.clone());
            let dialogs = self
                .window_state
                .dialog_manager
                .apply_winmm_outputs_all(&outputs);
            tracing::info!(
                "WinMM 播表枚举完成：{} 个设备，注入主窗 + {} 个对话框",
                outputs.len(),
                dialogs
            );
        }
    }
}
