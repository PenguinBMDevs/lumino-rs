//! 通用浮窗生命周期基类
//!
//! 将进度窗 / 云进度窗 / 设备警告窗三套重复的窗口创建、事件泵、重绘、resize、
//! 重绑与关闭收敛为单份实现。规格差异全部走 [`OverlaySpec`]，关闭语义走
//! [`ClosePolicy`]。

use std::sync::Arc;

use winit::{
    dpi::{LogicalSize, PhysicalPosition, PhysicalSize, Position},
    event::WindowEvent,
    event_loop::ActiveEventLoop,
    window::{Window, WindowButtons, WindowId},
};

use lumino_core::storage::config::UiConfig;
use lumino_ui::window::TrafficAction;
use lumino_ui_runtime::{NativeWindow, WindowSpec};

/// 关闭语义：立即释放，或置标志交调用方决策（设备警告窗）。
#[derive(Clone, Copy)]
pub(crate) enum ClosePolicy {
    /// 立即关闭窗口并释放资源（进度窗 / 云进度窗）
    Immediate,
    /// 置 `close_requested`，由调用方 `take_close_requested` 决策（设备警告窗）
    Flag,
}

/// 浮窗规格：三套窗口的全部差异项。
pub(crate) struct OverlaySpec {
    pub(crate) size: LogicalSize<u32>,
    pub(crate) title: String,
    pub(crate) resizable: bool,
    pub(crate) buttons: Option<WindowButtons>,
    pub(crate) close_policy: ClosePolicy,
    /// 光标 / 触屏 / 其它输入事件后是否追加重绘（设备警告窗策略）
    pub(crate) redraw_on_input: bool,
    /// 创建完成后是否立即请求重绘（设备警告窗策略）
    pub(crate) initial_redraw: bool,
}

/// 浮窗规格 → 运行时窗口规格（保留锚点覆盖定位与主窗标题栏配置）。
fn overlay_window_spec(
    ui_config: &UiConfig,
    spec: &OverlaySpec,
    anchor: Option<&Window>,
) -> WindowSpec {
    // 覆盖型定位：窗口中心对齐锚点窗口中心（云进度窗策略）。
    let position = anchor.and_then(|anchor| {
        let Ok(pos) = anchor.outer_position() else {
            return None;
        };
        let anchor_size = anchor.outer_size();
        let x = pos.x + anchor_size.width as i32 / 2 - spec.size.width as i32 / 2;
        let y = pos.y + anchor_size.height as i32 / 2 - spec.size.height as i32 / 2;
        Some(Position::Physical(PhysicalPosition { x, y }))
    });

    WindowSpec {
        title: spec.title.clone(),
        inner_size: spec.size,
        min_inner_size: None,
        visible: true,
        resizable: spec.resizable,
        maximized: false,
        position,
        enabled_buttons: spec.buttons,
        native_titlebar: ui_config.use_native_titlebar,
    }
}

/// 通用浮窗：运行时窗口宿主 + Host + egui 输入缓冲。
pub(crate) struct OverlayWindow {
    native: Option<NativeWindow>,
    ui: Option<lumino_ui::Host>,
    egui_input: lumino_ui_runtime::EguiInput,
    modifiers: winit::keyboard::ModifiersState,
    close_policy: ClosePolicy,
    redraw_on_input: bool,
    /// `ClosePolicy::Flag` 下由关闭动作置位，交调用方取走
    close_requested: bool,
}

impl OverlayWindow {
    /// 按规格创建浮窗（标准 Host）；锚点存在时居中覆盖。
    pub(crate) fn create(
        event_loop: &ActiveEventLoop,
        ui_config: &UiConfig,
        spec: &OverlaySpec,
        anchor: Option<&Window>,
    ) -> Result<Self, String> {
        Self::create_with_host(event_loop, ui_config, spec, anchor, |window, gfx, size| {
            lumino_ui::Host::new(
                lumino_ui::host::host_window(Arc::clone(window)),
                size.width,
                size.height,
                ui_config,
                gfx,
                true,
            )
        })
    }

