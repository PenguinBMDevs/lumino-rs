//! 原生窗口 / surface 创建：从 `WindowManager::new` 收进运行时。
//!
//! Plan B 第三步：窗口与交换链的创建归运行时；应用层只拿到 `Arc<Window>`
//! 与 `lumino_gfx::Context`，不再直接拼 `WindowAttributes` / `create_surface`。

use std::sync::Arc;

use lumino_core::storage::ui_state::UiState;
use lumino_ui_core::constants::dimensions::{MIN_WINDOW_HEIGHT, MIN_WINDOW_WIDTH};
use winit::dpi::{LogicalPosition, LogicalSize, PhysicalSize, Position};
use winit::event_loop::ActiveEventLoop;
use winit::window::{Window, WindowAttributes, WindowButtons};

/// 0×0 首帧建立交换链时的临时尺寸（Android 真机实测需要）。
const ZERO_SURFACE_FALLBACK: PhysicalSize<u32> = PhysicalSize::new(1280, 720);

/// 创建原生窗口所需的完整规格。
///
/// 平台差异只由 [`Self::native_titlebar`] 推导，调用方不再分别拼装
/// `WindowAttributes`。`visible=false` 的窗口保持隐藏，由调用方在合适时机
/// 显式显示（例如对话框在内容测量完成后显示）。
#[derive(Debug, Clone)]
pub struct WindowSpec {
    /// 窗口标题。
    pub title: String,
    /// 初始客户区逻辑尺寸。
    pub inner_size: LogicalSize<u32>,
    /// 最小客户区逻辑尺寸；`None` 表示不设下限。
    pub min_inner_size: Option<LogicalSize<u32>>,
    /// 创建后是否立即显示（在创建 GPU 交换链之前）。`false` 保持隐藏。
    pub visible: bool,
    /// 是否允许用户调整窗口大小。
    pub resizable: bool,
    /// 是否以最大化状态启动。
    pub maximized: bool,
    /// 初始位置；`None` 由窗口系统决定。
    pub position: Option<Position>,
    /// 启用的标题栏按钮；`None` 表示遵循平台默认。
    pub enabled_buttons: Option<WindowButtons>,
    /// 是否使用系统原生标题栏；`false` 表示自定义标题栏。
    pub native_titlebar: bool,
}

/// 已创建的窗口 + 交换链上下文。
pub struct NativeWindow {
    /// winit 窗口（运行时与 Host 共享）。
    pub window: Arc<Window>,
    /// gfx 上下文（device / queue / surface 配置）。
    pub gfx: lumino_gfx::Context,
    /// 建立交换链时使用的物理尺寸（0×0 窗口的兜底值也在这里）。
    pub size: PhysicalSize<u32>,
}

impl NativeWindow {
    /// 按保存的窗口状态创建主窗口与交换链。
    pub fn create(
        event_loop: &ActiveEventLoop,
        ui_state: &UiState,
        use_native_titlebar: bool,
    ) -> Result<Self, String> {
        Self::create_with(
            event_loop,
            window_spec_from_ui_state(ui_state, use_native_titlebar),
        )
    }

    /// 按完整窗口规格创建窗口与交换链。
    ///
    /// 所有窗口类型（主窗 / 对话框 / 浮窗）统一经由本入口创建；`WindowSpec` 为
    /// `visible=false` 时建窗后保持隐藏，由调用方在测量或布局完成后显示。
    pub fn create_with(event_loop: &ActiveEventLoop, spec: WindowSpec) -> Result<Self, String> {
        let attributes = build_window_attributes(&spec);

        let window = Arc::new(
            event_loop
                .create_window(attributes)
                .map_err(|e| format!("创建窗口失败: {e}"))?,
        );

        // 主窗与浮窗需要在较重的 GPU 初始化前可见，降低用户感知的启动延迟；
        // 对话框保持隐藏，直到内容测量完成由 `apply_measured_size` 显示。
        if spec.visible {
            window.set_visible(true);
        }

        let raw_size = window.inner_size();
        // Android 首帧防护（2026-10-19 真机实测）：窗口刚创建时 `inner_size()` 可能
        // 为 0×0，wgpu-core 会以 `ZeroArea` 拒绝首次 configure（surface 保持未配置），
        // 随后首帧 `get_current_texture` 直接 fatal panic → Activity 被 finish。
        // 此时先按临时尺寸建立交换链，随后的 `Resized` 会把尺寸拉正到真实分辨率。
        let physical_size = normalized_surface_size(raw_size);
        if physical_size != raw_size {
            tracing::warn!("窗口尺寸为 0，先按 1280x720 建立临时交换链");
        }

        let gfx = lumino_gfx::Context::new_blocking(
            {
                let window = Arc::clone(&window);
                move |instance| instance.create_surface(Arc::clone(&window))
            },
            physical_size.width,
            physical_size.height,
        )
        .map_err(|e| format!("初始化图形上下文失败: {e}"))?;

        Ok(Self {
            window,
            gfx,
            size: physical_size,
        })
    }
}

