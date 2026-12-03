//! 主窗口事件处理：事件分派、重绘、尺寸变化。
//!
//! 从 `window_manager.rs` 拆出（REF-001 行数纪律）。

use winit::event::WindowEvent;

use super::{WindowManager, geometry};

impl WindowManager {
    /// 处理窗口事件
    pub fn handle_event(&mut self, event: WindowEvent, storage: &mut crate::storage::Storage) {
        // 先把事件交给 egui：翻译、消费判定与重绘请求都由官方桥给出。
        // `consumed` 只用于决定按键 / 滚轮是否继续下发，命中归属仍由 `egui_owns_pointer` 判定。
        let egui = self.egui_input.on_window_event(&self.window, &event);
        // 排除两类：`RedrawRequested` 已经置脏（再置一次也只画一帧，但语义重叠）；
        // `Moved` 只更新落盘位置、不参与绘制——拖动窗口时不该逐像素补帧。
        let egui_repaint =
            egui.repaint && !matches!(event, WindowEvent::RedrawRequested | WindowEvent::Moved(_));
        // 点击 / 触摸优先：输入只置脏，不在事件回调里同步抢帧。
        // 但**一次完整点击（抬起）必须单独补一帧**：egui 的 `clicked()` 是
        // 按帧结算的，若把多次点击合并进同一帧，同一位置的连续点击会被
        // 折叠成一次——真机表现就是「播放时连点只响应一两次」。
        let pointer_action = matches!(
            event,
            WindowEvent::MouseInput { .. } | WindowEvent::Touch(_)
        );
        let click_completed = match &event {
            WindowEvent::MouseInput { state, .. } => *state == winit::event::ElementState::Released,
            WindowEvent::Touch(touch) => matches!(
                touch.phase,
                winit::event::TouchPhase::Ended | winit::event::TouchPhase::Cancelled
            ),
            _ => false,
        };
        match event {
            WindowEvent::RedrawRequested => {
                self.redraw_pending = true;
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.ui.cursor_moved(position);
            }
            WindowEvent::Touch(touch) => {
                // 触控事件只更新 UI 光标位置，不处理窗口拖动
                // 窗口拖动由鼠标事件处理
                self.ui.cursor_moved(touch.location);
            }
            WindowEvent::ModifiersChanged(new_modifiers) => {
                self.modifiers = new_modifiers.state();
            }
            WindowEvent::Resized(size) => {
                self.handle_resize(size, storage);
                self.redraw_pending = true;
            }
            WindowEvent::ScaleFactorChanged { .. } => {
                // REF-001 G-1：DPI 变化不一定伴随 `Resized`（物理尺寸可能不变）。
                // 视口里缓存着缩放因子，必须按**当前窗口状态**重建一次，否则
                // 布局按旧 DPI 换算、渲染按旧 DPI 缩放，而光标位置用的是新 DPI
                // ——出现"光标对、控件错"的半对状态。
                let size = self.window.inner_size();
                self.handle_resize(size, storage);
                self.redraw_pending = true;
            }
            WindowEvent::Moved(pos) => {
                // 更新存储的位置信息。
                // REF-001 G-2：落盘口径是**逻辑像素**（读取侧按 LogicalPosition 用），
                // 这里必须把物理坐标转换后再写，否则 150% 屏上每次重启窗口向右下漂移。
                let (x, y) = geometry::logical_position(pos, self.window.scale_factor());
                storage.ui_state.patch(|state| {
                    state.x = Some(x);
                    state.y = Some(y);
                });
            }
            WindowEvent::CloseRequested => {
                self.close_requested = true;
            }
            _ => (),
        }

        self.ui.handle_events(event, self.modifiers, egui.consumed);
        // 输入事件（含 egui 自己的悬停 / 弹层测量请求）驱动一帧；仍走
        // `redraw_pending` 合并，保持「点击优先」的结算顺序。
        if egui_repaint {
            self.redraw_pending = true;
        }
        if pointer_action {
            self.redraw_pending = true;
        }
        // 抬起即结算：本次点击先被完整处理，再渲染这一帧，然后才回到事件队列。
        // 这样既保证点击优先，又不会把连续点击折叠进同一帧。
        if click_completed {
            self.flush_pending_redraw();
        }
    }

