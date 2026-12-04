//! 构造方法 —— 从 Host 拆出的构造函数
//!
//! 包含 Host 的构造逻辑：创建渲染/窗口上下文、公共字段初始化、各种构造函数变体。

use std::sync::Arc;
use std::time::Instant;

use lumino_core::storage::config::OnionSkinBackend;

use crate::config;
use crate::root;
use crate::root::handlers;
use crate::statusbar::performance::CpuMonitor;

use super::render::viewport::viewport_for;
use super::render_ctx::WgpuResources;
use super::{Host, RenderContext, WindowContext};

/// 主窗口内嵌对话框共享的 GPU 资源快照。
fn shared_wgpu_resources(host: &Host) -> WgpuResources {
    WgpuResources {
        device: host.render_ctx.device.clone(),
        queue: host.render_ctx.queue.clone(),
        format: host.render_ctx.format,
        epoch: host.render_ctx.epoch,
    }
}

impl Host {
    /// 创建渲染上下文和窗口上下文（三个构造函数的公共逻辑）
    ///
    /// `needs_renderers` 仅主窗口为 `true`；dialog/progress 等轻量窗口不需要
    /// 音符/网格渲染器，跳过创建可显著降低初始化开销。
    fn create_render_and_window_context(
        window: Arc<dyn super::HostWindow>,
        width: u32,
        height: u32,
        _ui_config: &config::UiConfig,
        gfx: &lumino_gfx::Context,
        needs_renderers: bool,
    ) -> (RenderContext, WindowContext) {
        let wgpu_resources = WgpuResources {
            device: gfx.device.clone(),
            queue: gfx.queue.clone(),
            format: gfx.format,
            epoch: gfx.epoch(),
        };
        Self::create_render_and_window_context_with_resources(
            window,
            width,
            height,
            &wgpu_resources,
            needs_renderers,
        )
    }

    /// 用已有 GPU 资源构造渲染/窗口上下文。
    ///
    /// 内嵌对话框不再创建 surface / 独立设备，只共享主窗口的 device/queue；
    /// `note_renderer` 对对话框始终为 `None`。
    fn create_render_and_window_context_with_resources(
        window: Arc<dyn super::HostWindow>,
        width: u32,
        height: u32,
        wgpu_resources: &WgpuResources,
        needs_renderers: bool,
    ) -> (RenderContext, WindowContext) {
        let viewport = viewport_for(width, height, window.scale_factor());
        let note_renderer = needs_renderers.then(|| {
            lumino_gfx::NoteRenderer::new(
                &wgpu_resources.device,
                &wgpu_resources.queue,
                wgpu_resources.format,
                wgpu_resources.epoch,
            )
        });
        let render_ctx = RenderContext::new(wgpu_resources, viewport, note_renderer);
        (render_ctx, WindowContext::new(window))
    }

    /// 创建 Host 公共字段（三个构造函数的公共 Self 初始化）
    ///
    /// 干净启动时即初始化默认贴图瀑布流瀑布流上下文，确保无 MIDI 文件时
    /// 编辑音符也能触发贴图生成。
    fn new_common_fields(
        render_ctx: RenderContext,
        window_ctx: WindowContext,
        root: root::Root,
        ui_config: &config::UiConfig,
    ) -> Self {
        let key_count = if ui_config.enable_256key { 256 } else { 128 };
        // 高精度贴图叠加层的参数不再来自设置页（2026-11-05 删除全部 4 个旋钮）：
        // 该叠加层当前没有任何生成生产者，取库默认值 = 「允许生成 + 不限制显存」
        //（库默认 `gpu_mem_limit_mb = u32::MAX`，符合「不得限制 GPU 内存使用」硬约束）。
        // 显隐的唯一真源仍是工具栏洋葱皮总开关（`RenderParams::onion_visible`）。
        let waterfall_config = lumino_gfx::TextureWaterfallConfig::default();
        let midi_hash = lumino_gfx::compute_waterfall_cache_hash(b"empty-project");
        let ppq = lumino_core::view_state::DEFAULT_PPQ;
        let total_ticks = lumino_core::view_state::DEFAULT_TOTAL_TICKS;

        let mut host = Self {
            render_ctx,
            window_ctx,
            root,
            embedded_dialogs: Vec::new(),
            embedded_outcomes: Vec::new(),
            canvas_input: lumino_ui_editor::grid::GridInteractionState::default(),
            egui_editor_texture: None,
            canvas_cursor: None,
            egui_ctx: egui::Context::default(),
            last_frame_time: Instant::now(),
            last_fps_update: Instant::now(),
            last_midi_devices_scan: None,
            frame_count: 0,
            skip_ui_rendering: false,
            ui_dirty: false,
            repaint_after_capture: false,
            cpu_monitor: CpuMonitor::new(),
            last_gpu_frame_time_ms: 0.0,
            waterfall_dirty_tracks: std::collections::HashSet::new(),
            waterfall_config: Some(waterfall_config),
            waterfall_midi_hash: Some(midi_hash),
            waterfall_gen_info: Some((ppq, key_count, total_ticks)),
            onion_skin_backend: ui_config.onion_skin_backend,
            cpu_onion_state: Default::default(),
            // 启动态是空白工程（`init_blank_project` 随后建空文档）：会话锁默认未锁定，
            // 用户可以先选后端再决定加载哪个 MIDI（见 `host::session_lock`）。
            midi_load: Default::default(),
            message_router: handlers::create_message_router(),
            active_touches: std::collections::HashMap::new(),
            pinch_anchor_distance: None,
            prev_pan_center: None,
            touch_gesture_active: false,
            suppress_hover_after_touch: false,
            touch_press_origin: None,
            touch_long_press_deadline: None,
            touch_long_press_fired: false,
            ime_active: false,
            redraw_at: std::sync::Arc::new(std::sync::Mutex::new(None)),
            redraw_timer_active: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        };
        // CPU 洋葱皮脏区记录开关：只有 CPU 启动路径才开启（默认 GPU 零开销）。
        //
        // 必须在这里立刻置位，不能等第一帧：启动后到首帧之间的编辑不会被记录，
        // 那段时间的脏区就永久丢了（下一帧只能靠整帧兜底，脏区优化直接失效）。
        host.root
            .editor
            .editor_state
            .data
            .set_cpu_onion_dirty_enabled(ui_config.onion_skin_backend == OnionSkinBackend::Cpu);
        host
    }