    /// 按规格创建浮窗；Host 构造由调用方提供（设备警告窗用专用构造器）。
    pub(crate) fn create_with_host(
        event_loop: &ActiveEventLoop,
        ui_config: &UiConfig,
        spec: &OverlaySpec,
        anchor: Option<&Window>,
        build_host: impl FnOnce(
            &Arc<Window>,
            &lumino_gfx::Context,
            PhysicalSize<u32>,
        ) -> lumino_ui::Host,
    ) -> Result<Self, String> {
        // Android 单窗口：任何浮窗都不允许创建第二个 winit 窗口。
        if cfg!(target_os = "android") {
            return Err("Android 不支持独立浮窗，应走主窗口内嵌层".to_string());
        }
        let native =
            NativeWindow::create_with(event_loop, overlay_window_spec(ui_config, spec, anchor))
                .map_err(|e| format!("创建浮窗失败: {e}"))?;
        let window = Arc::clone(&native.window);
        let physical_size = native.size;

        let ui = build_host(&window, &native.gfx, physical_size);
        let egui_input = lumino_ui_runtime::EguiInput::new(
            ui.egui_context(),
            &window,
            Some(native.gfx.device.limits().max_texture_dimension_2d as usize),
        );
        if spec.initial_redraw {
            window.request_redraw();
        }

        Ok(Self {
            native: Some(native),
            ui: Some(ui),
            egui_input,
            modifiers: winit::keyboard::ModifiersState::default(),
            close_policy: spec.close_policy,
            redraw_on_input: spec.redraw_on_input,
            close_requested: false,
        })
    }

    /// 是否为该浮窗的窗口 ID
    pub(crate) fn is_window(&self, window_id: WindowId) -> bool {
        self.native
            .as_ref()
            .is_some_and(|native| native.window.id() == window_id)
    }

    /// REND-019 PR-C：重连——浮窗存活时重绑到新 device（不存在则 no-op）。
    pub(crate) fn rebind_gpu(&mut self, epoch: lumino_gfx::GpuEpoch, gpu: &lumino_gfx::SharedGpu) {
        if let Some(native) = self.native.as_mut() {
            native.gfx.rebind_device(epoch, gpu);
        }
        if let Some(ui) = self.ui.as_mut() {
            ui.rebind_gpu(epoch, gpu);
        }
    }

    /// 处理浮窗事件
    pub(crate) fn handle_event(&mut self, event: WindowEvent) {
        let Some(window) = self
            .native
            .as_ref()
            .map(|native| Arc::clone(&native.window))
        else {
            return;
        };

        // 先把事件交给 egui：浮窗里的输入框 / 按钮同样由它翻译。
        let egui = self.egui_input.on_window_event(&window, &event);
        // `RedrawRequested` 已在下面的分支里绘制，不能据 `repaint` 再排一帧（自旋）；
        // `CloseRequested` 之后窗口已销毁，不再请求重绘。
        let repaint_guard = !matches!(
            event,
            WindowEvent::RedrawRequested | WindowEvent::CloseRequested
        );

        match event {
            WindowEvent::RedrawRequested => {
                self.handle_redraw(&window);
                // 必须在 redraw（事件队列已消费）之后应用标题栏动作
                self.apply_window_actions();
            }
            WindowEvent::CursorMoved { position, .. } => {
                if let Some(ref mut ui) = self.ui {
                    ui.cursor_moved(position);
                }
                if self.redraw_on_input {
                    window.request_redraw();
                }
            }
            // 纯触屏平台（Android）没有 `CursorMoved`：指针位置必须由 `Touch` 驱动
            WindowEvent::Touch(touch) => {
                if let Some(ref mut ui) = self.ui {
                    ui.cursor_moved(touch.location);
                }
                if self.redraw_on_input {
                    window.request_redraw();
                }
            }
            WindowEvent::ModifiersChanged(new_modifiers) => {
                self.modifiers = new_modifiers.state();
            }
            WindowEvent::Resized(size) => {
                self.handle_resize(size, &window);
            }
            WindowEvent::ScaleFactorChanged { .. } => {
                // REF-001 G-1：DPI 变化可能不伴随 `Resized`（物理尺寸不变）
                let size = window.inner_size();
                self.handle_resize(size, &window);
            }
            WindowEvent::CloseRequested => match self.close_policy {
                ClosePolicy::Immediate => self.close(),
                ClosePolicy::Flag => self.close_requested = true,
            },
            _ => {
                if let Some(ref mut ui) = self.ui {
                    ui.handle_events(event, self.modifiers, egui.consumed);
                }
                if self.redraw_on_input {
                    window.request_redraw();
                }
            }
        }

        // egui 请求的重绘（悬停态 / 弹层测量）与旧「任何输入事件都补一帧」等价。
        if egui.repaint && repaint_guard {
            window.request_redraw();
        }
    }

