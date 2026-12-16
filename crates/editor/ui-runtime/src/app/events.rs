//! 原生运行时事件处理：winit → egui 输入与编辑器动作。
//!
//! `window_event` 只做事件分类，具体处理按事件类型拆成 `on_*`；输入归属
//! （egui 浮层 vs 编辑器）仍由 `egui_owns_pointer` 统一判定。

use std::sync::Arc;
use std::time::Instant;

use egui::{Event as EguiEvent, Pos2, Vec2};
use winit::dpi::{LogicalSize, PhysicalPosition, PhysicalSize};
use winit::event::{ElementState, KeyEvent, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow};
use winit::window::{Window, WindowId};

use super::state::{GfxCanvas, Gpu, NativeApp};
use crate::input_map::{canvas_size_for, egui_key, modifiers, pointer_button, text_event};

impl crate::RuntimeApp for NativeApp {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let attributes = Window::default_attributes()
            .with_title("Lumino · egui native runtime")
            .with_inner_size(LogicalSize::new(1280.0, 720.0));
        let window = match event_loop.create_window(attributes) {
            Ok(window) => Arc::new(window),
            Err(error) => {
                tracing::error!("创建窗口失败: {error}");
                event_loop.exit();
                return;
            }
        };
        match Gpu::new(window.clone()) {
            Ok(gpu) => match GfxCanvas::new(&gpu.device, &gpu.queue, gpu.config.format) {
                Ok(canvas) => {
                    self.canvas = Some(canvas);
                    self.gpu = Some(gpu);
                }
                Err(error) => {
                    tracing::error!("初始化 gfx 画布失败: {error}");
                    event_loop.exit();
                    return;
                }
            },
            Err(error) => {
                tracing::error!("初始化 wgpu 失败: {error}");
                event_loop.exit();
                return;
            }
        }
        self.ctx.set_visuals(egui::Visuals::dark());
        self.ctx.set_pixels_per_point(window.scale_factor() as f32);
        let mut root = lumino_ui::Root::new(&lumino_core::storage::config::UiConfig::default());
        // 空工程 → 建两条音轨（0 指挥 / 1 普通），当前轨设为 1，便于铅笔落音符。
        let mut doc = lumino_midi_loader::MidiDocument::empty_with_tracks(2, 480);
        doc.tempo_changes = vec![(0, 120.0)];
        doc.time_signatures = vec![(0, 4, 4)];
        root.set_midi_document(doc);
        root.editor.editor_state.view.ppq = 480;
        root.editor.editor_state.data.current_track = 1;
        // 走生产工具栏事件：同时更新 toolbar 与 editor 的工具状态。
        root.update(lumino_ui_core::toolbar_event::Event::tool_selected(
            lumino_core::Tool::Pencil,
        ));
        self.root = Some(root);
        self.sync_editor_canvas(&window);
        self.start = Some(Instant::now());
        self.window = Some(window);
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        let Some(window) = self.window.clone() else {
            return;
        };
        let scale = window.scale_factor();
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Resized(size) => self.on_resized(size, &window),
            WindowEvent::ScaleFactorChanged { .. } => self.on_scale_factor_changed(&window),
            WindowEvent::ModifiersChanged(modifiers) => {
                self.modifiers = modifiers.state();
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.on_cursor_moved(position, scale);
            }
            WindowEvent::CursorLeft { .. } => {
                self.pointer = None;
                self.events.push(EguiEvent::PointerGone);
            }
            WindowEvent::MouseInput { state, button, .. } => {
                self.on_mouse_input(state, button);
            }
            WindowEvent::MouseWheel { delta, .. } => self.on_mouse_wheel(delta, scale),
            WindowEvent::KeyboardInput { event, .. } => self.on_keyboard_input(event),
            WindowEvent::RedrawRequested => self.render(),
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        // 探针保持 60Hz 重绘（egui 悬停/按钮反馈需要连续帧）。
        event_loop.set_control_flow(ControlFlow::WaitUntil(
            Instant::now() + std::time::Duration::from_millis(16),
        ));
        if let Some(window) = &self.window {
            window.request_redraw();
        }
    }
}

impl NativeApp {
    fn on_resized(&mut self, size: PhysicalSize<u32>, window: &Window) {
        if let Some(gpu) = self.gpu.as_mut() {
            gpu.resize(size.width, size.height);
        }
        self.sync_editor_canvas(window);
        window.request_redraw();
    }

    fn on_scale_factor_changed(&mut self, window: &Window) {
        self.ctx.set_pixels_per_point(window.scale_factor() as f32);
        self.sync_editor_canvas(window);
        window.request_redraw();
    }

