//! `EguiShell` 的创建、逐帧绘制与面板阻挡区。
//!
//! 这里是 egui 全窗口绘制的唯一入口；绘制顺序（背景 → 面板 → 浮层）不可调整。
//! 帧输入（时间 / 屏幕矩形 / 事件）由窗口宿主的 `EguiInput` 提供，本模块不再自建。

use super::*;

impl EguiShell {
    /// 用当前 surface 格式创建外壳。
    ///
    /// `ctx` 由 `Host` 创建并与窗口宿主的 `EguiInput` 共享；这里只安装主题与字体。
    pub(super) fn new(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        ctx: egui::Context,
    ) -> Self {
        tracing::info!("egui 外壳已启用：目标格式 {format:?}");
        lumino_ui_egui::theme::apply(&ctx);
        lumino_ui_egui::fonts::install(&ctx);
        Self {
            ctx,
            icons: IconCache::default(),
            painter: Painter::new(device, format),
            frames: 0,
            blocked: Vec::new(),
        }
    }

    /// 把三张离屏纹理按原顺序注册到 egui 外部纹理表。
    fn sync_external_textures(&mut self, frame: &ShellFrame<'_>) {
        // 钢琴瀑布流：把 lumino-gfx 的离屏纹理注册成 egui 外部纹理。
        // 面板关闭 / 纹理未就绪时注销，避免 egui 引用已释放的视图。
        match &frame.waterfall {
            Some(view) => self.painter.set_external_texture(
                frame.device,
                lumino_ui_egui::chrome::WATERFALL_TEXTURE_ID,
                view,
            ),
            None => self
                .painter
                .clear_external_texture(lumino_ui_egui::chrome::WATERFALL_TEXTURE_ID),
        }

        // 渲染器预览 / 全屏瀑布流：同一张 `waterfall_player.view` 纹理。
        match &frame.render_preview {
            Some(view) => self.painter.set_external_texture(
                frame.device,
                lumino_ui_egui::chrome::RENDER_PREVIEW_TEXTURE_ID,
                view,
            ),
            None => self
                .painter
                .clear_external_texture(lumino_ui_egui::chrome::RENDER_PREVIEW_TEXTURE_ID),
        }

        // 编辑器画布：把 gfx 的离屏纹理注册成 egui 外部纹理，并由 egui 画成底层。
        match &frame.editor_texture {
            Some(view) => {
                self.painter.set_external_texture(
                    frame.device,
                    lumino_ui_egui::chrome::EDITOR_TEXTURE_ID,
                    view,
                );
                lumino_ui_egui::chrome::set_base_texture(
                    &self.ctx,
                    Some(lumino_ui_egui::chrome::EDITOR_TEXTURE_ID),
                );
            }
            None => {
                self.painter
                    .clear_external_texture(lumino_ui_egui::chrome::EDITOR_TEXTURE_ID);
                lumino_ui_egui::chrome::set_base_texture(&self.ctx, None);
            }
        }
    }

