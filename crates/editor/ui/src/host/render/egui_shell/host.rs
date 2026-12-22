//! `Host` 侧的外壳接线：渲染入口与指针归属。
//!
//! 指针归属 = 「面板占用区 ∪ 非 Background 的 egui 图层」；判定只查询
//! `EguiShell::pointer_blocked` 与 `ctx.layer_id_at`，不维护第二份清单。
//! 光标 / IME / 剪贴板不在这里落地：`platform_output` 原样返回给窗口宿主。

use super::*;

impl Host {
    /// 绘制 egui 外壳（独占整窗：先以 `clear` 清屏再绘制）。
    ///
    /// 返回本帧 `PlatformOutput`：窗口宿主用 `EguiInput::handle_platform_output`
    /// 落地光标、IME、剪贴板与 OpenUrl。`Host` 不再自己实现这些管道。
    pub(crate) fn render_egui_shell(
        &mut self,
        frame: &wgpu::SurfaceTexture,
        view: &wgpu::TextureView,
        clear: wgpu::Color,
        egui_input: egui::RawInput,
    ) -> egui::PlatformOutput {
        crate::profiling::tracy_span!("ui.egui_shell");
        let format = frame.texture.format();
        let size = self.render_ctx.viewport.physical_size();
        let pixels_per_point = self.render_ctx.viewport.scale_factor();
        let app_frame = self.frame_count;
        // 工具栏折叠（溢出菜单）依赖实际可用宽度：与生产 `responsive` 同口径。
        let logical_width = size.width as f32 / pixels_per_point;
        let logical_height = size.height as f32 / pixels_per_point;
        let (model, content_area, window_area) =
            shell_geometry(self, logical_width, logical_height);
        let mut embedded_dialogs = embedded_dialog_frames(self);
        let shape_dialog = self.embedded_dialogs.iter().find(|dialog| {
            dialog.ui.root().state.dialogs.dialog_type
                == crate::state::root_state::DialogType::ShapeDrawer
        });
        let (embedded_shape_drawer, embedded_shape_canvas, embedded_shape_titlebar) =
            if let Some(dialog) = shape_dialog {
                let (drawer, canvas) =
                    shape_overlay_panels(&dialog.ui, logical_width, logical_height);
                let titlebar = dialog
                    .ui
                    .root()
                    .egui_chrome_model_for(dialog.layout.rect().width())
                    .dialog_titlebar;
                (drawer, canvas, titlebar)
            } else {
                (None, None, None)
            };
        let embedded_shape_rect = shape_dialog.map(|dialog| dialog.layout.rect());
        if let Some(model) = self.root.embedded_progress_model() {
            let viewport = self.viewport_logical_rect();
            embedded_dialogs.push(EmbeddedDialogFrame {
                model,
                rect: egui::Rect::from_center_size(viewport.center(), egui::vec2(500.0, 200.0)),
                background: self.root.egui_palette().base_bg,
            });
        }
        let canvas_hit = self.canvas_hit_model();
        let (shape_drawer, shape_canvas) =
            shape_overlay_panels(self, logical_width, logical_height);
        let (video_export, audio_export) =
            export_overlay_panels(self, &model, logical_width, logical_height);
        let palette = self.root.egui_palette();
        let waterfall = waterfall_overlay_texture(self);
        // Device/Queue 是 Arc 句柄，克隆避免与 `egui_shell` 的可变借用冲突。
        let device = self.render_ctx.device.clone();
        let queue = self.render_ctx.queue.clone();

        let shell_frame = ShellFrame {
            device: &device,
            queue: &queue,
            view,
            format,
            size_px: [size.width, size.height],
            pixels_per_point,
            app_frame,
            model: &model,
            embedded_dialogs,
            embedded_shape_drawer,
            embedded_shape_canvas,
            embedded_shape_titlebar,
            embedded_shape_rect,
            palette,
            waterfall,
            audio_export,
            shape_drawer,
            shape_canvas,
            video_export,
            render_preview: self.root.waterfall_player.view.clone(),
            editor_texture: self.egui_editor_texture.clone(),
            chrome: lumino_ui_egui::chrome::ChromeFrame {
                canvas_hit,
                renderer_panel: self.root.renderer_panel_model(content_area),
                arrangement: self.root.arrangement_model(),
                video_timeline: self.root.video_timeline_model(content_area),
                // `MidiLoadLock::is_loaded` 是「真实 MIDI/工程已载入」的唯一权威源：
                // 启动 / 新建 / 关闭工程后的空白工程为 false（显示欢迎屏分栏），
                // 真实载入文件为 true（只显示品牌占位）。禁止在这里取反。
                first_screen: self.root.first_screen_model(self.midi_load.is_loaded()),
                video_preview: self.root.video_preview_model(window_area, content_area),
                mask_panel: self.root.mask_panel_model(),
                toast: Some(self.root.egui_toast_model()),
                help_tip: self.root.egui_help_tip_model(),
                egg: self.root.egui_egg_model(),
                piano_roll_menu: self.root.piano_roll_context_menu_model(),
                editor_buttons: Some(self.root.editor_buttons_model()),
                marquee: Some(self.root.marquee_model()),
                shape_edit: Some(self.root.shape_edit_model()),
                shape_list: Some(self.root.shape_list_model()),
                area_palette: Some(self.root.area_palette_model()),
                shape_preview: Some(self.root.shape_preview_model()),
                curve_preview: Some(self.root.curve_preview_model()),
                remote_cursors: Some(self.root.remote_cursors_model()),
                editor_overlay: Some(self.root.editor_overlay_model()),
                i2m_region: Some(self.root.i2m_region_model()),
                bend_buttons: Some(self.root.bend_buttons_model()),
                text_tool: self.root.text_tool_model(),
                velocity_panel: self.root.velocity_panel_model(),
            },
            input: egui_input,
            clear,
        };
        present_shell_frame(self, shell_frame, logical_width)
    }