    fn on_cursor_moved(&mut self, position: PhysicalPosition<f64>, scale: f64) {
        let logical = position.to_logical::<f32>(scale);
        let pos = Pos2::new(logical.x, logical.y);
        self.pointer = Some(pos);
        self.events.push(EguiEvent::PointerMoved(pos));
        // 指针在 egui 浮层上时不再拖动画布；已开始的拖拽必须继续
        //（松手可能落在浮层上）。
        if self.editor_dragging
            && let Some(local) = self.editor_local(pos)
        {
            self.send_editor(lumino_message::EditorAction::Moved(local));
        }
    }

    fn on_mouse_input(&mut self, state: ElementState, button: MouseButton) {
        let Some(pos) = self.pointer else {
            return;
        };
        self.events.push(EguiEvent::PointerButton {
            pos,
            button: pointer_button(button),
            pressed: state == ElementState::Pressed,
            modifiers: modifiers(self.modifiers),
        });
        // 输入归属：egui 浮层占住的位置不得再落到编辑器。
        // `layer_id_at` 覆盖稳定态，`blocked` 兜住 `Area` 首帧
        // sizing pass（图层命中不到）的空窗。
        let owns = self.egui_owns_pointer(pos);
        if button == MouseButton::Left {
            if state == ElementState::Pressed {
                if !owns
                    && !self.editor_dragging
                    && let Some(local) = self.editor_local(pos)
                {
                    self.send_editor(lumino_message::EditorAction::Pressed {
                        pos: local,
                        shift: self.modifiers.shift_key(),
                        ctrl: self.modifiers.control_key(),
                    });
                    self.editor_dragging = true;
                }
            } else if self.editor_dragging {
                // 抬起一律收尾：拖拽可能结束在浮层上。
                self.send_editor(lumino_message::EditorAction::Released);
                self.editor_dragging = false;
            }
        }
    }

    fn on_mouse_wheel(&mut self, delta: MouseScrollDelta, scale: f64) {
        let (unit, delta) = match delta {
            MouseScrollDelta::LineDelta(x, y) => (egui::MouseWheelUnit::Line, Vec2::new(x, y)),
            MouseScrollDelta::PixelDelta(delta) => {
                let logical = delta.to_logical::<f32>(scale);
                (egui::MouseWheelUnit::Point, Vec2::new(logical.x, logical.y))
            }
        };
        self.events.push(EguiEvent::MouseWheel {
            unit,
            delta,
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Wheel,
            modifiers: modifiers(self.modifiers),
        });
    }

