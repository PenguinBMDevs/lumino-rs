//! 主窗口内嵌对话框（Android 无多窗口）的几何与结果状态。
//!
//! 内嵌对话框仍然是一个独立的对话框 `Host`（独立 `Root`），只是不拥有
//! winit 窗口。它的位置、拖动、最大化全部是 egui 逻辑坐标；本模块只做
//! 几何数学与结果排队，不碰渲染和业务。

use egui::{Pos2, Rect, Vec2};

use crate::host::DialogResult;
use crate::state::root_state::DialogType;

use super::Host;

/// 面板与视口边缘的默认间距（逻辑像素）。
pub(crate) const EMBEDDED_MARGIN: f32 = 24.0;

/// 内嵌面板的布局状态。
#[derive(Debug, Clone)]
pub(crate) struct EmbeddedLayout {
    rect: Rect,
    /// `Some` 表示当前处于最大化；值是最大化前的矩形。
    restore_rect: Option<Rect>,
    drag_active: bool,
    drag_last: Option<Pos2>,
}

impl EmbeddedLayout {
    /// 按内容尺寸在视口中居中。
    pub(crate) fn centered(size: Vec2, viewport: Rect) -> Self {
        Self {
            rect: fit_centered(size, viewport),
            restore_rect: None,
            drag_active: false,
            drag_last: None,
        }
    }

    /// 当前面板矩形（逻辑像素）。
    pub(crate) fn rect(&self) -> Rect {
        self.rect
    }

    /// 开始拖动；`pointer` 是当前指针的逻辑坐标。
    pub(crate) fn begin_drag(&mut self, pointer: Option<Pos2>) {
        self.drag_active = true;
        self.drag_last = pointer;
    }

    /// 指针移动到 `pointer`，返回面板是否真的移动。
    pub(crate) fn drag_to(&mut self, pointer: Pos2, viewport: Rect) -> bool {
        if !self.drag_active {
            return false;
        }
        let Some(last) = self.drag_last.replace(pointer) else {
            // 第一次收到移动事件时先建立基准，避免把“开始拖动的位置差”算进去。
            return false;
        };
        let delta = pointer - last;
        if delta == Vec2::ZERO {
            return false;
        }
        self.rect = clamp_inside(self.rect.translate(delta), viewport);
        true
    }

    /// 结束拖动（鼠标抬起 / 触摸结束 / 失去焦点）。
    pub(crate) fn end_drag(&mut self) {
        self.drag_active = false;
        self.drag_last = None;
    }

    /// 在“原尺寸”和“铺满整个视口”之间切换。
    ///
    /// 最大化必须盖住主 UI 的标题栏与状态栏：内嵌面板是模态层，用户按最大化
    /// 的意图就是“这一屏只留给对话框”。留 24px 边距会让主 UI 标题栏露在
    /// 上面，视觉上像没最大化（2026-12-05 华为平板实测）。
    pub(crate) fn toggle_maximize(&mut self, viewport: Rect) {
        if let Some(restore) = self.restore_rect.take() {
            self.rect = clamp_inside(restore, viewport);
        } else {
            self.restore_rect = Some(self.rect);
            self.rect = viewport;
        }
    }

    /// 视口尺寸变化：最大化跟随整个视口，普通面板保留用户拖到的位置，
    /// 只收缩到可用区并夹紧（不能每次 resize 都回中，否则拖动白做）。
    pub(crate) fn fit_to_viewport(&mut self, viewport: Rect) {
        if self.restore_rect.is_some() {
            self.rect = viewport;
            return;
        }
        let max_w = (viewport.width() - EMBEDDED_MARGIN * 2.0)
            .max(1.0)
            .min(viewport.width());
        let max_h = (viewport.height() - EMBEDDED_MARGIN * 2.0)
            .max(1.0)
            .min(viewport.height());
        let size = Vec2::new(self.rect.width().min(max_w), self.rect.height().min(max_h));
        self.rect = clamp_inside(Rect::from_min_size(self.rect.min, size), viewport);
    }