    /// 宿主记录的逻辑光标 → egui 坐标。
    ///
    /// 输入缓冲已归运行时；`Host` 只读 `window_ctx.cursor_position`，触摸路径也
    /// 会写同一个字段，因此主窗口与对话框共用这一份判定。
    pub(crate) fn cursor_egui(&self) -> Option<egui::Pos2> {
        self.window_ctx
            .cursor_position
            .map(|p| egui::pos2(p.x, p.y))
    }

    /// 指定点是否被 egui 的**浮层图层**（菜单 / 弹层 / 面板 / 模态）占用。
    ///
    /// 与 [`Self::egui_pointer_blocked`] 的区别：后者是手工登记的 root 层矩形，
    /// 只能覆盖"记得登记"的 band；这里直接问 egui 的图层栈——凡是 `Area` /
    /// `Window` / ComboBox 弹层，命中点都会返回非 `Background` 图层。
    /// 这消除了「弹层没登记 → 点击同时落到画布」的一整类漏点击。
    pub(crate) fn egui_layer_owns_pos(&self, pos: egui::Pos2) -> bool {
        let Some(overlay) = self.render_ctx.egui_shell.as_ref() else {
            return false;
        };
        overlay
            .ctx
            .layer_id_at(pos)
            .is_some_and(|layer| layer.order != egui::Order::Background)
    }

    /// 画布输入是否应让位给 egui（面板占用区 ∪ 浮层图层）。
    ///
    /// 指针取宿主记录的逻辑光标（触摸路径同样写入），不再依赖 egui 事件缓冲。
    pub(crate) fn egui_owns_pointer(&self) -> bool {
        let Some(pos) = self.cursor_egui() else {
            return false;
        };
        let (panel_blocked, layer_id) = self
            .render_ctx
            .egui_shell
            .as_ref()
            .map_or((false, None), |overlay| {
                (overlay.pointer_blocked(pos), overlay.ctx.layer_id_at(pos))
            });
        let layer = layer_id.is_some_and(|id| id.order != egui::Order::Background);
        if pointer_diag() {
            let blocked_rects = self
                .render_ctx
                .egui_shell
                .as_ref()
                .map_or(0, |overlay| overlay.blocked.len());
            tracing::info!(
                target: "lumino::pointer_diag",
                pos = ?pos,
                panel_blocked,
                layer,
                layer_id = ?layer_id,
                blocked_rects,
                "指针归属判定"
            );
        }
        panel_blocked || layer
    }
}

