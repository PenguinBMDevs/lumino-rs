//! 形状抽屉的动作与单帧通道。

/// 面板产生的动作（统一经此通道回传）。
#[derive(Debug, Clone, PartialEq)]
pub enum ShapeDrawerAction {
    /// 面板按钮 / 库条目动作。
    Panel(crate::chrome::ShapePanelAction),
}

const ACTION_ID: &str = "lumino.shape-drawer.action";

// 记录 / 取走本帧动作（一帧只保留第一个）。
crate::action_slot::define_action_channel!(ShapeDrawerAction, ACTION_ID);
