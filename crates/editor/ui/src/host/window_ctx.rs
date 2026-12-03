//! 窗口上下文 —— 从 Host 拆出的窗口/输入相关字段
//!
//! `Host` 不再持有具体窗口类型：只依赖 [`HostWindow`] 抽象（重绘 / 光标 /
//! 缩放 / 最大化），具体窗口由运行时注入。这样 `Host` 可以在无窗口环境
//! （离屏测试、其他后端）中构造，窗口生命周期归运行时所有。

use std::sync::Arc;

use lumino_ui_core::geom::mouse;
use winit;

use crate::window;

/// `Host` 需要的窗口能力。
///
/// 只暴露 UI 层真正用到的三个动作。winit 的 `Window` 直接实现该 trait，
/// 运行时也可以注入自己的适配器（无窗口测试 / 其他后端）。
///
/// 光标与 IME 不在抽象里：平台输出统一交 `egui_winit::State`，
/// `Host` 不再自己碰 `set_cursor` / `set_ime_allowed`。
pub trait HostWindow: Send + Sync {
    /// 请求下一帧重绘。
    fn request_redraw(&self);
    /// 当前 DPI 缩放因子（物理像素 / 逻辑像素）。
    fn scale_factor(&self) -> f64;
    /// 窗口是否最大化。
    fn is_maximized(&self) -> bool;
}

/// winit 窗口的默认实现：直接转发到系统窗口。
impl HostWindow for winit::window::Window {
    fn request_redraw(&self) {
        winit::window::Window::request_redraw(self);
    }

    fn scale_factor(&self) -> f64 {
        winit::window::Window::scale_factor(self)
    }

    fn is_maximized(&self) -> bool {
        winit::window::Window::is_maximized(self)
    }
}

/// 窗口上下文，持有窗口和输入状态。
pub(crate) struct WindowContext {
    /// 窗口句柄（只经 [`HostWindow`] 抽象访问，不绑定 winit 具体类型）
    pub window: Arc<dyn HostWindow>,
    /// 光标状态
    pub cursor: mouse::Cursor,
    /// 逻辑光标位置
    pub cursor_position: Option<lumino_ui_core::geom::Point>,
    /// 待处理的窗口动作
    pub pending_window_action: Option<window::TrafficAction>,
    /// 是否正在拖拽
    pub pending_drag: bool,
    /// 工具栏拖拽调整标识
    pub is_toolbar_resizing: bool,
    /// 鼠标按钮按下标识
    pub is_mouse_pressed: bool,
}

impl WindowContext {
    /// 创建窗口上下文
    pub fn new(window: Arc<dyn HostWindow>) -> Self {
        Self {
            window,
            cursor: mouse::Cursor::Unavailable,
            cursor_position: None,
            pending_window_action: None,
            pending_drag: false,
            is_toolbar_resizing: false,
            is_mouse_pressed: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{HostWindow, WindowContext};
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    /// 无窗口环境下的假窗口：证明 `Host` 的窗口依赖是可注入的。
    #[derive(Default)]
    struct MockWindow {
        redraws: AtomicUsize,
    }

    impl HostWindow for MockWindow {
        fn request_redraw(&self) {
            self.redraws.fetch_add(1, Ordering::SeqCst);
        }

        fn scale_factor(&self) -> f64 {
            1.5
        }

        fn is_maximized(&self) -> bool {
            true
        }
    }

    #[test]
    fn window_context_accepts_injected_window() {
        let mock = Arc::new(MockWindow::default());
        let injected: Arc<dyn HostWindow> = mock.clone();
        let ctx = WindowContext::new(injected);

        ctx.window.request_redraw();

        assert_eq!(mock.redraws.load(Ordering::SeqCst), 1, "重绘必须转发");
        assert_eq!(ctx.window.scale_factor(), 1.5);
        assert!(ctx.window.is_maximized());
    }
}