    /// 强制设置矩形（全屏 ShapeDrawer 等特殊形态用）。
    pub(crate) fn set_rect(&mut self, rect: Rect, viewport: Rect) {
        self.rect = clamp_inside(rect, viewport);
        self.restore_rect = None;
        self.end_drag();
    }
}

/// 一个内嵌对话框：独立对话框 Host + 面板布局 + 关闭标志。
pub(crate) struct EmbeddedDialog {
    /// 独立对话框 Root/Host（无 surface，共享主窗口 GPU 设备）。
    pub(crate) ui: Box<Host>,
    /// 面板布局。
    pub(crate) layout: EmbeddedLayout,
    /// 本轮是否应该关闭（由标题栏关闭或结果决定）。
    pub should_close: bool,
    /// 是否全屏形态（ShapeDrawer）。
    pub(crate) fullscreen: bool,
}

/// 内嵌对话框向 Runner 汇报的一次结果。
pub struct EmbeddedDialogOutcome {
    /// 对话框类型。
    pub dialog_type: DialogType,
    /// 业务结果；`None` 表示只是标题栏关闭。
    pub result: Option<DialogResult>,
    /// 是否应该从主窗口移除。
    pub should_close: bool,
}

fn fit_centered(size: Vec2, viewport: Rect) -> Rect {
    let max_w = (viewport.width() - EMBEDDED_MARGIN * 2.0)
        .max(1.0)
        .min(viewport.width());
    let max_h = (viewport.height() - EMBEDDED_MARGIN * 2.0)
        .max(1.0)
        .min(viewport.height());
    let size = Vec2::new(size.x.clamp(1.0, max_w), size.y.clamp(1.0, max_h));
    Rect::from_center_size(viewport.center(), size)
}

fn clamp_inside(rect: Rect, viewport: Rect) -> Rect {
    let size = Vec2::new(
        rect.width().clamp(1.0, viewport.width().max(1.0)),
        rect.height().clamp(1.0, viewport.height().max(1.0)),
    );
    let x = rect.min.x.clamp(
        viewport.left(),
        (viewport.right() - size.x).max(viewport.left()),
    );
    let y = rect.min.y.clamp(
        viewport.top(),
        (viewport.bottom() - size.y).max(viewport.top()),
    );
    Rect::from_min_size(Pos2::new(x, y), size)
}

impl Host {
    /// 消费内嵌对话框本帧产生的标题栏动作与业务结果。
    ///
    /// 调用时机：`ShellActions` 已经路由到栈顶内嵌对话框之后。
    /// 这里只负责把 `take_drag` / `take_window_action` / `take_dialog_result`
    /// 翻译成面板布局变化和结果队列，不直接关闭对话框（Runner 决定收尾语义）。
    pub(crate) fn sync_embedded_dialog_actions(&mut self) {
        if self.embedded_dialogs.is_empty() {
            return;
        }
        let viewport = self.viewport_logical_rect();
        let cursor = self
            .window_ctx
            .cursor_position
            .map(|point| Pos2::new(point.x, point.y));
        let mut outcomes = Vec::new();
        let mut dirty = false;

        for dialog in &mut self.embedded_dialogs {
            if dialog.should_close {
                continue;
            }

            if let Some(result) = dialog.ui.root_mut().take_dialog_result() {
                let keep_open = keeps_dialog_open(&result);
                outcomes.push(EmbeddedDialogOutcome {
                    dialog_type: dialog.ui.root().state.dialogs.dialog_type,
                    result: Some(result),
                    should_close: !keep_open,
                });
                if !keep_open {
                    dialog.should_close = true;
                }
                dirty = true;
            }

            match dialog.ui.take_window_action() {
                Some(crate::window::TrafficAction::Close) => {
                    outcomes.push(EmbeddedDialogOutcome {
                        dialog_type: dialog.ui.root().state.dialogs.dialog_type,
                        result: None,
                        should_close: true,
                    });
                    dialog.should_close = true;
                    dirty = true;
                }
                Some(crate::window::TrafficAction::ToggleMaximize) => {
                    dialog.layout.toggle_maximize(viewport);
                    dirty = true;
                }
                // Android 没有窗口最小化语义：保留按钮外观，行为 no-op。
                Some(crate::window::TrafficAction::Minimize) | None => {}
            }

            if dialog.ui.take_drag() {
                dialog.layout.begin_drag(cursor);
                dirty = true;
            }
        }

        if !outcomes.is_empty() {
            self.embedded_outcomes.extend(outcomes);
            dirty = true;
        }
        if dirty {
            self.mark_dirty();
            self.window_ctx.window.request_redraw();
        }
    }

