//! 渲染数据收集 — 收集走带实例与渲染所需数据
//!
//! 包含 Host 的以下方法：
//! - `collect_render_data`: 收集渲染所需数据
//! - `collect_arrangement_instances`: 收集走带视图实例

use crate::host::Host;
use crate::host::render::cpu_onion::snap_scroll_x;
use crate::host::render::data::RenderData;
use lumino_core::storage::config::OnionSkinBackend;
use lumino_gfx::{ArrangementNoteInstance, ArrangementSceneParams, ArrangementViewColors};

/// sRGB 主题色 → 线性 RGB 三通道。
///
/// gfx 离屏目标是 sRGB 纹理，着色器输出由硬件编码一次；uniform/实例颜色必须传
/// **线性**值，屏幕像素才等于主题色板。深色主题漏转换会整体提亮（背景发灰）。
fn linear_rgb(color: lumino_ui_core::geom::Color) -> [f32; 3] {
    let [r, g, b, _] = color.into_linear();
    [r, g, b]
}

impl Host {
    /// 收集走带视图渲染数据。
    ///
    /// 返回 `(覆盖层实例, 覆盖层背景层数, 常驻音符实例 Option)`。
    /// 常驻音符实例以 note-space 存储、由着色器定位，仅在音符数据/轨道顺序/纵向可见轨
    /// 范围变化时才重建（返回 `Some`）；横向滚动只更新 uniform，本函数返回 `None`，
    /// 渲染线程复用 GPU 上的常驻缓冲——彻底消除每帧 ~67ms 的实例重建。
    pub(super) fn collect_arrangement_instances(
        &mut self,
    ) -> (Vec<ArrangementNoteInstance>, usize, Vec<usize>) {
        puffin::profile_scope!("collect_arrangement_instances");

        let track_order: Vec<usize> = self.root.sidebar.tracks.iter().map(|t| t.id).collect();
        let viewport_info = self.collect_viewport_info();
        let av = &self.root.arrangement_view.viewport;

        let viewport = lumino_gfx::ArrangementViewport {
            scroll_x: av.scroll_x,
            scroll_y: av.scroll_y,
            zoom_x: av.zoom_x,
            zoom_y: av.zoom_y,
            track_height: av.track_height,
            canvas_offset: [viewport_info.canvas_offset.x, viewport_info.canvas_offset.y],
            canvas_size: [viewport_info.canvas_size.x, viewport_info.canvas_size.y],
            total_ticks: av.total_ticks,
            ppq: av.ppq,
        };

        let track_visible: Vec<bool> = self
            .root
            .sidebar
            .tracks
            .iter()
            .map(|t| !t.is_muted)
            .collect();

        // 从主题提取走带视图颜色
        let colors = arrangement_view_colors(self);

        // 走带视图轨道颜色：统一使用当前调色板（与 ArrangementUniform 一致），
        // 避免与 gfx 硬编码 ARRANGEMENT_PALETTE 双轨制造成颜色不同步。
        let track_colors = arrangement_track_colors(self, &track_order);

        let scene_params = ArrangementSceneParams {
            viewport: &viewport,
            track_order: &track_order,
            track_colors: &track_colors,
            track_visible: &track_visible,
            midi_doc: self.root.editor.editor_state.data.document.as_ref(),
            playback_position: self.root.editor.playback_position,
            colors: &colors,
            note_height: lumino_gfx::ARRANGEMENT_NOTE_HEIGHT,
            ghost_notes: &self.root.arrangement_view.ghost_notes,
            sel_rect: self
                .root
                .editor
                .editor_state
                .data
                .arrange_selection
                .rects
                .first()
                .map(|rect| {
                    (
                        rect.tick_start as f64,
                        rect.tick_end as f64,
                        rect.track_low as usize,
                        rect.track_high as usize,
                    )
                }),
            drag_sel_rect: self.root.arrangement_view.drag_sel_rect,
            time_signatures: &self.root.editor.editor_state.data.time_signatures,
        };

        // 覆盖层（背景/lane/网格/框选/ghost/指示线）每帧重建（实例数很少，开销可忽略）。
        // 音符层不再在此构建：走带直接复用钢琴卷帘常驻 GPU 音符缓冲（零第二份显存），
        // 由渲染线程依据 onion 段表 + 侧栏音轨顺序分音轨绘制（见 gfx run.rs）。
        let mut overlay = Vec::new();
        lumino_gfx::build_arrangement_overlay_back(&mut overlay, &scene_params);
        let overlay_back_len = overlay.len();
        lumino_gfx::build_arrangement_overlay_front(&mut overlay, &scene_params);

        (overlay, overlay_back_len, track_order)
    }

