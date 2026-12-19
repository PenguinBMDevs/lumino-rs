//! 主窗口的窗口几何、底层纹理与动作通道。
//!
//! 叠加层 / 面板的**模型**通道已迁到 [`super::frame`]：一帧一个
//! [`super::frame::ChromeFrame`] 载荷，生产侧写一次、绘制侧读一次。
//! 本文件只保留三类不适合并入载荷的东西：
//!
//! - 窗口几何：绘制前就要用到，且不是「模型」；
//! - 底层画布纹理：由 `EguiShell` 在注册外部纹理时单独写入；
//! - 动作通道：绘制侧写、宿主读，方向与模型相反，且需要一帧多条。

use crate::action_slot::{Queue, Slot};

/// 记录本帧真实窗口逻辑尺寸（由宿主提供）。
///
/// 路由栏底部按钮必须按**窗口高度**锚定：`ui.max_rect()` / `viewport_rect()`
/// 在某些 frame 会给出无界值（实测有一趟为 7980），按它算会把底部按钮推出屏幕。
pub fn set_window_size(ctx: &egui::Context, size: egui::Vec2) {
    ctx.data_mut(|d| d.insert_temp(egui::Id::unique("lumino.window-size"), size));
}

/// 取本帧真实窗口逻辑尺寸。
pub(crate) fn window_size(ctx: &egui::Context) -> Option<egui::Vec2> {
    ctx.data(|d| d.get_temp::<egui::Vec2>(egui::Id::unique("lumino.window-size")))
}

/// 本帧的窗口逻辑矩形（原点 0,0；优先用宿主注入的真实尺寸）。
///
/// 三条 band 都贴窗口边（工具栏铺满、左/右栏贴两侧），直接依赖
/// `root.max_rect()` 会隐含「Ui 与窗口等大」这一前提；宿主已注入真实尺寸时
/// 以它为准更稳。未注入时（如 `capture_egui` 的离屏 harness）回退到
/// `max_rect`，行为不变。
pub(super) fn window_rect(ui: &egui::Ui) -> egui::Rect {
    window_size(ui.ctx())
        .map(|size| egui::Rect::from_min_size(egui::Pos2::ZERO, size))
        .unwrap_or_else(|| ui.max_rect())
}

/// 记录本帧的底层画布纹理（`None` = 不画底层，走原通道）。
pub fn set_base_texture(ctx: &egui::Context, id: Option<egui::TextureId>) {
    ctx.data_mut(|d| d.insert_temp(egui::Id::unique("lumino.base-texture"), id));
}

/// 本帧是否由 egui 采样底层画布纹理。
pub fn base_texture_active(ctx: &egui::Context) -> bool {
    base_texture(ctx).is_some()
}

/// 取走本帧的底层画布纹理。
pub(super) fn base_texture(ctx: &egui::Context) -> Option<egui::TextureId> {
    ctx.data(|d| d.get_temp::<Option<egui::TextureId>>(egui::Id::unique("lumino.base-texture")))
        .flatten()
}

/// 画布命中模型：编辑器画布矩形 + 该处应有的系统光标。
///
/// 只用于让 egui 拥有光标（`Response::on_hover_cursor`）。画布的按下 / 拖拽
/// 仍由宿主翻译成 `CanvasEvent`，不改成 widget 交互（亿级音符不走 widget 布局）。
#[derive(Clone, Copy, Debug)]
pub struct CanvasHitModel {
    /// 编辑器画布矩形（逻辑点）。
    pub rect: egui::Rect,
    /// 指针落在该矩形内时应使用的光标。
    pub cursor: egui::CursorIcon,
}

/// 时间轴动作通道（一帧可多条）。
const VIDEO_TIMELINE_ACTION_ID: &str = "lumino.video-timeline.action";

/// 追加本帧时间轴动作。
pub(crate) fn push_video_timeline_action(
    ctx: &egui::Context,
    action: crate::video_clip_timeline::VideoTimelineAction,
) {
    Queue::new(egui::Id::unique(VIDEO_TIMELINE_ACTION_ID)).push(ctx, action);
}

/// 取走本帧时间轴动作。
pub fn take_video_timeline_actions(
    ctx: &egui::Context,
) -> Vec<crate::video_clip_timeline::VideoTimelineAction> {
    Queue::new(egui::Id::unique(VIDEO_TIMELINE_ACTION_ID)).take(ctx)
}

/// 遮罩面板动作通道。
const MASK_PANEL_ACTION_ID: &str = "lumino.mask-panel.action";

pub(super) fn push_mask_panel_action(
    ctx: &egui::Context,
    action: crate::mask_panel::MaskPanelAction,
) {
    Slot::new(egui::Id::unique(MASK_PANEL_ACTION_ID)).push(ctx, action);
}

/// 取走本帧遮罩面板动作。
pub fn take_mask_panel_action(ctx: &egui::Context) -> Option<crate::mask_panel::MaskPanelAction> {
    Slot::new(egui::Id::unique(MASK_PANEL_ACTION_ID)).take(ctx)
}

/// 帮助提示动作通道。
const HELP_TIP_ACTION_ID: &str = "lumino.help-tip.action";

pub(super) fn push_help_tip_action(
    ctx: &egui::Context,
    action: crate::chrome::toast::HelpTipAction,
) {
    Slot::new(egui::Id::unique(HELP_TIP_ACTION_ID)).push(ctx, action);
}

/// 取走本帧帮助提示动作。
pub fn take_help_tip_action(ctx: &egui::Context) -> Option<crate::chrome::toast::HelpTipAction> {
    Slot::new(egui::Id::unique(HELP_TIP_ACTION_ID)).take(ctx)
}
