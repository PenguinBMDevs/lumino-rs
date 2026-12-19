//! GPU 检测运行时状态：检测会话、灌注窗口与统计轮询节流。
//!
//! `GpuCheckState` 自身仍是会话真值（在飞 / 冷却 / 锁定 / 结果）；这里只把
//! 与之同生命周期的两个附属字段（已灌注的设置窗口、GPU 统计上次轮询时刻）
//! 收到一起，避免三者在 `RunnerInner` 上分散。

use std::time::{Duration, Instant};

use winit::window::WindowId;

use crate::runner::gpu_check::GpuCheckState;

/// GPU 检测运行时状态。
#[derive(Debug)]
pub(crate) struct GpuCheckRuntime {
    /// 手动 GPU 检测会话状态（唯一真源）
    state: GpuCheckState,
    /// 已灌注 GPU 检测状态的设置对话框窗口
    ///
    /// 用来识别「设置对话框被重开」：窗口 id 变化即重新灌注一次（含 `Running` 与
    /// 冷却 / 锁定）。关窗后置 `None`；重开时面板落在常规页，上一次结果按
    /// 「只在兼容性页驻留」的规则被作废，冷却 / 锁定与在飞状态照常重放。
    ui_window: Option<WindowId>,
    /// GPU 缓冲状态上次轮询时刻（250ms 节流，避免每帧取快照）
    stats_last_poll: Instant,
}

impl Default for GpuCheckRuntime {
    fn default() -> Self {
        Self {
            state: GpuCheckState::default(),
            ui_window: None,
            stats_last_poll: Instant::now(),
        }
    }
}

impl GpuCheckRuntime {
    /// 检测会话状态（只读）。
    pub(crate) fn state(&self) -> &GpuCheckState {
        &self.state
    }

    /// 检测会话状态（可写：开始 / 完成 / 冷却推进 / 结果作废）。
    pub(crate) fn state_mut(&mut self) -> &mut GpuCheckState {
        &mut self.state
    }

    /// 已灌注检测状态的设置窗口。
    pub(crate) fn ui_window(&self) -> Option<WindowId> {
        self.ui_window
    }

    /// 更新已灌注检测状态的设置窗口。
    pub(crate) fn set_ui_window(&mut self, window: Option<WindowId>) {
        self.ui_window = window;
    }

    /// GPU 统计轮询是否已到间隔。
    pub(crate) fn stats_poll_due(&self, interval: Duration) -> bool {
        self.stats_last_poll.elapsed() >= interval
    }

    /// 记录本次 GPU 统计轮询时刻。
    pub(crate) fn mark_stats_polled(&mut self) {
        self.stats_last_poll = Instant::now();
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::GpuCheckRuntime;

    /// 新建运行时没有灌注窗口，长间隔下统计轮询未到点
    #[test]
    fn test_default_runtime_has_no_window_and_poll_not_due() {
        let runtime = GpuCheckRuntime::default();
        assert!(runtime.ui_window().is_none());
        assert!(
            !runtime.stats_poll_due(Duration::from_secs(3600)),
            "刚构造的运行时不应立刻触发统计轮询"
        );
    }

    /// 灌注窗口可设置与清除
    #[test]
    fn test_ui_window_roundtrip() {
        let mut runtime = GpuCheckRuntime::default();
        let window = winit::window::WindowId::dummy();
        runtime.set_ui_window(Some(window));
        assert_eq!(runtime.ui_window(), Some(window));

        runtime.set_ui_window(None);
        assert!(runtime.ui_window().is_none());
    }

    /// 轮询标记后零间隔视为到点，长间隔未到点
    #[test]
    fn test_stats_poll_due_after_mark() {
        let mut runtime = GpuCheckRuntime::default();
        runtime.mark_stats_polled();

        assert!(runtime.stats_poll_due(Duration::ZERO), "零间隔必须视为到点");
        assert!(
            !runtime.stats_poll_due(Duration::from_secs(3600)),
            "刚轮询过不得再次触发"
        );
    }
}
