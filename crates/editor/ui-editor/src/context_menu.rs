//! 钢琴卷帘右键上下文菜单状态。
//!
//! 视图已迁到 egui（`lumino-ui-egui::piano_roll_context_menu`）：
//! 条目集与 tooltip 文案由 `lumino_message::context_menu` 单一来源提供，
//! 这一层只保留「是否打开 / 打开位置 / 作用目标」的状态，输入仍由
//! 上一代 Canvas program 产生（`Message::PianoRollContextMenu(Open)`）。

use lumino_message::ContextMenuTarget;
use lumino_ui_core::geom::Point;

/// 钢琴卷帘右键菜单状态
#[derive(Debug, Clone, Default)]
pub struct PianoRollContextMenuState {
    /// 菜单是否打开
    pub open: bool,
    /// 菜单弹出位置（canvas 局部坐标）
    pub position: Option<Point>,
    /// 菜单作用目标（决定渲染哪些条目）
    pub target: ContextMenuTarget,
    /// 打开时刻的剪贴板快照：系统剪贴板是否有可粘贴的音符内容。
    ///
    /// 只有这一项取快照——它需要读系统剪贴板并解析载荷，不能随每帧模型
    /// 重建反复探测；选区 / 刀是内存里的布尔量，仍在模型构建时实时读取。
    pub has_pasteable_notes: bool,
}

impl PianoRollContextMenuState {
    /// 打开菜单（指定位置、目标与剪贴板快照）
    pub fn open(&mut self, position: Point, target: ContextMenuTarget, has_pasteable_notes: bool) {
        self.open = true;
        self.position = Some(position);
        self.target = target;
        self.has_pasteable_notes = has_pasteable_notes;
    }

    /// 关闭菜单
    pub fn close(&mut self) {
        self.open = false;
        self.position = None;
        self.has_pasteable_notes = false;
    }
}

#[cfg(test)]
mod tests;
