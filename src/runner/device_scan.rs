//! MIDI 设备枚举服务（H-D1a）。
//!
//! 枚举会创建 midir / WinMM 客户端并阻塞，从 `Root` 移到 Runner：本服务持有
//! 两个在飞通道，每帧 [`try_finish`](DeviceScanService::try_finish) 收割结果，
//! 由 `RunnerInner::step_midi_device_scans` 注入主窗与所有对话框。
//!
//! 线程只做「枚举 + 发送列表」；结果如何写回、写到哪些窗口属于路由，
//! 留在 RunnerInner，服务本身不依赖 UI 类型。

use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

use lumino_midi_io::{Api, ApiKind};

/// 在飞期间的轮询间隔（替代迁移前 Host 的 50ms 定时重绘）。
pub(crate) const POLL_INTERVAL: Duration = Duration::from_millis(50);

/// 设备枚举列表：(设备 id, 设备名)。
pub(crate) type DeviceList = Vec<(u32, String)>;

/// 一轮收割得到的结果；两个字段独立，可能只有一类完成。
#[derive(Debug, Default)]
pub(crate) struct DeviceScanResults {
    pub(crate) inputs: Option<DeviceList>,
    pub(crate) outputs: Option<DeviceList>,
}

/// MIDI 设备枚举在飞状态（Runner 唯一持有）。
#[derive(Debug, Default)]
pub(crate) struct DeviceScanService {
    pending_inputs: Option<Receiver<DeviceList>>,
    pending_outputs: Option<Receiver<DeviceList>>,
}

impl DeviceScanService {
    /// 输入设备枚举是否在飞。
    pub(crate) fn inputs_busy(&self) -> bool {
        self.pending_inputs.is_some()
    }

    /// WinMM 播表枚举是否在飞。
    pub(crate) fn outputs_busy(&self) -> bool {
        self.pending_outputs.is_some()
    }

    /// 是否有任一类枚举在飞。
    pub(crate) fn is_busy(&self) -> bool {
        self.inputs_busy() || self.outputs_busy()
    }

    /// 启动 MIDI 输入设备枚举（复用调用方注入的 API 实例）。
    ///
    /// 在飞时忽略重复请求；线程异常断开由 [`Self::try_finish`] 按空列表收尾。
    pub(crate) fn start_inputs(&mut self, api: Arc<dyn Api>) {
        if self.pending_inputs.is_some() {
            tracing::debug!("MIDI 输入设备枚举已在进行中，忽略重复请求");
            return;
        }
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let list: DeviceList = match api.inputs() {
                Ok(inputs) => inputs.iter().map(|d| (d.id, d.name.clone())).collect(),
                Err(e) => {
                    tracing::warn!("扫描 MIDI 输入设备失败: {}", e);
                    Vec::new()
                }
            };
            let _ = tx.send(list);
        });
        self.pending_inputs = Some(rx);
    }

    /// 启动 WinMM 播表（输出设备）枚举。
    ///
    /// 与迁移前一致：线程内新建 `System` API 再枚举，若创建失败按空列表收尾。
    pub(crate) fn start_outputs(&mut self) {
        if self.pending_outputs.is_some() {
            tracing::debug!("WinMM 播表枚举已在进行中，忽略重复请求");
            return;
        }
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let list: DeviceList = match lumino_midi_io::new_api(&ApiKind::System) {
                Ok(api) => api
                    .outputs()
                    .unwrap_or_default()
                    .iter()
                    .map(|o| (o.id, o.name.clone()))
                    .collect(),
                Err(e) => {
                    tracing::warn!("扫描 WinMM 输出设备(播表)失败: {}", e);
                    Vec::new()
                }
            };
            let _ = tx.send(list);
        });
        self.pending_outputs = Some(rx);
    }

    /// 收割已完成的结果；没有完成项时返回 `None`。
    ///
    /// 线程断开按空列表收尾（与迁移前 `Disconnected` 分支一致），
    /// 调用方照常注入，避免设备列表永久停在旧值。
    pub(crate) fn try_finish(&mut self) -> Option<DeviceScanResults> {
        let inputs = take_list(&mut self.pending_inputs, "MIDI 输入设备");
        let outputs = take_list(&mut self.pending_outputs, "WinMM 播表");
        if inputs.is_none() && outputs.is_none() {
            return None;
        }
        Some(DeviceScanResults { inputs, outputs })
    }

    /// 下一个需要唤醒轮询的时刻（在飞时为 `now + 50ms`）。
    ///
    /// 并入 `lifecycle/control_flow.rs` 的唤醒候选；空闲时不产生额外唤醒。
    pub(crate) fn next_wake(&self, now: Instant) -> Option<Instant> {
        self.is_busy().then(|| now + POLL_INTERVAL)
    }
}

/// 尝试从通道取一轮结果：空 → 继续等，断开 → 空列表收尾。
fn take_list(slot: &mut Option<Receiver<DeviceList>>, label: &str) -> Option<DeviceList> {
    let receiver = slot.as_ref()?;
    match receiver.try_recv() {
        Ok(list) => {
            *slot = None;
            Some(list)
        }
        Err(TryRecvError::Empty) => None,
        Err(TryRecvError::Disconnected) => {
            tracing::warn!("{label}扫描线程异常断开");
            *slot = None;
            Some(Vec::new())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{DeviceScanResults, DeviceScanService, POLL_INTERVAL};
    use std::time::Instant;

    /// 收到结果后清空在飞状态，且只返回完成的那一类。
    #[test]
    fn try_finish_collects_sent_inputs() {
        let mut service = DeviceScanService::default();
        let (tx, rx) = std::sync::mpsc::channel();
        service.pending_inputs = Some(rx);
        tx.send(vec![(7, "loopMIDI Port".to_string())])
            .expect("发送枚举结果");

        let results: DeviceScanResults = service.try_finish().expect("应收割到结果");
        assert_eq!(results.inputs, Some(vec![(7, "loopMIDI Port".to_string())]));
        assert!(results.outputs.is_none());
        assert!(!service.inputs_busy(), "收割后应清空输入在飞状态");
        assert!(!service.is_busy());
    }

    /// 通道未就绪时不收割，仍在飞。
    #[test]
    fn try_finish_keeps_waiting_when_empty() {
        let mut service = DeviceScanService::default();
        let (_tx, rx) = std::sync::mpsc::channel();
        service.pending_inputs = Some(rx);

        assert!(service.try_finish().is_none());
        assert!(service.inputs_busy());
        assert!(service.next_wake(Instant::now()).is_some());
    }

    /// 线程断开按空列表收尾，避免设备列表永久停在旧值。
    #[test]
    fn disconnected_thread_reports_empty_list() {
        let mut service = DeviceScanService::default();
        let (tx, rx) = std::sync::mpsc::channel::<Vec<(u32, String)>>();
        service.pending_outputs = Some(rx);
        drop(tx);

        let results = service.try_finish().expect("断开也应收割");
        assert_eq!(results.outputs, Some(Vec::new()));
        assert!(!service.outputs_busy());
    }

    /// 空闲不产生额外唤醒；在飞时按 50ms 间隔唤醒。
    #[test]
    fn next_wake_only_while_busy() {
        let mut service = DeviceScanService::default();
        let now = Instant::now();
        assert!(service.next_wake(now).is_none());

        let (_tx, rx) = std::sync::mpsc::channel();
        service.pending_inputs = Some(rx);
        assert_eq!(service.next_wake(now), Some(now + POLL_INTERVAL));
    }
}