    /// 创建新的 Host
    pub fn new(
        window: Arc<dyn super::HostWindow>,
        width: u32,
        height: u32,
        ui_config: &config::UiConfig,
        gfx: &lumino_gfx::Context,
        is_progress: bool,
    ) -> Self {
        let (render_ctx, window_ctx) = Self::create_render_and_window_context(
            window,
            width,
            height,
            ui_config,
            gfx,
            !is_progress,
        );
        let mut root = if is_progress {
            root::Root::new_progress(&ui_config.theme, ui_config)
        } else {
            let mut root = root::Root::new(ui_config);
            // 主窗口默认态：不打开任何面板，启动直接停在「无面板」第一屏。
            // 进度窗口 / 对话框不参与这条默认态（它们有自己的初始视图）。
            root.enter_first_screen();
            root
        };
        // 调试开关：启动即请求打开混音台（`LUMINO_MIXER_OPEN=1`）。
        // 用途：路由栏底部入口在部分环境下收不到点击，无法稳定进入窗口做真机对照。
        // 实际窗口由 Runner 的 `sync_mixer_dialog` 按镜像开关创建。
        if std::env::var("LUMINO_MIXER_OPEN").is_ok_and(|v| v != "0") {
            root.mixer_panel.open = true;
        }
        // 调试开关：启动即进入渲染器入口面板（`LUMINO_RENDERER_PANEL=1`）。
        // 用途：验证 egui 自算几何的轨道占位 / 16:9 预览 / 时间轴 / 导出设置。
        if std::env::var("LUMINO_RENDERER_PANEL").is_ok_and(|v| v != "0") {
            root.sidebar.active_group = Some(lumino_ui_core::sidebar_event::GroupId::Renderer);
            root.sidebar.piano_roll_visible = false;
        }
        // 调试开关：启动即打开遮罩参数面板（`LUMINO_MASK_PANEL=1`）。
        // 用途：验证 egui 面板的绘制与命中（真机入口需要先选中形状再右键）。
        if std::env::var("LUMINO_MASK_PANEL").is_ok_and(|v| v != "0") {
            root.mask_panel.show(
                lumino_ui_editor::MaskEditTarget::Pending { index: 0 },
                None,
                lumino_ui_core::geom::Point::new(600.0, 300.0),
            );
        }
        // 调试开关：启动即弹三条 Toast（`LUMINO_TOAST_DEMO=1`）。
        // 用途：验证 egui 右下角 Toast 叠加层（正常入口需要触发保存/错误等事件）。
        if std::env::var("LUMINO_TOAST_DEMO").is_ok_and(|v| v != "0") {
            root.toast
                .push(crate::toast::ToastLevel::Info, "信息：Toast 渲染正常");
            root.toast
                .push(crate::toast::ToastLevel::Warning, "警告：这是一条警告");
            root.toast
                .push(crate::toast::ToastLevel::Error, "错误：这是一条错误");
        }
        // 调试开关：启动即进入全屏瀑布流模式（`LUMINO_START_WATERFALL=1`）。
        // 用途：验证 wgpu 离屏纹理经 egui 外部纹理铺放的链路（无法用点击稳定进入时）。
        if std::env::var("LUMINO_START_WATERFALL").is_ok_and(|v| v != "0") {
            root.state.current_mode = crate::titlebar::mode_toggle::AppMode::Waterfall;
        }
        // 调试开关：启动即弹出素材删除确认（无真实素材时名字为空）。
        if std::env::var("LUMINO_MATERIAL_DELETE").is_ok_and(|v| v != "0") {
            root.right_sidebar.materials.pending_delete = Some(0);
            root.right_sidebar.materials.pending_delete_name = Some("钢琴音色.json".to_string());
            // DRAW-045：确认框已是独立窗口，走与右键菜单相同的打开事件。
            crate::event::emit(crate::event::Event::Window(
                crate::event::window::Event::open_material_delete_dialog(
                    0,
                    "钢琴音色.json".to_string(),
                ),
            ));
        }
        Self::new_common_fields(render_ctx, window_ctx, root, ui_config)
    }