    /// 按原顺序把本帧的生产模型推入 egui 上下文。
    fn publish_chrome(&self, ctx: &egui::Context, frame: &ShellFrame<'_>) {
        // 真实窗口逻辑尺寸：路由栏底部按钮据此锚定（`ui.max_rect()` 可能无界）。
        lumino_ui_egui::chrome::set_window_size(
            ctx,
            egui::vec2(
                frame.size_px[0] as f32 / frame.pixels_per_point.max(1e-3),
                frame.size_px[1] as f32 / frame.pixels_per_point.max(1e-3),
            ),
        );
        // 「无面板」默认第一屏：主区域完全没有视图时显示品牌图标 + 字标；
        // 尚未载入真实工程时右栏追加操作按钮（新建 / 打开 / 设置 / 协作）。
        lumino_ui_egui::chrome::set_first_screen(ctx, frame.first_screen.clone());
        // 走带标尺：把生产模型交给 egui（`LUMINO_EGUI_ARRANGEMENT=1` 时才会真正绘制）。
        lumino_ui_egui::chrome::set_arrangement(ctx, frame.arrangement.clone());
        lumino_ui_egui::chrome::set_video_timeline(ctx, frame.video_timeline.clone());
        lumino_ui_egui::chrome::set_renderer_panel(ctx, frame.renderer_panel.clone());
        lumino_ui_egui::chrome::set_video_preview(ctx, frame.video_preview.clone());
        lumino_ui_egui::chrome::set_mask_panel(ctx, frame.mask_panel.clone());
        // 右下角浮层：Toast 通知 + 首次使用帮助提示（上一代 视图已删除）。
        lumino_ui_egui::chrome::set_toast(ctx, Some(frame.toast.clone()));
        lumino_ui_egui::chrome::set_help_tip(ctx, frame.help_tip.clone());
        lumino_ui_egui::chrome::set_egg(ctx, frame.egg);
        lumino_ui_egui::chrome::set_piano_roll_menu(ctx, frame.piano_roll_menu);
        lumino_ui_egui::chrome::set_editor_buttons(ctx, frame.editor_buttons.clone());
        lumino_ui_egui::chrome::set_marquee(ctx, frame.marquee.clone());
        lumino_ui_egui::chrome::set_shape_edit(ctx, frame.shape_edit.clone());
        lumino_ui_egui::chrome::set_shape_list(ctx, frame.shape_list.clone());
        lumino_ui_egui::chrome::set_area_palette(ctx, frame.area_palette.clone());
        lumino_ui_egui::chrome::set_shape_preview(ctx, frame.shape_preview.clone());
        lumino_ui_egui::chrome::set_curve_preview(ctx, frame.curve_preview.clone());
        lumino_ui_egui::chrome::set_remote_cursors(ctx, frame.remote_cursors.clone());
        lumino_ui_egui::chrome::set_editor_overlay(ctx, frame.editor_overlay.clone());
        lumino_ui_egui::chrome::set_i2m_region(ctx, frame.i2m_region);
        lumino_ui_egui::chrome::set_bend_buttons(ctx, frame.bend_buttons.clone());
        lumino_ui_egui::chrome::set_text_tool(ctx, frame.text_tool.clone());
        lumino_ui_egui::chrome::set_velocity_panel(ctx, frame.velocity_panel.clone());
    }

    /// 收取菜单与覆盖面板的占用矩形（顺序与绘制顺序一致）。
    fn take_blocked(&self, ctx: &egui::Context, frame: &ShellFrame<'_>) -> Vec<egui::Rect> {
        let mut blocked = chrome::menu::take_blocked(ctx);
        // 音频导出面板不透明覆盖右侧内容区：整块进入占用列表，点击不再落到 上一代。
        if let Some(panel) = &frame.audio_export {
            blocked.push(panel.rect);
        }
        // 形状抽屉：面板 + 分割线 + 画布整块接管。
        if let Some(panel) = &frame.shape_drawer {
            blocked.push(egui::Rect::from_min_max(
                panel.rect.min,
                egui::pos2(panel.rect.right() + SPLITTER_W, panel.rect.bottom()),
            ));
        }
        if let Some(canvas) = &frame.shape_canvas {
            blocked.push(canvas.rect);
        }
        if let Some(panel) = &frame.video_export {
            blocked.push(panel.rect);
        }
        // 内嵌对话框由 egui modal 自己阻断，但 `pointer_blocked` 还需要
        // 面板矩形做首帧/缓存兜底。
        for dialog in &frame.embedded_dialogs {
            blocked.push(dialog.rect);
        }
        blocked
    }