/// 指针归属诊断开关（`LUMINO_POINTER_DIAG=1`）。
///
/// 只用于真机取证：打开后每次鼠标按键打一条「指针归属判定」日志，
/// 用来区分「命中矩形漏登记」与「图层判定失效」两种穿透。
pub(super) fn pointer_diag() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("LUMINO_POINTER_DIAG").is_some())
}

/// 收集当前帧需要绘制的主窗口内嵌对话框（栈底到栈顶，跳过单独绘制的 ShapeDrawer）。
fn embedded_dialog_frames(root: &Host) -> Vec<EmbeddedDialogFrame> {
    root.embedded_dialogs
        .iter()
        .filter(|dialog| {
            dialog.ui.root().state.dialogs.dialog_type
                != crate::state::root_state::DialogType::ShapeDrawer
        })
        .map(|dialog| EmbeddedDialogFrame {
            model: dialog
                .ui
                .root()
                .egui_chrome_model_for(dialog.layout.rect().width()),
            rect: dialog.layout.rect(),
            background: dialog.ui.root().egui_palette().base_bg,
        })
        .collect()
}

/// 绘制本帧外壳，并落地宿主侧动作（重绘请求 / 动作分发）。
///
/// 占用区与绘制顺序归 `EguiShell` 所有：这里只取走本帧结果再分发。
/// 平台输出（光标 / IME / 剪贴板 / OpenUrl）原样返回给窗口宿主。
fn present_shell_frame(
    root: &mut Host,
    frame: ShellFrame<'_>,
    logical_width: f32,
) -> egui::PlatformOutput {
    crate::profiling::tracy_span!("ui.egui_shell.present");
    let egui_ctx = root.egui_ctx.clone();
    let overlay = root
        .render_ctx
        .egui_shell
        .get_or_insert_with(|| EguiShell::new(frame.device, frame.format, egui_ctx));
    let platform_output = overlay.draw(frame);
    // 各通道动作统一取走并分发（`actions.rs`）。
    let actions = actions::ShellActions::take(&overlay.ctx);
    // egui 的弹层（ComboBox / Tooltip）首帧是「测量 pass」，不产生绘制图元：
    // 它会在本帧请求一次重绘，必须立刻再排一帧，否则下拉菜单要等到下一次
    // 鼠标事件才出现。
    if overlay.ctx.has_requested_repaint() {
        root.window_ctx.window.request_redraw();
    }
    root.apply_shell_actions(actions, logical_width);
    platform_output
}

/// 计算本帧外壳模型、主内容区与画布窗口区。
///
/// 顺序不可调整：先由外壳模型定位画布窗口区，再按模型推导主内容区。
fn shell_geometry(
    root: &mut Host,
    logical_width: f32,
    logical_height: f32,
) -> (ChromeModel, egui::Rect, egui::Rect) {
    crate::profiling::tracy_span!("ui.egui_shell.shell_geometry");
    let model = root.root.egui_chrome_model_for(logical_width);
    // 主内容区（标题栏下、状态栏上）：渲染器入口面板 / 时间轴 / 预览共用一份几何。
    let window_area = egui::Rect::from_min_size(
        egui::pos2(0.0, 0.0),
        egui::vec2(logical_width, logical_height),
    );
    // 画布几何：egui 是唯一布局来源（上一代 不再参与，取代 `Grid` program
    // 的 `CanvasBoundsChanged`）。
    root.sync_canvas_bounds(&model, window_area);
    let content_area = {
        let left = model
            .sidebar
            .as_ref()
            .map(|sidebar| sidebar.total_width())
            .unwrap_or(48.0);
        let top = if model.titlebar.is_some() {
            lumino_ui_egui::layout::TITLEBAR_H
        } else {
            0.0
        };
        egui::Rect::from_min_max(
            egui::pos2(left, top),
            egui::pos2(
                logical_width,
                (logical_height - lumino_ui_egui::layout::STATUSBAR_H).max(top),
            ),
        )
    };
    (model, content_area, window_area)
}