    /// 处理重绘
    fn handle_redraw(&mut self, window: &Arc<Window>) {
        let input = self.egui_input.take_input(window);
        let (Some(ui), Some(native)) = (self.ui.as_mut(), self.native.as_ref()) else {
            return;
        };
        let gfx = &native.gfx;
        match gfx.with_frame(|frame, view| ui.redraw_requested(frame, view, gfx, input)) {
            Ok(Some(output)) => {
                // 光标 / IME / 剪贴板 / OpenUrl 统一由官方桥落地。
                self.egui_input.handle_platform_output(window, output);
            }
            Ok(None) => {}
            Err(e) => {
                // REND-019（PR-A §1.6）：仅可恢复错误安排重绘；
                // Lost/OOM 已置停帧标志（等重连），禁止盲重绘忙循环
                if gfx.handle_frame_error(&e).should_redraw() {
                    window.request_redraw();
                }
            }
        }
    }

    /// 应用自制标题栏产生的窗口动作（关闭 / 最小化 / 拖动）
    fn apply_window_actions(&mut self) {
        let (action, drag) = match self.ui.as_mut() {
            Some(ui) => (ui.take_window_action(), ui.take_drag()),
            None => (None, false),
        };

        if let Some(action) = action {
            match action {
                TrafficAction::Close => match self.close_policy {
                    ClosePolicy::Immediate => self.close(),
                    ClosePolicy::Flag => self.close_requested = true,
                },
                TrafficAction::Minimize => {
                    if let Some(native) = self.native.as_ref() {
                        native.window.set_minimized(true);
                    }
                }
                TrafficAction::ToggleMaximize => {
                    // 浮窗通常不可缩放；is_resizable() 兜底保留原行为
                    if let Some(native) = self.native.as_ref()
                        && native.window.is_resizable()
                    {
                        let is_max = native.window.is_maximized();
                        native.window.set_maximized(!is_max);
                    }
                }
            }
        }

        if drag
            && let Some(native) = self.native.as_ref()
            && let Err(e) = native.window.drag_window()
        {
            tracing::warn!("拖动浮窗失败: {}", e);
            if let Some(ui) = self.ui.as_mut() {
                ui.release_left_mouse_button();
            }
        }
    }

    /// 处理大小改变
    fn handle_resize(&mut self, size: PhysicalSize<u32>, window: &Arc<Window>) {
        if let Some(ref mut ui) = self.ui {
            ui.resize(size.width, size.height);
        }
        if let Some(ref mut native) = self.native {
            native.gfx.resize(size.width, size.height);
        }
        window.request_redraw();
    }

    /// 关闭并释放窗口资源
    pub(crate) fn close(&mut self) {
        self.native = None;
        self.ui = None;
    }

    /// 窗口是否已关闭（薄壳据此同步清理自身状态）
    pub(crate) fn is_closed(&self) -> bool {
        self.native.is_none()
    }

    /// 更新浮窗进度显示
    pub(crate) fn update_progress(&mut self, progress: Option<(String, f64)>) {
        if let Some(ref mut ui) = self.ui {
            ui.update_progress(progress);
        }
    }

    /// 请求浮窗重绘
    pub(crate) fn request_redraw(&self) {
        if let Some(native) = self.native.as_ref() {
            native.window.request_redraw();
        }
    }

    /// 可变 Host 访问（设备警告窗取用户选择用）
    pub(crate) fn ui_mut(&mut self) -> Option<&mut lumino_ui::Host> {
        self.ui.as_mut()
    }

    /// 取走关闭标志（设备警告窗用）
    pub(crate) fn take_close_requested(&mut self) -> bool {
        std::mem::take(&mut self.close_requested)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlay_window_spec_maps_fields_and_titlebar_config() {
        let mut ui_config = UiConfig::default();
        let spec = OverlaySpec {
            size: LogicalSize::new(500, 200),
            title: "进度".to_owned(),
            resizable: false,
            buttons: Some(WindowButtons::CLOSE | WindowButtons::MINIMIZE),
            close_policy: ClosePolicy::Immediate,
            redraw_on_input: false,
            initial_redraw: false,
        };

        let window_spec = overlay_window_spec(&ui_config, &spec, None);
        assert_eq!(window_spec.title, "进度");
        assert_eq!(window_spec.inner_size, LogicalSize::new(500, 200));
        assert!(window_spec.visible);
        assert!(!window_spec.resizable);
        assert!(!window_spec.maximized);
        assert_eq!(
            window_spec.enabled_buttons,
            Some(WindowButtons::CLOSE | WindowButtons::MINIMIZE)
        );
        assert_eq!(window_spec.position, None);
        assert!(!window_spec.native_titlebar);

        ui_config.use_native_titlebar = true;
        let native_spec = overlay_window_spec(&ui_config, &spec, None);
        assert!(native_spec.native_titlebar);
    }
}