    /// 渲染一帧外壳并提交到目标纹理。
    ///
    /// 指针归属与文本焦点由 egui 本帧结果决定，调用方在下一帧据此决定
    /// 按键事件是否只给 egui。
    pub(super) fn draw(&mut self, mut frame: ShellFrame<'_>) -> egui::PlatformOutput {
        self.frames = self.frames.wrapping_add(1);

        // 外壳是不透明 band，颜色必须跟随当前主题（默认配置是 Light）。
        lumino_ui_egui::theme::set_palette(frame.palette);
        self.sync_external_textures(&frame);
        // 画布 hover 响应：矩形与光标由宿主算出，egui 负责落到 `platform_output`。
        lumino_ui_egui::chrome::set_canvas_hit(&self.ctx, frame.canvas_hit);
        // DPI 不在这里同步：`egui-winit::State::take_egui_input` 每帧把
        // `native_pixels_per_point`（= window.scale_factor）放进 RawInput，
        // egui 自己算 `ppp = zoom * native`。此前额外调
        // `ctx.set_pixels_per_point(viewport_scale)` 会在首帧 native 仍为 1 时
        // 把 zoom 写成 scale，导致有效 ppp 被平方（Android 2→4、布局屏幕减半、
        // 触摸按 window scale 换算而与画面差 2 倍）。用户缩放请走 zoom_factor。

        // 帧输入由窗口宿主的 `EguiInput::take_input` 组装：时间、屏幕矩形与
        // 事件列表都来自 `egui-winit`，本模块不再维护第二份时钟。
        // 用 `take` 取出以保留后续对 `frame` 的只读借用（模型字段还要下发）。
        let input = std::mem::take(&mut frame.input);

        let ctx = self.ctx.clone();
        self.publish_chrome(&ctx, &frame);
        let icons = &mut self.icons;
        let output = ctx.run_ui(input, |ui| draw_overlays(ui, &frame, icons));

        // `run_ui` 不返回闭包值：动作统一由 `ShellActions::take` 取走，
        // 这里只要占用矩形与文本焦点。
        let blocked = self.take_blocked(&ctx, &frame);

        let mut textures = output.textures_delta;
        let platform_output = output.platform_output;
        let mut primitives = ctx.tessellate(output.shapes, output.pixels_per_point);

        // 纹理上传、uniform/顶点/索引写入、绘制与提交由绘制器内部完成：
        // `TexturesDelta::free` 必须等提交之后才能销毁（见 `render` 模块注释）。
        let drawn = self.painter.paint(
            frame.device,
            frame.queue,
            frame.view,
            Screen {
                size_px: frame.size_px,
                pixels_per_point: frame.pixels_per_point,
                clear: frame.clear,
            },
            &mut primitives,
            &mut textures,
        );
        if self.frames == 1 {
            tracing::info!(
                "egui 外壳首帧：size={:?} ppp={} screen_rect={:?} format={:?} app_frame={} primitives={} drawn={drawn}",
                frame.size_px,
                frame.pixels_per_point,
                self.ctx.input(|i| i.raw.screen_rect),
                frame.format,
                frame.app_frame,
                primitives.len(),
            );
        }
        self.blocked = blocked;
        platform_output
    }

    /// 指定点是否落在 egui 本帧占用区内。
    ///
    /// 占用区由各面板在绘制时登记（菜单 / 弹层 / 浮动面板 / 模态），
    /// 与 `layer_id_at` 的浮层命中互补：前者覆盖 root 层手工绘制的大面板，
    /// 后者覆盖 `Area` / `Window` 弹层。
    pub(super) fn pointer_blocked(&self, pos: egui::Pos2) -> bool {
        self.blocked.iter().any(|rect| rect.contains(pos))
    }
}

/// 按原绘制顺序绘制外壳带与覆盖面板。
fn draw_overlays(ui: &mut egui::Ui, frame: &ShellFrame<'_>, icons: &mut IconCache) {
    chrome::show_bands(ui, frame.model, icons);

    // 内嵌 ShapeDrawer：整窗形态，先铺底色，再画左右面板，最后补标题栏。
    if let Some(rect) = frame.embedded_shape_rect {
        ui.painter().rect_filled(rect, 0, frame.palette.base_bg);
    }
    if let Some(drawer) = &frame.embedded_shape_drawer {
        lumino_ui_egui::shape_drawer::show(ui, drawer);
    }
    if let Some(canvas) = &frame.embedded_shape_canvas {
        lumino_ui_egui::shape_canvas::show(ui, canvas);
    }
    if let (Some(bar), Some(rect)) = (&frame.embedded_shape_titlebar, frame.embedded_shape_rect) {
        chrome::popup_titlebar::show_in(ui, bar, icons, rect);
    }

    // 内嵌对话框：主 UI 之上叠一层 modal 面板；背景透明、输入阻断。
    for (index, dialog) in frame.embedded_dialogs.iter().enumerate() {
        chrome::embedded_dialog::show(
            ui.ctx(),
            &dialog.model,
            icons,
            dialog.rect,
            index,
            dialog.background,
        );
    }
    // 音频导出：整块面板覆盖右侧内容区。
    if let Some(panel) = &frame.audio_export {
        lumino_ui_egui::audio_export::show_panel(ui, panel);
    }
    // 形状抽屉：左侧面板 + 分割线 + 右侧画布全部由 egui 绘制。
    if let Some(panel) = &frame.shape_drawer {
        lumino_ui_egui::shape_drawer::show(ui, panel);
        lumino_ui_egui::shape_canvas::show_splitter(
            ui,
            egui::Rect::from_min_size(
                egui::pos2(panel.rect.right(), panel.rect.top()),
                egui::vec2(SPLITTER_W, panel.rect.height()),
            ),
            frame.palette.selected_bg,
        );
    }
    if let Some(canvas) = &frame.shape_canvas {
        lumino_ui_egui::shape_canvas::show(ui, canvas);
    }
    if let Some(panel) = &frame.video_export {
        lumino_ui_egui::video_export::show_panel(ui, panel);
    }
}
