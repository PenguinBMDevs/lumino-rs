//! egui 与 winit 的桥：输入翻译、帧输入导出、平台输出落地。
//!
//! 一个窗口一个实例，由窗口宿主持有（主窗 / 对话框 / 浮窗）。`Host` 只消费
//! 已翻译好的 [`egui::RawInput`] 与 [`InputResponse::consumed`]，不再保存
//! 事件缓冲，也不再自己实现 IME / 光标 / 剪贴板。
//!
//! # 为什么放在运行时而不是 `Host`
//!
//! `egui_winit::State` 的每个入口都要真实 `&winit::Window`（`State::new` 还要
//! display handle）。`Host` 只依赖 `dyn HostWindow` 抽象，拿不到 display handle；
//! 把窗口类型塞进 `Host` 会让「窗口归运行时」这条边界失效。
//!
//! # 本模块没有单元测试
//!
//! `State::new` 需要真实 display handle，无法在无窗口环境构造；本模块只做转发，
//! 不包含可独立验证的纯函数。行为由绑定后的窗口冒烟覆盖（见
//! `docs/2026-12-01-egui-shell-收口.md`）。

use egui::ViewportId;
use egui_winit::State;
use winit::event::WindowEvent;
use winit::window::Window;

/// 一条窗口事件被 egui 消费到什么程度。
///
/// 只暴露宿主真正需要的两位，避免把 `egui_winit` 的类型泄进调用方签名。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct InputResponse {
    /// egui 已经消费这条事件（键盘输入、指针命中浮层等）。
    ///
    /// 调用方据此决定是否把它继续交给画布 / 快捷键。
    pub consumed: bool,
    /// egui 请求再画一帧（悬停态变化、弹层测量 pass 等）。
    pub repaint: bool,
}

/// 单个窗口的 egui 输入 / 输出桥。
pub struct EguiInput {
    state: State,
}

impl EguiInput {
    /// 为窗口创建桥。
    ///
    /// `max_texture_side` 取自渲染设备的纹理尺寸上限；传 `None` 时 egui 用内置默认值。
    pub fn new(ctx: &egui::Context, window: &Window, max_texture_side: Option<usize>) -> Self {
        let state = State::new(
            ctx.clone(),
            ViewportId::ROOT,
            window,
            Some(window.scale_factor() as f32),
            window.theme(),
            max_texture_side,
        );
        Self { state }
    }

    /// 把一条窗口事件交给 egui 翻译。
    pub fn on_window_event(&mut self, window: &Window, event: &WindowEvent) -> InputResponse {
        let response = self.state.on_window_event(window, event);
        InputResponse {
            consumed: response.consumed,
            repaint: response.repaint,
        }
    }

    /// 取走本帧累积的输入（含时间、屏幕矩形与事件列表）。
    pub fn take_input(&mut self, window: &Window) -> egui::RawInput {
        self.state.take_egui_input(window)
    }

    /// 落地 egui 的平台输出：光标、IME、剪贴板与 OpenUrl。
    pub fn handle_platform_output(&mut self, window: &Window, output: egui::PlatformOutput) {
        self.state.handle_platform_output(window, output);
    }
}