    /// 事件队列排空后统一渲染一帧（点击优先）。
    ///
    /// 普通重绘（`RedrawRequested` / 尺寸变化）只置脏，由 `about_to_wait`
    /// 在事件队列排空后统一补帧；**一次完整点击（抬起）会立即结算一帧**，
    /// 避免把多次点击合并进同一帧、被 egui 折叠成一次。
    pub fn flush_pending_redraw(&mut self) {
        if !self.redraw_pending {
            return;
        }
        self.redraw_pending = false;
        // 点击优先回归诊断：`LUMINO_CLICK_DIAG=1` 时每帧打点，
        // 用于确认空闲期没有「事件 → 补帧 → 再补帧」的自旋。
        if std::env::var_os("LUMINO_CLICK_DIAG").is_some() {
            static FRAMES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            let frame = FRAMES.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
            log::debug!("[FRAME] flush #{frame}");
        }
        self.handle_redraw();
    }

    /// 处理重绘
    fn handle_redraw(&mut self) {
        puffin::profile_function!();

        // Android 首帧：用真实窗口尺寸再配一次交换链（见字段注释）。
        // 只在首次绘制前执行，避免每帧重复 configure。
        if cfg!(target_os = "android") && !self.android_reconfigured_once {
            self.android_reconfigured_once = true;
            let size = self.window.inner_size();
            log::debug!("首帧前按真实窗口尺寸重配交换链");
            self.gfx.resize(size.width, size.height);
        }

        if self.resized {
            let size = self.window.inner_size();
            self.ui.resize(size.width, size.height);
            self.gfx.resize(size.width, size.height);
            self.resized = false;
        }

        let egui_input = self.egui_input.take_input(&self.window);
        let result = self
            .gfx
            .with_frame(|frame, view| self.ui.redraw_requested(frame, view, &self.gfx, egui_input));
        match result {
            Ok(output) => {
                if let Some(output) = output {
                    // 光标 / IME / 剪贴板 / OpenUrl 统一由官方桥落地。
                    self.egui_input.handle_platform_output(&self.window, output);
                }
            }
            Err(e) => {
                log::warn!("帧错误: {e:?}");
                // REND-019（PR-A §1.6）：统一帧错误处置——仅可恢复错误安排重绘；
                // Lost/OOM 已置停帧标志（等重连），禁止盲重绘忙循环
                if self.gfx.handle_frame_error(&e).should_redraw() {
                    self.window.request_redraw();
                }
            }
        }
    }

    /// 处理窗口大小改变
    fn handle_resize(
        &mut self,
        size: winit::dpi::PhysicalSize<u32>,
        storage: &mut crate::storage::Storage,
    ) {
        // REND-019：几何微扰的恢复步——首次收到扰动后的 `Resized` 即恢复原
        // 几何（一次真实尺寸变化即可重建交换链/DWM 关联；一次性，见
        // [`Self::nudge_window_geometry`]）。最大化窗口在微扰时被系统退出
        // 最大化并触发本分支：此处自动恢复最大化；普通窗口恢复原尺寸。
        if let Some(target) = self.pending_size_restore
            && (target.width != size.width || target.height != size.height)
        {
            self.pending_size_restore = None;
            if self.pending_restore_maximized {
                self.pending_restore_maximized = false;
                self.window.set_maximized(true);
                // 重最大化会把主窗抬到存活对话框之上——标记一次"重新置前"
                self.raise_dialogs_pending = true;
            } else {
                let _ = self.window.request_inner_size(target);
            }
        }
        // REF-001 G-2：`Resized` 给的是**物理**尺寸，而读取侧
        // （`build_window_attributes`）按**逻辑**尺寸建窗。落盘前必须换算，
        // 否则 150% 屏上存 2160×1350 会被当逻辑值用 ⇒ 下次启动物理 3240×2025，
        // 每次重启 ×1.5。
        let (width, height) = geometry::logical_size(size, self.window.scale_factor());

        storage.ui_state.patch(|state| {
            state.w = width;
            state.h = height;
            state.is_maximized = self.window.is_maximized();
        });
        self.resized = true;
    }
}