    /// 内嵌对话框打开期间的窗口事件入口。
    ///
    /// 只处理窗口生命周期与标题栏拖动；指针/键盘/滚轮不再分发给主画布，
    /// 弹窗内部交互由同一个 egui 上下文（`EguiInput`）完成。
    pub(crate) fn handle_embedded_dialog_event(
        &mut self,
        event: &winit::event::WindowEvent,
        modifiers: winit::keyboard::ModifiersState,
        egui_consumed: bool,
    ) {
        use winit::event::{ElementState, TouchPhase, WindowEvent};

        let viewport = self.viewport_logical_rect();
        let scale = self.window_ctx.window.scale_factor() as f32;
        match event {
            WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => {
                self.fit_embedded_dialogs_to_viewport(viewport);
            }
            WindowEvent::Focused(focused) => {
                for dialog in &mut self.embedded_dialogs {
                    dialog.ui.handle_events(
                        WindowEvent::Focused(*focused),
                        modifiers,
                        egui_consumed,
                    );
                }
                self.route_message(crate::message::Window::focused(*focused));
            }
            WindowEvent::CursorMoved { position, .. } => {
                let point = crate::host::convert::cursor_position(*position, scale);
                let moved = self.embedded_dialogs.last_mut().is_some_and(|dialog| {
                    dialog
                        .layout
                        .drag_to(egui::pos2(point.x, point.y), viewport)
                });
                if moved {
                    self.mark_dirty();
                    self.window_ctx.window.request_redraw();
                }
            }
            WindowEvent::Touch(touch) => {
                let point = crate::host::convert::cursor_position(touch.location, scale);
                let pos = egui::pos2(point.x, point.y);
                match touch.phase {
                    TouchPhase::Started => {
                        // 新触摸：先把上一次未结束的拖动收尾。
                        if let Some(dialog) = self.embedded_dialogs.last_mut() {
                            dialog.layout.end_drag();
                        }
                    }
                    TouchPhase::Moved => {
                        let moved = self
                            .embedded_dialogs
                            .last_mut()
                            .is_some_and(|dialog| dialog.layout.drag_to(pos, viewport));
                        if moved {
                            self.mark_dirty();
                            self.window_ctx.window.request_redraw();
                        }
                    }
                    TouchPhase::Ended | TouchPhase::Cancelled => {
                        if let Some(dialog) = self.embedded_dialogs.last_mut() {
                            dialog.layout.end_drag();
                        }
                    }
                }
            }
            WindowEvent::MouseInput { state, .. } => {
                if *state == ElementState::Released
                    && let Some(dialog) = self.embedded_dialogs.last_mut()
                {
                    dialog.layout.end_drag();
                }
            }
            // 键盘、IME、滚轮、修饰键全部交给 egui；主画布/编辑器不得响应。
            _ => {}
        }
    }

    /// 关闭全部内嵌对话框（窗口重建 / 进程前后台切换前调用）。
    pub fn close_all_embedded_dialogs(&mut self) -> usize {
        let count = self.embedded_dialogs.len();
        if count == 0 {
            return 0;
        }
        self.embedded_dialogs.clear();
        self.embedded_outcomes.clear();
        self.root.state.embedded_progress_visible = false;
        self.mark_dirty();
        self.window_ctx.window.request_redraw();
        count
    }

    /// 设备重绑后同步所有内嵌对话框 Host 的 GPU 资源。
    pub fn rebind_embedded_dialogs(
        &mut self,
        epoch: lumino_gfx::GpuEpoch,
        gpu: &lumino_gfx::SharedGpu,
    ) {
        for dialog in &mut self.embedded_dialogs {
            dialog.ui.rebind_gpu(epoch, gpu);
        }
    }