    fn on_keyboard_input(&mut self, event: KeyEvent) {
        if event.state == ElementState::Pressed
            && let Some(key) = egui_key(&event.logical_key)
        {
            self.events.push(EguiEvent::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: modifiers(self.modifiers),
            });
        }
        if let Some(text) = text_event(event.text.as_deref(), &self.modifiers) {
            self.events.push(text);
        }
    }

    /// 把编辑器画布尺寸同步为「内容区」逻辑尺寸（上一代 布局原本由 widget 写入）。
    fn sync_editor_canvas(&mut self, window: &Window) {
        let Some(root) = self.root.as_mut() else {
            return;
        };
        let size = window.inner_size();
        let (width, height) = canvas_size_for(
            (size.width, size.height),
            window.scale_factor() as f32,
            lumino_ui_egui::layout::SIDEBAR_W,
            lumino_ui_egui::layout::TITLEBAR_H,
            root.toolbar.height,
        );
        root.editor.editor_state.canvas.set_size(width, height);
        // 画布在窗口中的真实原点（左栏右缘 / 标题栏 + 工具栏下缘）：
        // 渲染线程的 `canvas_offset` 与 egui 的输入换算必须同源，否则音符
        // 会画在错误位置（或落到 scissor 之外）。
        root.editor.editor_state.canvas.set_offset(
            lumino_ui_egui::layout::SIDEBAR_W,
            lumino_ui_egui::layout::TITLEBAR_H + root.toolbar.height,
        );
    }

    /// 窗口逻辑坐标 → 编辑器画布局部坐标（画布左上 = 左栏右缘 + 标题栏/工具栏下缘）。
    fn editor_local(&self, pos: Pos2) -> Option<lumino_message::Point2> {
        let left = lumino_ui_egui::layout::SIDEBAR_W;
        let toolbar_h = self
            .root
            .as_ref()
            .map(|root| root.toolbar.height)
            .unwrap_or(72.0);
        let top = lumino_ui_egui::layout::TITLEBAR_H + toolbar_h;
        crate::input_map::editor_local(pos, left, top).map(|(x, y)| lumino_message::Point2 { x, y })
    }

    fn send_editor(&mut self, action: lumino_message::EditorAction) {
        // 指针移动期间每次 `Moved` 都会走这里：只能打 trace，避免 `RUST_LOG=debug`
        // 时把正常日志冲掉。
        tracing::trace!(?action, "native editor action");
        if let Some(root) = self.root.as_mut() {
            root.update(lumino_ui_core::Message::EditorAction(action));
            tracing::trace!(
                "native editor state: tool={:?} track={} count={} doc={}",
                root.editor.editor_state.tool,
                root.editor.editor_state.data.current_track,
                root.editor.editor_state.data.current_track_note_count(),
                root.editor.editor_state.data.document.is_some()
            );
        }
    }

    /// 指针是否被 egui 占住（浮层图层 ∪ 上一帧占用表）。
    fn egui_owns_pointer(&self, pos: Pos2) -> bool {
        let layer = self
            .ctx
            .layer_id_at(pos)
            .is_some_and(|id| id.order != egui::Order::Background);
        layer || self.blocked.iter().any(|rect| rect.contains(pos))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::MouseWheelUnit;
    use lumino_ui_egui::layout::{SIDEBAR_W, TITLEBAR_H};

    #[test]
    fn egui_owns_pointer_uses_blocked_rects() {
        let app = NativeApp {
            blocked: vec![egui::Rect::from_min_size(
                Pos2::new(10.0, 10.0),
                Vec2::new(20.0, 20.0),
            )],
            ..NativeApp::default()
        };
        assert!(app.egui_owns_pointer(Pos2::new(15.0, 15.0)));
        assert!(!app.egui_owns_pointer(Pos2::new(5.0, 5.0)));
    }

    #[test]
    fn mouse_wheel_keeps_unit_and_converts_pixel_delta() {
        let mut app = NativeApp::default();
        app.on_mouse_wheel(MouseScrollDelta::LineDelta(1.0, -2.0), 2.0);
        match app.events.last() {
            Some(EguiEvent::MouseWheel {
                unit: MouseWheelUnit::Line,
                delta,
                ..
            }) => assert_eq!(*delta, Vec2::new(1.0, -2.0)),
            other => panic!("应记录 Line 滚轮事件，实际 {other:?}"),
        }

        app.events.clear();
        app.on_mouse_wheel(
            MouseScrollDelta::PixelDelta(PhysicalPosition::new(10.0, 20.0)),
            2.0,
        );
        match app.events.last() {
            Some(EguiEvent::MouseWheel {
                unit: MouseWheelUnit::Point,
                delta,
                ..
            }) => assert_eq!(*delta, Vec2::new(5.0, 10.0)),
            other => panic!("应把像素增量按 DPI 转成逻辑点，实际 {other:?}"),
        }
    }

    #[test]
    fn mouse_wheel_pixel_delta_keeps_point_unit() {
        let mut app = NativeApp::default();
        app.on_mouse_wheel(
            MouseScrollDelta::PixelDelta(PhysicalPosition::new(12.0, -8.0)),
            2.0,
        );
        match app.events.last() {
            Some(EguiEvent::MouseWheel {
                unit: MouseWheelUnit::Point,
                delta,
                ..
            }) => {
                // 物理像素按 DPI 换算成逻辑点：12/2=6、-8/2=-4。
                assert_eq!(*delta, Vec2::new(6.0, -4.0));
            }
            other => panic!("应记录 Point 滚轮事件，实际 {other:?}"),
        }
    }

    #[test]
    fn egui_owns_pointer_boundary_is_inclusive() {
        let app = NativeApp {
            blocked: vec![egui::Rect::from_min_size(
                Pos2::new(10.0, 10.0),
                Vec2::new(20.0, 20.0),
            )],
            ..NativeApp::default()
        };
        assert!(app.egui_owns_pointer(Pos2::new(10.0, 10.0)));
        assert!(app.egui_owns_pointer(Pos2::new(30.0, 30.0)));
        assert!(!app.egui_owns_pointer(Pos2::new(30.1, 30.0)));
    }

    /// 画布区域内的指针逻辑坐标（root 为空时默认工具栏高度 72 生效）。
    fn canvas_pointer() -> Pos2 {
        Pos2::new(SIDEBAR_W + 10.0, TITLEBAR_H + 72.0 + 10.0)
    }

    #[test]
    fn cursor_moved_converts_physical_to_logical_and_records_event() {
        let mut app = NativeApp::default();
        app.on_cursor_moved(PhysicalPosition::new(100.0, 50.0), 2.0);

        let pointer = app.pointer.expect("光标移动后应记录指针逻辑坐标");
        assert!(
            (pointer.x - 50.0).abs() < 0.001,
            "物理横坐标应按缩放除 2，实际 {}",
            pointer.x
        );
        assert!(
            (pointer.y - 25.0).abs() < 0.001,
            "物理纵坐标应按缩放除 2，实际 {}",
            pointer.y
        );
        assert_eq!(app.events.len(), 1, "光标移动应只追加一条指针事件");
        match app.events.last() {
            Some(EguiEvent::PointerMoved(moved)) => {
                assert!(
                    (moved.x - 50.0).abs() < 0.001 && (moved.y - 25.0).abs() < 0.001,
                    "PointerMoved 应携带逻辑坐标，实际 {moved:?}"
                );
            }
            other => panic!("应记录 PointerMoved 事件，实际 {other:?}"),
        }
    }

    #[test]
    fn mouse_input_without_pointer_is_noop() {
        let mut app = NativeApp::default();
        assert!(app.pointer.is_none(), "默认构造不应有指针位置");

        app.on_mouse_input(ElementState::Pressed, MouseButton::Left);
        assert!(app.events.is_empty(), "无指针按下不应追加事件");
        assert!(!app.editor_dragging, "无指针按下不应启动拖拽");

        app.on_mouse_input(ElementState::Released, MouseButton::Left);
        assert!(app.events.is_empty(), "无指针松开不应追加事件");
        assert!(!app.editor_dragging, "无指针松开不应改变拖拽状态");
    }

    #[test]
    fn mouse_press_inside_blocked_rect_records_event_without_dragging() {
        let pos = canvas_pointer();
        let mut app = NativeApp {
            pointer: Some(pos),
            blocked: vec![egui::Rect::from_min_size(
                Pos2::new(pos.x - 5.0, pos.y - 5.0),
                Vec2::new(20.0, 20.0),
            )],
            ..NativeApp::default()
        };

        app.on_mouse_input(ElementState::Pressed, MouseButton::Left);

        assert!(!app.editor_dragging, "被遮挡区域按下不应进入编辑器拖拽");
        match app.events.last() {
            Some(EguiEvent::PointerButton {
                pos: recorded,
                button: egui::PointerButton::Primary,
                pressed: true,
                ..
            }) => {
                assert!(
                    (recorded.x - pos.x).abs() < 0.001 && (recorded.y - pos.y).abs() < 0.001,
                    "PointerButton 应记录按下位置，实际 {recorded:?}"
                );
            }
            other => panic!("被遮挡按下仍应记录 PointerButton，实际 {other:?}"),
        }
    }

    #[test]
    fn mouse_press_on_canvas_starts_and_release_ends_dragging() {
        let mut app = NativeApp {
            pointer: Some(canvas_pointer()),
            ..NativeApp::default()
        };

        app.on_mouse_input(ElementState::Pressed, MouseButton::Left);
        assert!(app.editor_dragging, "画布区域左键按下应进入拖拽");

        app.on_mouse_input(ElementState::Released, MouseButton::Left);
        assert!(!app.editor_dragging, "左键松开应复位拖拽状态");
        assert_eq!(app.events.len(), 2, "按下与松开都应记录指针按键事件");
        match (&app.events[0], &app.events[1]) {
            (
                EguiEvent::PointerButton { pressed: true, .. },
                EguiEvent::PointerButton { pressed: false, .. },
            ) => {}
            other => panic!("应依次记录按下与松开，实际 {other:?}"),
        }
    }

    #[test]
    fn editor_local_uses_default_toolbar_height_without_root() {
        let app = NativeApp::default();
        let top = TITLEBAR_H + 72.0;

        let origin = app
            .editor_local(Pos2::new(SIDEBAR_W, top))
            .expect("恰好落在画布原点应得到局部坐标");
        assert!(
            origin.x.abs() < 0.001 && origin.y.abs() < 0.001,
            "画布原点局部坐标应为 (0, 0)，实际 {origin:?}"
        );
        assert_eq!(
            app.editor_local(Pos2::new(SIDEBAR_W - 0.5, top + 10.0)),
            None,
            "左栏区域不应映射到画布"
        );
        assert_eq!(
            app.editor_local(Pos2::new(SIDEBAR_W + 10.0, top - 0.5)),
            None,
            "标题栏与工具栏区域不应映射到画布"
        );
        let local = app
            .editor_local(Pos2::new(SIDEBAR_W + 12.5, top + 7.5))
            .expect("画布内坐标应映射到局部坐标");
        assert!(
            (local.x - 12.5).abs() < 0.001 && (local.y - 7.5).abs() < 0.001,
            "画布内坐标应减去画布原点偏移，实际 {local:?}"
        );
    }
}
