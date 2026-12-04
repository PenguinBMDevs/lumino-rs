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
    window::{Window, WindowAttributes, WindowButtons, WindowId},
};

use lumino_core::storage::config::UiConfig;
use lumino_ui::window::TrafficAction;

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

/// 通用浮窗：窗口 + 图形上下文 + Host + egui 输入缓冲。
pub(crate) struct OverlayWindow {
    window: Option<Arc<Window>>,
    gfx: Option<lumino_gfx::Context>,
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
        let size = spec.size;
        let mut attributes = WindowAttributes::default()
            .with_inner_size(size)
            .with_title(spec.title.clone())
            .with_visible(true)
            .with_resizable(spec.resizable);
        if let Some(buttons) = spec.buttons {
            attributes = attributes.with_enabled_buttons(buttons);
        }

        // 浮窗跟随主窗口的标题栏配置（三份拷贝原有逻辑，逐字收敛）
        #[cfg(target_os = "windows")]
        {
            use winit::platform::windows::WindowAttributesExtWindows;
            attributes = if ui_config.use_native_titlebar {
                attributes.with_decorations(true)
            } else {
                attributes
                    .with_decorations(false)
                    .with_undecorated_shadow(true)
            };
        }
        #[cfg(target_os = "macos")]
        {
            use winit::platform::macos::WindowAttributesExtMacOS;
            if !ui_config.use_native_titlebar {
                attributes = attributes
                    .with_titlebar_transparent(true)
                    .with_fullsize_content_view(true);
            }
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        {
            attributes = attributes.with_decorations(ui_config.use_native_titlebar);
        }

        // 覆盖型定位：窗口中心对齐锚点窗口中心（云进度窗策略）
        if let Some(anchor) = anchor
            && let Ok(pos) = anchor.outer_position()
        {
            let anchor_size = anchor.outer_size();
            let x = pos.x + anchor_size.width as i32 / 2 - size.width as i32 / 2;
            let y = pos.y + anchor_size.height as i32 / 2 - size.height as i32 / 2;
            attributes = attributes.with_position(Position::Physical(PhysicalPosition { x, y }));
        }

        let window = Arc::new(
            event_loop
                .create_window(attributes)
                .map_err(|e| format!("创建浮窗失败: {e}"))?,
        );
        let physical_size = window.inner_size();

        let gfx = lumino_gfx::Context::new_blocking(
            {
                let window = Arc::clone(&window);
                move |instance| instance.create_surface(Arc::clone(&window))
            },
            physical_size.width,
            physical_size.height,
        )
        .map_err(|e| format!("初始化浮窗图形上下文失败: {e}"))?;

        let ui = build_host(&window, &gfx, physical_size);
        let egui_input = lumino_ui_runtime::EguiInput::new(
            ui.egui_context(),
            &window,
            Some(gfx.device.limits().max_texture_dimension_2d as usize),
        );
        if spec.initial_redraw {
            window.request_redraw();
        }

        Ok(Self {
            window: Some(window),
            gfx: Some(gfx),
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
        self.window.as_ref().is_some_and(|w| w.id() == window_id)
    }

    /// REND-019 PR-C：重连——浮窗存活时重绑到新 device（不存在则 no-op）。
    pub(crate) fn rebind_gpu(&mut self, epoch: lumino_gfx::GpuEpoch, gpu: &lumino_gfx::SharedGpu) {
        if let Some(gfx) = self.gfx.as_mut() {
            gfx.rebind_device(epoch, gpu);
        }
        if let Some(ui) = self.ui.as_mut() {
            ui.rebind_gpu(epoch, gpu);
        }
    }

    /// 处理浮窗事件
    pub(crate) fn handle_event(&mut self, event: WindowEvent) {
        let Some(window) = self.window.clone() else {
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
        let (Some(ui), Some(gfx)) = (self.ui.as_mut(), self.gfx.as_ref()) else {
            return;
        };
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
                    if let Some(window) = self.window.as_ref() {
                        window.set_minimized(true);
                    }
                }
                TrafficAction::ToggleMaximize => {
                    // 浮窗通常不可缩放；is_resizable() 兜底保留原行为
                    if let Some(window) = self.window.as_ref()
                        && window.is_resizable()
                    {
                        let is_max = window.is_maximized();
                        window.set_maximized(!is_max);
                    }
                }
            }
        }

        if drag
            && let Some(window) = self.window.clone()
            && let Err(e) = window.drag_window()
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
        if let Some(ref mut gfx) = self.gfx {
            gfx.resize(size.width, size.height);
        }
        window.request_redraw();
    }

    /// 关闭并释放窗口资源
    pub(crate) fn close(&mut self) {
        self.window = None;
        self.gfx = None;
        self.ui = None;
    }

    /// 窗口是否已关闭（薄壳据此同步清理自身状态）
    pub(crate) fn is_closed(&self) -> bool {
        self.window.is_none()
    }

    /// 更新浮窗进度显示
    pub(crate) fn update_progress(&mut self, progress: Option<(String, f64)>) {
        if let Some(ref mut ui) = self.ui {
            ui.update_progress(progress);
        }
    }

    /// 请求浮窗重绘
    pub(crate) fn request_redraw(&self) {
        if let Some(ref window) = self.window {
            window.request_redraw();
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