/// 形状抽屉的左侧面板与右侧画布模型（对话框内按自制标题栏高度让位）。
fn shape_overlay_panels(
    root: &Host,
    logical_width: f32,
    logical_height: f32,
) -> (
    Option<lumino_ui_egui::chrome::ShapeDrawerModel>,
    Option<lumino_ui_egui::shape_canvas::ShapeCanvasModel>,
) {
    // 形状抽屉：面板 + 画布都由 egui 绘制（上一代 只保留标题栏）。
    let shape_panel_rect = (root.root.state.dialogs.dialog_type
        == crate::state::root_state::DialogType::ShapeDrawer)
        .then(|| {
            let width = root.root.state.shape_drawer.panel_width;
            // 对话框窗口：`ChromeModel.titlebar` 为 None，但 egui 仍画 30px
            // 自制标题栏（`chrome::popup_titlebar`），因此这里按 `use_native_titlebar`
            // 判断（与画布动作端的 rect 同源）；内嵌弹窗没有原生标题栏，始终让位。
            let top = if root.root.settings.synth.use_native_titlebar
                && !root.root.state.is_embedded_dialog
            {
                0.0
            } else {
                lumino_ui_egui::layout::TITLEBAR_H
            };
            egui::Rect::from_min_max(egui::pos2(0.0, top), egui::pos2(width, logical_height))
        });
    let shape_drawer = shape_panel_rect.map(|rect| root.root.shape_drawer_model(rect));
    let shape_canvas = shape_panel_rect.map(|panel_rect| {
        let rect = egui::Rect::from_min_max(
            egui::pos2(panel_rect.right() + SPLITTER_W, panel_rect.top()),
            egui::pos2(logical_width, panel_rect.bottom()),
        );
        root.root
            .shape_canvas_model(rect, &root.root.egui_palette())
    });
    (shape_drawer, shape_canvas)
}

/// 视频 / 音频导出面板模型：两者都整块接管右侧内容区。
fn export_overlay_panels(
    root: &Host,
    model: &ChromeModel,
    logical_width: f32,
    logical_height: f32,
) -> (
    Option<lumino_ui_egui::chrome::VideoExportPanelModel>,
    Option<lumino_ui_egui::chrome::AudioExportPanelModel>,
) {
    // 视频导出面板：整块替换右侧内容区（与音频导出同形态）。
    let video_export = (root.root.sidebar.video_export_visible && !root.root.is_arrangement_mode())
        .then(|| {
            let left = model
                .sidebar
                .as_ref()
                .map(|sidebar| sidebar.total_width())
                .unwrap_or(48.0);
            let top = if root.root.settings.synth.use_native_titlebar {
                0.0
            } else {
                lumino_ui_egui::layout::TITLEBAR_H
            };
            root.root.video_export_panel_model(egui::Rect::from_min_max(
                egui::pos2(left, top),
                egui::pos2(logical_width, logical_height),
            ))
        });
    // 音频导出面板：整块替换右侧内容区（工具栏 / 画布 / 状态栏）。
    let audio_export = (root.root.sidebar.audio_export_visible && !root.root.is_arrangement_mode())
        .then(|| {
            let left = model
                .sidebar
                .as_ref()
                .map(|sidebar| sidebar.total_width())
                .unwrap_or(48.0);
            let top = if model.titlebar.is_some() {
                lumino_ui_egui::layout::TITLEBAR_H
            } else {
                0.0
            };
            lumino_ui_egui::chrome::AudioExportPanelModel {
                rect: egui::Rect::from_min_max(
                    egui::pos2(left, top),
                    egui::pos2(logical_width, logical_height),
                ),
                content: root.root.audio_export_model(),
            }
        });
    (video_export, audio_export)
}

/// 瀑布流面板的离屏纹理（面板不可见或未渲染时为 `None`）。
fn waterfall_overlay_texture(root: &Host) -> Option<std::sync::Arc<wgpu::TextureView>> {
    // 瀑布流面板可见且纹理已渲染时，把视图交给 egui 采样（上一代 侧同位置
    // 只保留占位，不会二次采样同一张纹理）。
    let sidebar = &root.root.right_sidebar;
    (sidebar.panel_visible
        && sidebar.active_panel == crate::right_sidebar::RightSidebarPanel::PianoWaterfall
        && root.root.right_sidebar_visible())
    .then(|| sidebar.piano_waterfall.waterfall_view.clone())
    .flatten()
}