    /// 把主 Root 的云存储快照同步到已打开的内嵌云相关对话框。
    ///
    /// 主 Root 与内嵌对话框是不同字段，可安全拆分借用；独立窗口仍走
    /// `DialogManager::sync_cloud_to_dialogs`。
    pub fn sync_embedded_cloud_from_self(&mut self) {
        use crate::state::root_state::DialogType;
        let Self {
            root,
            embedded_dialogs,
            ..
        } = self;
        for dialog in embedded_dialogs.iter_mut().rev() {
            let dialog_type = dialog.ui.root.state.dialogs.dialog_type;
            if matches!(
                dialog_type,
                DialogType::Settings
                    | DialogType::CloudConnect
                    | DialogType::CloudBrowser
                    | DialogType::CloudNotice
            ) {
                dialog.ui.root.sync_cloud_snapshot_from(root);
            }
        }
    }

    /// 切换主窗口内嵌进度浮层（Android 无多窗口）。
    pub fn set_embedded_progress_visible(&mut self, visible: bool) {
        if self.root.state.embedded_progress_visible == visible {
            return;
        }
        self.root.state.embedded_progress_visible = visible;
        self.mark_dirty();
        self.window_ctx.window.request_redraw();
    }

    /// 内嵌进度浮层是否可见。
    pub fn embedded_progress_visible(&self) -> bool {
        self.root.state.embedded_progress_visible
    }

    /// 主窗口当前视口的逻辑矩形。
    pub fn viewport_logical_rect(&self) -> Rect {
        let size = self.render_ctx.viewport.logical_size();
        Rect::from_min_size(Pos2::ZERO, Vec2::new(size.width, size.height))
    }

    /// 主窗口当前视口的物理尺寸（用于构造内嵌 Host 的初始 viewport）。
    pub fn viewport_physical_size(&self) -> (u32, u32) {
        let size = self.render_ctx.viewport.physical_size();
        (size.width, size.height)
    }

    /// 把独立对话框 Host 挂到主窗口的内嵌层。
    ///
    /// 尺寸仍走 `dialog_preferred_size`，并在视口内居中；ShapeDrawer 这种
    /// 整窗形态由 `fullscreen` 标记，后续渲染层按全屏处理。
    pub fn attach_embedded_dialog(&mut self, mut dialog: Host, viewport: Rect) {
        use crate::state::root_state::DialogType;

        let dialog_type = dialog.root().state.dialogs.dialog_type;
        let measured = dialog.measure_dialog_window_size(lumino_ui_core::geom::Size::new(
            viewport.width(),
            viewport.height(),
        ));
        let size = Vec2::new(measured.width, measured.height);
        let fullscreen = dialog_type == DialogType::ShapeDrawer;
        let layout = if fullscreen {
            EmbeddedLayout::centered(viewport.size(), viewport)
        } else {
            EmbeddedLayout::centered(size, viewport)
        };
        let rect = if fullscreen { viewport } else { layout.rect() };
        let layout = if fullscreen {
            let mut layout = layout;
            layout.set_rect(rect, viewport);
            layout
        } else {
            layout
        };

        // 把主窗口当前焦点同步给内嵌 Root，避免标题栏永远画成“失焦”。
        dialog.handle_events(
            winit::event::WindowEvent::Focused(self.root.window.is_focused),
            winit::keyboard::ModifiersState::default(),
            false,
        );
        sync_inner_viewport(&mut dialog, rect);
        self.embedded_dialogs.push(EmbeddedDialog {
            ui: Box::new(dialog),
            layout,
            should_close: false,
            fullscreen,
        });
        self.mark_dirty();
        self.window_ctx.window.request_redraw();
        tracing::info!(
            "内嵌对话框已挂载: type={:?} count={} rect={:?}",
            dialog_type,
            self.embedded_dialogs.len(),
            self.embedded_dialogs.last().map(|d| d.layout.rect())
        );
    }

