//! Host 窗口事件处理子模块 — 事件转换、队列处理与 UI 状态门控

use winit;

use super::touch::TouchRouting;
use crate::host::Host;
use crate::message;

impl Host {
    // ─── handle_events 子方法 ────────────────────────────────────────
    fn handle_resized_event(&mut self) {
        // 最大化/还原时设置保护标志，防止路由被意外切换
        // 后续在 process_frame_preparation 中清除
        self.root.window_resize_guard = true;
        self.route_message(message::Window::maximized(
            self.window_ctx.window.is_maximized(),
        ));
    }

    fn handle_focused_event(&mut self, focused: bool) {
        if !focused {
            // 失焦时 IME 状态可能收不到 Disabled（系统直接切走焦点），主动复位，
            // 否则回到窗口后裸字母快捷键会一直失效。
            self.ime_active = false;
            // 失焦时 Shift 的 Released 也可能收不到：主工具与工具栏都不能残留约束态。
            self.root.editor.set_shift_pressed(false);
            self.root.toolbar.shift_pressed = false;
            self.dispatch_canvas_focus_lost();
        }
        // 重新获得焦点后的光标由 `egui-winit` 自己处理：指针离开窗口时它会丢弃
        // 光标缓存，下一帧重新应用，宿主不再维护第二份 `applied_cursor`。
        self.route_message(message::Window::focused(focused));
    }

    // ─── handle_events 主入口 ────────────────────────────────────────

    /// 处理窗口事件
    ///
    /// `egui_consumed` 由窗口宿主向 `egui_winit` 查询得出（文本编辑中按 Tab、
    /// 输入框里的可打印字符都会被 egui 消费）。本函数只负责把**未消费**的部分
    /// 翻译给画布 / 快捷键 / 触摸手势，不再维护第二份输入状态。
    pub fn handle_events(
        &mut self,
        event: winit::event::WindowEvent,
        modifiers: winit::keyboard::ModifiersState,
        egui_consumed: bool,
    ) {
        // 内嵌对话框是模态层：窗口生命周期/拖动由内嵌层处理，主画布、
        // 快捷键、滚轮全部不响应；egui 输入在更早的 EguiInput 已消费。
        if !self.embedded_dialogs.is_empty() || self.root.state.embedded_progress_visible {
            self.handle_embedded_dialog_event(&event, modifiers, egui_consumed);
            return;
        }

        use winit::event::WindowEvent::*;

        match &event {
            Resized(_) => self.handle_resized_event(),
            Focused(r) => self.handle_focused_event(*r),
            CursorEntered { .. } => {
                // 光标重新进入窗口：`egui-winit` 在指针离开时会重置缓存，
                // 下一帧自然重应用；宿主不再需要额外的光标缓存。
            }
            KeyboardInput { event, .. } => {
                // egui 正在编辑文本（输入框 / 文本框）时，按键只给 egui：
                // 否则裸字母会切工具（B/C/E/S…）、Ctrl+C 会复制音符，输入框直接失控。
                if !egui_consumed {
                    self.handle_keyboard_input_event(event, modifiers);
                }
            }
            Ime(ime) => {
                // egui 文本框获得焦点时 `egui-winit` 会 set_ime_allowed(true)，
                // winit 随之发 Ime::Enabled；失焦发 Disabled。裸字母快捷键据此让路。
                match ime {
                    winit::event::Ime::Enabled => self.ime_active = true,
                    winit::event::Ime::Disabled => self.ime_active = false,
                    _ => {}
                }
            }
            MouseInput { state, button, .. } => {
                self.handle_mouse_input_event(*state, *button);
            }
            MouseWheel { delta, .. } => {
                use winit::event::MouseScrollDelta;
                let (dx, dy, precise) = match delta {
                    MouseScrollDelta::LineDelta(x, y) => (*x, *y, false),
                    MouseScrollDelta::PixelDelta(position) => {
                        (position.x as f32, position.y as f32, true)
                    }
                };
                // egui 浮层（菜单 / 弹层 / 模态）内的滚轮只给 egui（ScrollArea / 列表），
                // 不能再驱动画布缩放。
                if !self.egui_owns_pointer() {
                    self.dispatch_canvas_wheel(dx, dy, precise);
                }
            }
            ModifiersChanged(new_modifiers) => {
                self.handle_modifiers_changed_event(new_modifiers);
                self.dispatch_canvas_modifiers(new_modifiers.state());
            }
            winit::event::WindowEvent::Touch(touch) => {
                // 触摸手势层：单指合成指针并同步窗口级按下/抬起；
                // 双指缩放/平移期一律消费（不产生任何指针事件）；
                // 长按已模拟右键时，抬手只补右键释放
                match self.handle_touch(touch) {
                    TouchRouting::Pointer => {}
                    TouchRouting::Consumed => return,
                    TouchRouting::RightRelease => {
                        self.release_touch_right_button(touch);
                        return;
                    }
                }
            }
            PinchGesture { delta, phase, .. } => {
                // 触摸板捏合（C）直接处理，不走 上一代 conversion（被过滤）
                self.handle_pinch_gesture(*delta, *phase);
                // 捏合已消费，不再进入 上一代 队列
                return;
            }
            _ => (),
        }

        // 触摸链路真机诊断（log 门面在 Android 可见）：只对触摸打点，
        // 桌面鼠标不产生额外日志。
        if matches!(event, winit::event::WindowEvent::Touch(_)) {
            let available = self.window_ctx.cursor.position().is_some();
            let pos = self.window_ctx.cursor.position();
            log::debug!("[TOUCH] 事件已处理 cursor_available={available} cursor={pos:?}");
        }
    }

    // ─── 事件队列处理 ────────────────────────────────────────────────

    /// 处理待处理的事件队列
    ///
    /// widget 树**不再构建**（egui 已是唯一的绘制与输入通道）：窗口事件由窗口
    /// 宿主的 `EguiInput`（egui）与 winit 直连（画布 / 快捷键 / 触摸手势）分食，
    /// 本队列只作为历史缓冲，逐帧清空。触摸长按判定仍需每帧轮询。
    pub(crate) fn process_pending_events(&mut self) {
        puffin::profile_function!();

        // 触摸长按判定必须排在清空之前：长按期间没有任何窗口事件，事件队列是空的，
        // 只有定时唤醒这一帧能把它判出来。
        self.poll_touch_long_press();
    }
}
