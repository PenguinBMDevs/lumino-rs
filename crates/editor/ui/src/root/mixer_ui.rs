//! 混音台的 UI 状态。
//!
//! 把「面板是否打开 + 主音量」与「对话框模型 + 水平滚动 + 待回放动作」放进
//! 同一个类型：这两半只在混音台打开时一起生效，分开存放会让「面板打开了但
//! 对话框模型还是上一帧的」这种半状态成为可能。

use lumino_ui_egui::mixer::{MixerAction, MixerModel};

use super::mixer_dialog::MixerDialogState;
use super::mixer_panel::MixerPanelState;

/// 混音台的 UI 状态。
#[derive(Debug, Clone, Default)]
pub(crate) struct MixerUi {
    /// 混音台面板：是否打开 + 主音量。
    pub(crate) panel: MixerPanelState,
    /// 混音台对话框：模型 / 水平滚动 / 待回放动作。
    pub(crate) dialog: MixerDialogState,
}

impl MixerUi {
    /// 混音台面板是否已经打开。
    pub fn is_open(&self) -> bool {
        self.panel.open
    }

    /// 设置「是否应该打开混音台面板」，返回是否真的发生变化。
    pub fn set_open(&mut self, open: bool) -> bool {
        if self.panel.open == open {
            return false;
        }
        self.panel.open = open;
        true
    }

    /// 登记新的混音台模型，返回是否真的有变化。
    ///
    /// 比较的是快照本身，而不是重绘发起的次数：Runner 每帧都会推送模型，
    /// 只有内容真的变了才需要触发重绘。
    pub fn set_dialog_model(&mut self, model: MixerModel) -> bool {
        if self.dialog.model == model {
            return false;
        }
        self.dialog.model = model;
        true
    }

    /// 取走对话框产生的动作（由 Runner 回放到窗口）。
    pub fn take_dialog_actions(&mut self) -> Vec<MixerAction> {
        std::mem::take(&mut self.dialog.actions)
    }

    /// 处理对话框产生的单个动作。
    ///
    /// `Scrolled` 只是本地滚动状态，直接消费；其余动作排队等 Runner 回放。
    pub(crate) fn apply_dialog_action(&mut self, action: MixerAction) {
        match action {
            MixerAction::Scrolled(x) => self.dialog.scroll_x = x.max(0.0),
            other => self.dialog.actions.push(other),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_scrolled_is_consumed_locally() {
        let mut mixer = MixerUi::default();
        mixer.apply_dialog_action(MixerAction::Scrolled(-5.0));
        assert_eq!(mixer.dialog.scroll_x, 0.0, "滚动偏移不能为负");
        assert!(
            mixer.take_dialog_actions().is_empty(),
            "滚动是本地状态，不应排进待回放队列"
        );
    }

    #[test]
    fn test_other_actions_are_queued() {
        let mut mixer = MixerUi::default();
        mixer.apply_dialog_action(MixerAction::Mute(0));
        assert_eq!(mixer.take_dialog_actions(), vec![MixerAction::Mute(0)]);
        assert!(mixer.take_dialog_actions().is_empty(), "取走后不应重复回放");
    }

    #[test]
    fn test_set_open_reports_change() {
        let mut mixer = MixerUi::default();
        assert!(mixer.set_open(true), "从关到开应报告变化");
        assert!(!mixer.set_open(true), "重复置位不应报告变化");
        assert!(mixer.is_open());
    }
}