    /// 收集渲染所需的数据
    pub(crate) fn collect_render_data(&mut self) -> RenderData {
        crate::profiling::tracy_span!("ui.collect_render_data");
        let viewport_size = self.render_ctx.viewport.logical_size();

        // 走带模式下，同步视口到 canvas_size/canvas_offset 到 arrangement_view.viewport
        // 这些值用于 handlers.rs 的滚动范围钳制和 view.rs 的滚动条滑块计算
        // 而 collect_viewport_info() 每帧计算正确值但不会自动写回
        if self.root.is_arrangement_mode() {
            sync_arrangement_canvas_geometry(self, viewport_size.width, viewport_size.height);
        }

        let (mut scroll, zoom) = if self.root.is_arrangement_mode() {
            let av = &self.root.arrangement_view.viewport;
            ((av.scroll_x, av.scroll_y), (av.zoom_x, av.zoom_y))
        } else {
            let editor = &self.root.editor;
            (editor.scroll(), editor.zoom())
        };

        // CPU 洋葱皮：横向滚动吸附到物理像素网格，GPU 网格/当前轨与 CPU 帧
        // 共用同一值（≤0.5 逻辑像素的像素吸附），既保证逐像素对齐，也让帧可以
        // 按整数像素复用/平移。GPU 后端与走带/纵向卷帘保持实时滚动，零行为变化。
        if self.onion_skin_backend() == OnionSkinBackend::Cpu
            && !self.root.is_arrangement_mode()
            && !self.root.editor.editor_state.is_vertical_roll
        {
            scroll.0 = snap_scroll_x(scroll.0, self.render_ctx.viewport.scale_factor());
        }

        // 标尺实例由 GPU 线程的 RulerRenderer::prepare 内部基于缓存生成，
        // UI 线程不再每帧重复生成——之前每帧调用 generate_ruler_instances 是冗余的：
        // 1. 生成内容完全没被 GPU 使用（仅取 is_empty/len 判断）
        // 2. 与 GPU 端 cached_instances 的参数（keyboard_width 等）不一致时长度可能不同，
        //    作为 instance_count 传给 draw 会读到 buffer 末尾的垃圾数据
        // 3. 滚动/缩放时每帧 O(N) CPU 工作 + Vec 分配，纯属浪费
        // 字段保留为空 Vec 以维持 RenderData 结构体兼容性。
        let ruler_instances = vec![];

        crate::profiling::tracy_zone!("ui.update_note_data_for_wgpu_thread", {
            self.update_note_data_for_wgpu_thread();
        });

        // 收集走带视图渲染数据：覆盖层每帧重建；音符层复用钢琴卷帘常驻 GPU 缓冲
        // （侧栏音轨顺序传给渲染线程，由其按洋葱皮段表分音轨绘制）。
        let (arrangement_overlay_instances, arrangement_overlay_back_len, arrangement_track_order) =
            if self.root.is_arrangement_mode() {
                puffin::profile_scope!("collect_arrangement_instances");
                self.collect_arrangement_instances()
            } else {
                (vec![], 0, Vec::new())
            };

        // 各泳道可见性（静音/隐藏）与 side bar 对齐；非走带模式为空
        let arrangement_track_visible = collect_arrangement_track_visible(self);

        // 构建 CC 柱状条实例（背景/网格/中心线），仅在自动化面板可见时构建
        let cc_bar_instances = collect_cc_bar_instances(self);

        // 洋葱皮流式上传：由 stream_onion_skin_instances 在检测到变化时
        // 分块构建 + send 到 WGPU 线程的 streaming channel，不再通过 RenderData 传输。
        crate::profiling::tracy_zone!("ui.stream_onion_skin_instances", {
            self.stream_onion_skin_instances();
        });

        // CPU 洋葱皮叠加层（Q3 B）：后端为 CPU 时生成/复用透明帧，GPU 后端恒 None。
        // 帧内容更新时内部已置内容脏（present 前等待新帧）。
        let cpu_onion_frame = self.update_cpu_onion_frame(scroll.0);

        RenderData {
            scroll,
            zoom,
            viewport_size,
            ruler_instances,
            arrangement_overlay_instances,
            arrangement_overlay_back_len,
            arrangement_track_order,
            arrangement_track_visible,
            cc_bar_instances,
            cpu_onion_frame,
        }
    }
}

/// 走带视图颜色：主题色板 → 线性 uniform / 实例颜色。
fn arrangement_view_colors(root: &Host) -> ArrangementViewColors {
    let theme = root.root.theme();
    use crate::editor::grid::theme::ThemeExt;
    let is_light = theme.is_light();
    let palette = theme.extended_palette().background;
    let arr_bg = if is_light {
        palette.weak.color
    } else {
        palette.base.color
    };
    let arr_lane_even = if is_light {
        palette.weakest.color
    } else {
        palette.weak.color
    };
    let arr_lane_odd = if is_light {
        palette.strong.color
    } else {
        palette.base.color
    };
    let arr_measure_line = if is_light {
        lumino_ui_core::geom::Color {
            a: 0.8,
            ..lumino_ui_core::geom::Color::BLACK
        }
    } else {
        lumino_ui_core::geom::Color {
            a: 0.8,
            ..lumino_ui_core::geom::Color::WHITE
        }
    };
    ArrangementViewColors {
        // gfx 离屏目标是 sRGB 纹理：uniform/实例颜色必须是线性值，否则会被
        // 硬件再编码一次（深色主题整体提亮，与 GridColors::from_theme 同口径）。
        bg: linear_rgb(arr_bg),
        lane_even: linear_rgb(arr_lane_even),
        lane_odd: linear_rgb(arr_lane_odd),
        measure_line: arr_measure_line.into_linear(),
        playhead: [
            lumino_gfx::colors::AR_PLAYHEAD_COLOR.0,
            lumino_gfx::colors::AR_PLAYHEAD_COLOR.1,
            lumino_gfx::colors::AR_PLAYHEAD_COLOR.2,
            lumino_gfx::colors::AR_PLAYHEAD_COLOR.3,
        ],
        sel_rect: [
            lumino_ui_core::constants::editor::SELECTION_BOX_FILL_COLOR.r,
            lumino_ui_core::constants::editor::SELECTION_BOX_FILL_COLOR.g,
            lumino_ui_core::constants::editor::SELECTION_BOX_FILL_COLOR.b,
        ],
    }
}