    /// 挂一个没有 `DialogType` 的内嵌浮层（进度 / 设备警告）。
    pub fn attach_embedded_overlay(&mut self, mut dialog: Host, size: Vec2, viewport: Rect) {
        let layout = EmbeddedLayout::centered(size, viewport);
        sync_inner_viewport(&mut dialog, layout.rect());
        self.embedded_dialogs.push(EmbeddedDialog {
            ui: Box::new(dialog),
            layout,
            should_close: false,
            fullscreen: false,
        });
        self.mark_dirty();
        self.window_ctx.window.request_redraw();
    }

    /// 是否存在指定类型的内嵌对话框。
    pub fn has_embedded_dialog(&self, dialog_type: DialogType) -> bool {
        self.embedded_dialogs
            .iter()
            .any(|dialog| dialog.ui.root().state.dialogs.dialog_type == dialog_type)
    }

    /// 指定类型的内嵌对话框 UI（取栈顶）。
    pub fn embedded_dialog_ui(&self, dialog_type: DialogType) -> Option<&Host> {
        self.embedded_dialogs
            .iter()
            .rev()
            .find(|dialog| dialog.ui.root().state.dialogs.dialog_type == dialog_type)
            .map(|dialog| dialog.ui.as_ref())
    }

    /// 指定类型的内嵌对话框 UI（取栈顶，可变）。
    pub fn embedded_dialog_ui_mut(&mut self, dialog_type: DialogType) -> Option<&mut Host> {
        self.embedded_dialogs
            .iter_mut()
            .rev()
            .find(|dialog| dialog.ui.root().state.dialogs.dialog_type == dialog_type)
            .map(|dialog| dialog.ui.as_mut())
    }

    /// 内嵌对话框类型列表（从栈底到栈顶）。
    pub fn embedded_dialog_types(&self) -> Vec<DialogType> {
        self.embedded_dialogs
            .iter()
            .map(|dialog| dialog.ui.root().state.dialogs.dialog_type)
            .collect()
    }

    /// 内嵌层是否为空。
    pub fn embedded_dialog_count(&self) -> usize {
        self.embedded_dialogs.len()
    }

    /// 内嵌面板矩形列表（用于输入占用判断）。
    pub fn embedded_dialog_rects(&self) -> Vec<Rect> {
        self.embedded_dialogs
            .iter()
            .map(|dialog| dialog.layout.rect())
            .collect()
    }

    /// 取走一条内嵌对话框结果；没有时返回 `None`。
    pub fn take_embedded_dialog_outcome(&mut self) -> Option<EmbeddedDialogOutcome> {
        if self.embedded_outcomes.is_empty() {
            return None;
        }
        Some(self.embedded_outcomes.remove(0))
    }

    /// 关闭指定类型的内嵌对话框（取栈顶匹配项）。
    pub fn close_embedded_dialog(&mut self, dialog_type: DialogType) -> bool {
        let Some(index) = self
            .embedded_dialogs
            .iter()
            .rposition(|dialog| dialog.ui.root().state.dialogs.dialog_type == dialog_type)
        else {
            return false;
        };
        self.embedded_dialogs.remove(index);
        self.embedded_outcomes
            .retain(|outcome| outcome.dialog_type != dialog_type);
        self.mark_dirty();
        self.window_ctx.window.request_redraw();
        tracing::info!("内嵌对话框已关闭: {:?}", dialog_type);
        true
    }

    /// 视口尺寸变化后，让所有内嵌面板重新适配。
    pub(crate) fn fit_embedded_dialogs_to_viewport(&mut self, viewport: Rect) {
        for dialog in &mut self.embedded_dialogs {
            dialog.layout.fit_to_viewport(viewport);
            if dialog.fullscreen {
                dialog.layout.set_rect(viewport, viewport);
            }
            let rect = dialog.layout.rect();
            sync_inner_viewport(dialog.ui.as_mut(), rect);
        }
        if !self.embedded_dialogs.is_empty() {
            self.mark_dirty();
        }
    }
}

