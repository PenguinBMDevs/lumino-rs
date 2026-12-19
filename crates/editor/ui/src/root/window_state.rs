//! 窗口自身的种类与瞬时状态。
//!
//! 这 4 个字段共同回答「当前这个 OS 窗口是什么、正在显示什么」：进度窗口、
//! 设备告警窗口，以及最大化 / 还原过渡期间的路由保护标志。它们与 MIDI 文档、
//! 编辑状态、视图缩放都无关，因此从 `Root` 拆成独立类型。

/// 窗口种类与瞬时状态。
#[derive(Debug, Clone, Default)]
pub(crate) struct WindowState {
    /// 进度窗口当前显示的文案与比例；`None` = 当前没有进度。
    pub(crate) progress: Option<(String, f64)>,
    /// 本窗口是否为独立的进度窗口。
    pub(crate) is_progress_window: bool,
    /// 本窗口是否为设备告警窗口（GPU 初始化失败时显示）。
    pub(crate) is_device_warning_window: bool,
    /// 窗口最大化 / 还原过渡期的保护标志，阻止路由意外切换。
    pub(crate) window_resize_guard: bool,
}

impl WindowState {
    /// 写入进度文案与比例。
    ///
    /// 文案与比例必须成对更新，所以不提供「只改其中一个」的入口：旧代码里
    /// `progress` 只在一处成对写入，这个约束靠注释维持，现在靠类型维持。
    pub(crate) fn set_progress(&mut self, message: impl Into<String>, ratio: f64) {
        self.progress = Some((message.into(), ratio));
    }

    /// 清空进度。
    pub(crate) fn clear_progress(&mut self) {
        self.progress = None;
    }

    /// 本窗口是否整窗显示进度或设备告警（此时不绘制常规 band）。
    pub(crate) fn shows_notice(&self) -> bool {
        self.is_progress_window || self.is_device_warning_window
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_set_and_clear_progress() {
        let mut state = WindowState::default();
        assert!(state.progress.is_none());

        state.set_progress("导出中", 0.25);
        assert_eq!(state.progress, Some(("导出中".to_owned(), 0.25)));

        state.clear_progress();
        assert!(state.progress.is_none(), "清空后不应残留上一帧的文案");
    }

    #[test]
    fn test_shows_notice_only_for_notice_windows() {
        let mut state = WindowState::default();
        assert!(!state.shows_notice(), "普通窗口不显示整窗提示");

        state.is_device_warning_window = true;
        assert!(state.shows_notice(), "设备告警窗口应整窗显示");

        state.is_device_warning_window = false;
        state.is_progress_window = true;
        assert!(state.shows_notice(), "进度窗口应整窗显示");
    }
}