/// 主窗口保存状态 → 窗口规格（抽出便于单测）。
fn window_spec_from_ui_state(ui_state: &UiState, use_native_titlebar: bool) -> WindowSpec {
    let position = if ui_state.is_maximized {
        None
    } else {
        ui_state
            .x
            .zip(ui_state.y)
            .map(|(x, y)| Position::Logical(LogicalPosition::new(x as f64, y as f64)))
    };

    WindowSpec {
        title: "Lumino".to_owned(),
        inner_size: LogicalSize::new(ui_state.w, ui_state.h),
        min_inner_size: Some(LogicalSize::new(MIN_WINDOW_WIDTH, MIN_WINDOW_HEIGHT)),
        visible: true,
        resizable: true,
        maximized: ui_state.is_maximized,
        position,
        enabled_buttons: None,
        native_titlebar: use_native_titlebar,
    }
}

/// 0×0 首帧改用临时尺寸，其余尺寸原样返回。
fn normalized_surface_size(size: PhysicalSize<u32>) -> PhysicalSize<u32> {
    if size.width == 0 || size.height == 0 {
        ZERO_SURFACE_FALLBACK
    } else {
        size
    }
}

/// 构建窗口属性（尺寸 / 位置 / 最大化 / 标题栏 / 平台标题栏）。
fn build_window_attributes(spec: &WindowSpec) -> WindowAttributes {
    let mut attributes = WindowAttributes::default()
        .with_inner_size(spec.inner_size)
        .with_maximized(spec.maximized)
        .with_title(&spec.title)
        // 统一先隐藏创建，再按 `visible` 决定是否在建 GPU 前显示。
        .with_visible(false)
        .with_resizable(spec.resizable);

    if let Some(min_inner_size) = spec.min_inner_size {
        attributes = attributes.with_min_inner_size(min_inner_size);
    }
    if let Some(position) = spec.position {
        attributes = attributes.with_position(position);
    }
    if let Some(enabled_buttons) = spec.enabled_buttons {
        attributes = attributes.with_enabled_buttons(enabled_buttons);
    }

    #[cfg(target_os = "windows")]
    {
        use winit::platform::windows::WindowAttributesExtWindows;
        if spec.native_titlebar {
            // 使用系统标题栏
            attributes = attributes.with_decorations(true);
        } else {
            // 使用自定义标题栏
            attributes = attributes
                .with_decorations(false)
                .with_undecorated_shadow(true);
        }
    }

    #[cfg(target_os = "macos")]
    {
        use winit::platform::macos::WindowAttributesExtMacOS;
        if spec.native_titlebar {
            // 使用系统标题栏
            attributes = attributes.with_titlebar_transparent(false);
        } else {
            // 使用自定义标题栏
            attributes = attributes
                .with_titlebar_transparent(true)
                .with_fullsize_content_view(true);
        }
    }

    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        attributes = attributes.with_decorations(spec.native_titlebar);
    }

    attributes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_normalized_surface_size_falls_back_on_zero_axis() {
        assert_eq!(
            normalized_surface_size(PhysicalSize::new(0, 0)),
            ZERO_SURFACE_FALLBACK
        );
        assert_eq!(
            normalized_surface_size(PhysicalSize::new(0, 720)),
            ZERO_SURFACE_FALLBACK
        );
        assert_eq!(
            normalized_surface_size(PhysicalSize::new(1280, 0)),
            ZERO_SURFACE_FALLBACK
        );
    }

    #[test]
    fn test_normalized_surface_size_keeps_non_zero_size() {
        let size = PhysicalSize::new(1920, 1080);
        assert_eq!(normalized_surface_size(size), size);
    }

    #[test]
    fn test_window_spec_from_ui_state_maps_saved_geometry() {
        let ui_state = UiState {
            w: 1600,
            h: 1000,
            x: Some(120),
            y: Some(-40),
            ..Default::default()
        };

        let spec = window_spec_from_ui_state(&ui_state, false);
        assert_eq!(spec.title, "Lumino");
        assert_eq!(spec.inner_size, LogicalSize::new(1600, 1000));
        assert_eq!(
            spec.min_inner_size,
            Some(LogicalSize::new(MIN_WINDOW_WIDTH, MIN_WINDOW_HEIGHT))
        );
        assert!(spec.visible);
        assert!(spec.resizable);
        assert!(!spec.maximized);
        assert!(!spec.native_titlebar);
        assert_eq!(
            spec.position,
            Some(Position::Logical(LogicalPosition::new(120.0, -40.0)))
        );
    }

    #[test]
    fn test_window_spec_from_ui_state_maximized_drops_position() {
        let ui_state = UiState {
            is_maximized: true,
            x: Some(10),
            y: Some(20),
            ..Default::default()
        };

        let spec = window_spec_from_ui_state(&ui_state, true);
        assert!(spec.maximized);
        assert_eq!(spec.position, None);
        assert!(spec.native_titlebar);
    }
}
