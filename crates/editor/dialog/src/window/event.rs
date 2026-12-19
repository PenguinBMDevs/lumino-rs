//! 对话框窗口 - 事件处理与窗口动作

use lumino_ui::host::DialogResult;
use lumino_ui::state::root_state::DialogType;
use lumino_ui::window::TrafficAction;
use winit::event::WindowEvent;

use super::DialogWindow;

impl DialogWindow {
    /// 处理窗口事件
    pub fn handle_event(&mut self, event: WindowEvent) {
        // 先把事件交给 egui：对话框的输入框 / 下拉 / 浮层同样由它翻译。
        // 克隆窗口句柄，避免闭包同时借用 `egui_input` 与 `window` 两个字段。
        let window = self.native.window.clone();
        let egui = self
            .egui_input
            .as_mut()
            .map(|input| input.on_window_event(&window, &event))
            .unwrap_or_default();

        match &event {
            WindowEvent::Resized(size) => {
                self.apply_window_size(size.width, size.height);
            }
            // REF-001 G-1：`ScaleFactorChanged` 不一定伴随 `Resized`（物理尺寸可能
            // 不变，只有 DPI 变）。视口里缓存着缩放因子，必须按当前窗口状态重建，
            // 否则布局按旧 DPI 换算、渲染按旧 DPI 缩放，而光标用的是新 DPI。
            WindowEvent::ScaleFactorChanged { .. } => {
                let size = self.native.window.inner_size();
                self.apply_window_size(size.width, size.height);
            }
            WindowEvent::CloseRequested => {
                self.should_close = true;
            }
            // 用户插拔 MIDI 设备后切回设置窗：焦点事件是无需额外定时器的
            // 天然刷新点（音频页另有 3 秒节流自动扫描兜底）。
            WindowEvent::Focused(true) => {
                if self.dialog_type == DialogType::Settings
                    && let Some(ui) = self.ui.as_mut()
                {
                    ui.refresh_midi_input_devices();
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                if let Some(ui) = self.ui.as_mut() {
                    ui.cursor_moved(*position);
                }
            }
            // 纯触屏平台（Android）没有 `CursorMoved`，指针位置只能由 `Touch` 驱动。
            // 不在这里同步，对话框 Host 的 `cursor` 会一直是 `Unavailable`
            // （`window_ctx.rs:44`），其下所有控件按 `cursor.is_over()` 判定失败
            // ⇒ 设置/导出/进度等对话框在触摸设备上整块点不动。
            WindowEvent::Touch(touch) => {
                if let Some(ui) = self.ui.as_mut() {
                    ui.cursor_moved(touch.location);
                }
            }
            _ => {}
        }

        if let Some(ui) = self.ui.as_mut() {
            ui.handle_events(
                event,
                winit::keyboard::ModifiersState::default(),
                egui.consumed,
            );
        }
    }

    /// 应用物理尺寸变化（`Resized` 与 `ScaleFactorChanged` 共用）
    ///
    /// `ui.resize` 会按**当前** `scale_factor()` 重建视口并置脏，因此 DPI 变化
    /// 走同一条路径即可自愈；对话框的重绘由 `DialogManager::update` 逐帧驱动，
    /// 这里不发 `request_redraw`（历史上无条件请求重绘造成过 GPU 满载自循环）。
    fn apply_window_size(&mut self, width: u32, height: u32) {
        if width == 0 || height == 0 {
            return;
        }
        if let Some(ui) = self.ui.as_mut() {
            ui.resize(width, height);
            self.native.gfx.resize(width, height);
        }
    }

    /// 应用自制标题栏产生的窗口动作（关闭 / 最小化 / 拖动）
    ///
    /// 无边框模式下，系统标题栏已移除，窗口控制完全由 上一代 渲染的自制
    /// 标题栏（`Titlebar`）承担：红绿灯按钮与拖动区通过 `window::Event`
    /// 消息，由 `Host::process_message` 写入 `pending_window_action` /
    /// `pending_drag`。这些动作必须在 `redraw()`（事件队列已被消费）之后
    /// 取出并应用到真实的 winit 窗口。
    ///
    /// 与 `WindowManager::handle_window_actions` 的关键差异：对话框的 `Close`
    /// **不会退出事件循环**，仅标记 `should_close`，由 runner 负责关闭该对话框。
    pub fn apply_window_actions(&mut self) {
        let (action, drag) = match self.ui.as_mut() {
            Some(ui) => (ui.take_window_action(), ui.take_drag()),
            None => (None, false),
        };

        if let Some(action) = action {
            match action {
                TrafficAction::Close => {
                    // 关闭对话框（不退出整个事件循环）
                    self.should_close = true;
                }
                TrafficAction::Minimize => {
                    self.native.window.set_minimized(true);
                }
                TrafficAction::ToggleMaximize => {
                    // 不可缩放的对话框无需响应最大化
                    if self.native.window.is_resizable() {
                        let is_max = self.native.window.is_maximized();
                        self.native.window.set_maximized(!is_max);
                    }
                }
            }
        }

        if drag && let Err(e) = self.native.window.drag_window() {
            tracing::warn!("拖动对话框窗口失败: {}", e);
            if let Some(ui) = self.ui.as_mut() {
                ui.release_left_mouse_button();
            }
        }
    }

    /// 检查并获取对话框结果（需在 handle_event 之后调用）
    pub fn check_result(&mut self) -> Option<DialogResult> {
        if let Some(ui) = self.ui.as_mut()
            && let Some(result) = ui.root_mut().take_dialog_result()
        {
            // 永久删除音轨缓存后对话框保持开启（Runner 会刷新条目列表，支持连续操作）；
            // 其余结果沿用"取到结果即关闭"的默认行为。
            let keep_open = keep_open_after_result(&result);
            self.result_data = Some(result);
            if !keep_open {
                self.should_close = true;
            }
            return self.result_data.take();
        }
        None
    }
}

/// 取到结果后是否保持窗口开启。
///
/// 永久删除音轨与形状抽屉插入都支持连续操作：结果被 runner 消费后窗口继续
/// 接收输入，由用户显式关闭；其余结果沿用「取到即关闭」。
fn keep_open_after_result(result: &DialogResult) -> bool {
    matches!(
        result,
        DialogResult::RecoverTrackPermanentlyDelete { .. }
            | DialogResult::InsertShapeDrawing { .. }
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use lumino_core::shape::ShapeDrawing;
    use lumino_ui::host::ShapeInsertOptions;

    fn shape_drawing() -> ShapeDrawing {
        ShapeDrawing {
            id: "id".to_owned(),
            name: "shape".to_owned(),
            strokes: Vec::new(),
            areas: Vec::new(),
            roles: Vec::new(),
            fill: Default::default(),
            gate_beats: 1.0 / 16.0,
            align: Default::default(),
            ends: Default::default(),
            union: false,
            apart: false,
            borders: false,
        }
    }

    #[test]
    fn permanent_delete_keeps_dialog_open() {
        assert!(keep_open_after_result(
            &DialogResult::RecoverTrackPermanentlyDelete {
                path: std::path::PathBuf::new(),
                track_id: 0,
            }
        ));
    }

    #[test]
    fn shape_insert_keeps_dialog_open() {
        assert!(keep_open_after_result(&DialogResult::InsertShapeDrawing {
            drawing: Box::new(shape_drawing()),
            options: ShapeInsertOptions::default(),
        }));
    }

    #[test]
    fn ordinary_results_close_dialog() {
        assert!(!keep_open_after_result(&DialogResult::Cancel));
        assert!(!keep_open_after_result(&DialogResult::LoadConfirm));
        assert!(!keep_open_after_result(
            &DialogResult::MaterialDeleteConfirm { index: 0 }
        ));
    }
}