    /// 创建对话框 Host
    pub fn new_dialog(
        window: Arc<dyn super::HostWindow>,
        width: u32,
        height: u32,
        ui_config: &config::UiConfig,
        gfx: &lumino_gfx::Context,
        dialog_type: crate::state::root_state::DialogType,
    ) -> Self {
        let (render_ctx, window_ctx) =
            Self::create_render_and_window_context(window, width, height, ui_config, gfx, false);
        let root = {
            puffin::profile_scope!("dialog_root_new");
            root::Root::new_dialog_with_config(&ui_config.theme, dialog_type, ui_config)
        };
        {
            puffin::profile_scope!("dialog_common_fields");
            Self::new_common_fields(render_ctx, window_ctx, root, ui_config)
        }
    }

    /// 创建设备检查警告窗口 Host
    ///
    /// 警告窗为轻量窗口：不创建音符/网格渲染器，使用独立 上一代 Engine。
    pub fn new_device_warning(
        window: Arc<dyn super::HostWindow>,
        width: u32,
        height: u32,
        ui_config: &config::UiConfig,
        gfx: &lumino_gfx::Context,
        detail: &str,
    ) -> Self {
        let (render_ctx, window_ctx) =
            Self::create_render_and_window_context(window, width, height, ui_config, gfx, false);
        let root = root::Root::new_device_warning(&ui_config.theme, ui_config, detail.to_string());
        Self::new_common_fields(render_ctx, window_ctx, root, ui_config)
    }

    /// 创建设置对话框 Host（使用主窗口的配置）
    pub fn new_settings_dialog(
        window: Arc<dyn super::HostWindow>,
        width: u32,
        height: u32,
        ui_config: &config::UiConfig,
        gfx: &lumino_gfx::Context,
    ) -> Self {
        let (render_ctx, window_ctx) =
            Self::create_render_and_window_context(window, width, height, ui_config, gfx, false);
        let root = {
            puffin::profile_scope!("settings_root_new");
            root::Root::new_settings_dialog(&ui_config.theme, ui_config)
        };
        {
            puffin::profile_scope!("settings_common_fields");
            Self::new_common_fields(render_ctx, window_ctx, root, ui_config)
        }
    }

    /// 构造主窗口内嵌对话框 Host：无 surface，共享主窗口 GPU 资源。
    ///
    /// 这是 Android（以及 `LUMINO_EMBEDDED_DIALOGS=1` 桌面验证）的唯一入口。
    /// 它仍创建独立 `Root`，所以 Settings / ProjectSettings 的草稿语义与
    /// 独立窗口完全一致。
    pub fn new_dialog_ui(
        &self,
        window: Arc<dyn super::HostWindow>,
        width: u32,
        height: u32,
        ui_config: &config::UiConfig,
        dialog_type: crate::state::root_state::DialogType,
    ) -> Self {
        use crate::state::root_state::DialogType;
        let wgpu = shared_wgpu_resources(self);
        let (render_ctx, window_ctx) = Self::create_render_and_window_context_with_resources(
            window, width, height, &wgpu, false,
        );
        let mut root = match dialog_type {
            DialogType::Settings => root::Root::new_settings_dialog(&ui_config.theme, ui_config),
            _ => root::Root::new_dialog_with_config(&ui_config.theme, dialog_type, ui_config),
        };
        root.set_embedded_dialog_mode(true);
        Self::new_common_fields(render_ctx, window_ctx, root, ui_config)
    }

    /// 构造主窗口内嵌进度 Host（无 surface，共享主窗口 GPU 资源）。
    pub fn new_progress_ui(
        &self,
        window: Arc<dyn super::HostWindow>,
        width: u32,
        height: u32,
        ui_config: &config::UiConfig,
    ) -> Self {
        let wgpu = shared_wgpu_resources(self);
        let (render_ctx, window_ctx) = Self::create_render_and_window_context_with_resources(
            window, width, height, &wgpu, false,
        );
        let mut root = root::Root::new_progress(&ui_config.theme, ui_config);
        root.set_embedded_dialog_mode(true);
        Self::new_common_fields(render_ctx, window_ctx, root, ui_config)
    }

    /// 构造主窗口内嵌设备警告 Host（无 surface，共享主窗口 GPU 资源）。
    pub fn new_device_warning_ui(
        &self,
        window: Arc<dyn super::HostWindow>,
        width: u32,
        height: u32,
        ui_config: &config::UiConfig,
        detail: &str,
    ) -> Self {
        let wgpu = shared_wgpu_resources(self);
        let (render_ctx, window_ctx) = Self::create_render_and_window_context_with_resources(
            window, width, height, &wgpu, false,
        );
        let mut root =
            root::Root::new_device_warning(&ui_config.theme, ui_config, detail.to_string());
        root.set_embedded_dialog_mode(true);
        Self::new_common_fields(render_ctx, window_ctx, root, ui_config)
    }
}