/// 与 `DialogWindow::check_result` 保持一致的“结果后不关闭”白名单。
fn keeps_dialog_open(result: &DialogResult) -> bool {
    matches!(
        result,
        DialogResult::RecoverTrackPermanentlyDelete { .. }
            | DialogResult::InsertShapeDrawing { .. }
            | DialogResult::HistoryJump(_)
    )
}

fn sync_inner_viewport(dialog: &mut Host, rect: Rect) {
    let scale = dialog.window_ctx.window.scale_factor();
    let width = (rect.width() * scale as f32).round().max(1.0) as u32;
    let height = (rect.height() * scale as f32).round().max(1.0) as u32;
    dialog.resize(width, height);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn viewport() -> Rect {
        Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 800.0))
    }

    #[test]
    fn test_centered_panel_fits_inside_viewport() {
        let layout = EmbeddedLayout::centered(Vec2::new(720.0, 540.0), viewport());
        let rect = layout.rect();
        assert_eq!(rect.size(), Vec2::new(720.0, 540.0));
        assert!((rect.center() - viewport().center()).length() < 0.01);
        assert!(viewport().contains_rect(rect));
    }

    #[test]
    fn test_oversized_panel_is_clamped_to_margin() {
        let layout = EmbeddedLayout::centered(Vec2::new(2000.0, 2000.0), viewport());
        let rect = layout.rect();
        assert_eq!(rect.width(), 1280.0 - EMBEDDED_MARGIN * 2.0);
        assert_eq!(rect.height(), 800.0 - EMBEDDED_MARGIN * 2.0);
        assert!(viewport().contains_rect(rect));
    }

    #[test]
    fn test_drag_moves_and_clamps_inside_viewport() {
        let mut layout = EmbeddedLayout::centered(Vec2::new(400.0, 300.0), viewport());
        let start = layout.rect().min;
        layout.begin_drag(Some(start));
        assert!(layout.drag_to(Pos2::new(start.x + 50.0, start.y + 30.0), viewport()));
        assert_eq!(layout.rect().min, start + Vec2::new(50.0, 30.0));

        // 拖到远远超出右下角，仍必须完整留在视口内。
        layout.drag_to(Pos2::new(5000.0, 5000.0), viewport());
        assert!(viewport().contains_rect(layout.rect()));
        layout.end_drag();
    }

    #[test]
    fn test_first_drag_event_establishes_anchor_without_jump() {
        let mut layout = EmbeddedLayout::centered(Vec2::new(400.0, 300.0), viewport());
        let start = layout.rect();
        layout.begin_drag(None);
        assert!(!layout.drag_to(Pos2::new(900.0, 700.0), viewport()));
        assert_eq!(layout.rect(), start);
        assert!(layout.drag_to(Pos2::new(910.0, 705.0), viewport()));
        assert_eq!(layout.rect().min, start.min + Vec2::new(10.0, 5.0));
    }

    #[test]
    fn test_toggle_maximize_restores_original_rect() {
        let mut layout = EmbeddedLayout::centered(Vec2::new(400.0, 300.0), viewport());
        let original = layout.rect();
        layout.toggle_maximize(viewport());
        // 最大化覆盖整个视口：主 UI 标题栏/状态栏也必须被盖住。
        assert_eq!(layout.rect(), viewport());
        layout.toggle_maximize(viewport());
        assert_eq!(layout.rect(), original);
    }

    #[test]
    fn test_maximized_panel_follows_resized_viewport() {
        let mut layout = EmbeddedLayout::centered(Vec2::new(400.0, 300.0), viewport());
        layout.toggle_maximize(viewport());
        let small = Rect::from_min_size(Pos2::ZERO, Vec2::new(600.0, 400.0));
        layout.fit_to_viewport(small);
        assert_eq!(layout.rect(), small);
    }

    #[test]
    fn test_viewport_resize_keeps_panel_inside() {
        let mut layout = EmbeddedLayout::centered(Vec2::new(720.0, 540.0), viewport());
        let small = Rect::from_min_size(Pos2::ZERO, Vec2::new(600.0, 400.0));
        layout.fit_to_viewport(small);
        assert!(small.contains_rect(layout.rect()));
    }
}