/// 走带视图轨道颜色表（按文档音轨索引取模当前调色板；仅 ghost 取色使用）。
fn arrangement_track_colors(root: &Host, track_order: &[usize]) -> Vec<[f32; 3]> {
    // 用**文档音轨索引**直查，长度必须覆盖 `track_order` 中出现的全部文档轨 id：
    // 取色规则本体是 `current_track_color_f32(doc_track)`（音符层同规则，内部按
    // 调色板长度取模）。旧的 12 项定长镜像在调色板非 12 色、或文档轨 id ≥ 12 时
    // 会串色/越界——ghost 预览与真实音符就会不同色。
    //
    // 唯一消费者是 ghost 取色，故**未拖动时不分配**：非拖动态保持零新增分配。
    if root.root.arrangement_view.ghost_notes.is_empty() {
        Vec::new()
    } else {
        let color_slots = track_order
            .iter()
            .copied()
            .max()
            .map_or(0, |max_doc| max_doc.saturating_add(1));
        (0..color_slots)
            .map(|i| {
                let c = lumino_extras::palette::current_track_color_f32(i);
                [c[0], c[1], c[2]]
            })
            .collect()
    }
}

/// 走带模式下把 canvas 几何写回 `arrangement_view.viewport`。
///
/// `canvas_size` / `canvas_offset` 供 handlers.rs 的滚动范围钳制与 view.rs 的
/// 滚动条滑块计算；`collect_viewport_info()` 每帧算出正确值但不会自动写回。
fn sync_arrangement_canvas_geometry(root: &mut Host, logical_width: f32, logical_height: f32) {
    let sidebar_width = root.root.sidebar.width() as f32;
    let th = root.root.toolbar.height();
    let tbo = if cfg!(target_os = "macos") { 0.0 } else { 30.0 };
    let geometry = crate::host::render::arrangement_geometry::arrangement_canvas_geometry(
        logical_width,
        logical_height,
        sidebar_width,
        th,
        tbo,
    );
    let track_count = root.root.sidebar.tracks.len().max(1);
    let vp = &mut root.root.arrangement_view.viewport;
    let previous_canvas_h = vp.canvas_size.y;
    let previous_total_h = track_count as f32 * vp.track_height * vp.zoom_y;
    let was_filled = previous_total_h + 0.5 >= previous_canvas_h;
    vp.canvas_size = lumino_message::types::geometry::Point2::new(geometry.size.x, geometry.size.y);
    vp.canvas_offset =
        lumino_message::types::geometry::Point2::new(geometry.offset.x, geometry.offset.y);
    // 视口变高后若原本刚好铺满，按新视口重新钳到“全部轨道铺满”，避免底部露白；
    // 本来就不足视口的少量轨道保持原缩放，不强行放大。
    if was_filled
        && let Some(fit) = vp.fit_zoom_y(track_count)
        && vp.zoom_y < fit
    {
        vp.zoom_y = fit.min(crate::constants::editor::zoom::MAX_ARRANGEMENT_ZOOM_Y);
    }
    // 视口/轨道数量变化后立即钳正纵向滚动，避免滚动偏移越过轨道尾部露出空白。
    vp.clamp_scroll_y(track_count);
}

/// 各泳道可见性（静音/隐藏）与 side bar 对齐；非走带模式为空。
fn collect_arrangement_track_visible(root: &Host) -> Vec<bool> {
    if root.root.is_arrangement_mode() {
        root.root
            .sidebar
            .tracks
            .iter()
            .map(|t| !t.is_muted)
            .collect()
    } else {
        Vec::new()
    }
}

/// CC 柱状条实例（背景/网格/中心线）。
///
/// 仅在自动化面板可见时构建，否则跳过 308ms 的无效计算。
fn collect_cc_bar_instances(root: &Host) -> Vec<lumino_gfx::CcBarInstance> {
    if root.root.is_arrangement_mode() || !root.root.sidebar.automation_panel_visible {
        vec![]
    } else {
        puffin::profile_scope!("build_cc_bar_instances");
        root.build_cc_bar_instances()
    }
}
