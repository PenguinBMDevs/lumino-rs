//! 渲染参数构建 — build_render_params

use crate::RenderParams;
use crate::host::Host;
use crate::host::render::arrangement_cull_plan::{
    ArrangementCullView, build_arrangement_cull_plan,
};
use crate::host::render::data::{GridColors, RenderData};
use crate::host::render::onion_skin::{
    OnionCullCamera, OnionCullVisibility, build_onion_cull_plan, onion_track_range,
};
use lumino_core::storage::config::OnionSkinBackend;
use lumino_gfx::{
    ArrangementParams, ArrangementUniform, OnionCullPlan, OnionParams, RenderColors,
    RenderInstances, RenderToggles, RollLayout, TimeBaseParams, ViewportParams,
};

/// VS cull 直绘的可见占比阈值（PREF-005）。
///
/// 直绘占优条件为 `V > 0.85N`（见 `RenderParams::toggles.vs_cull` 的实测表），
/// 这里取 0.9 留余量，避免在临界缩放来回切换。
const VS_CULL_VISIBLE_FRACTION_THRESHOLD: f32 = 0.9;

/// 渲染线程的「视口指纹」：物理尺寸 + 缩放因子
///
/// # 为什么必须带缩放因子（REF-001 阶段 G-1）
///
/// 只按物理尺寸判「视口变了」会漏掉 DPI 切换——把窗口从一个显示器拖到另一个
/// 缩放比不同的显示器时，物理尺寸可能**一模一样**，只有 `scale_factor` 变了。
/// 此时渲染线程不重建离屏纹理、也不走等待路径，下一帧拿到的还是旧 DPI 的图。
///
/// 缩放因子按 `to_bits` 比较：等价于逐位比较 `f32`，避免浮点相等判定的意外。
fn viewport_key(width: u32, height: u32, scale_factor: f32) -> (u32, u32, u32) {
    (width, height, scale_factor.to_bits())
}

/// 估算「可见音符占比」（0~1）= 可见 tick 比例 × 可见 key 比例。
///
/// 用于 PREF-005 的 VS cull 直绘闸门。闸门判错会直接造成放大档 **8 倍回退**
/// （实测：1600 万音符里仅 1.5 万可见时，直绘 10.89ms vs cull 1.35ms），
/// 因此判据抽成纯函数并单测（`tests::estimate_visible_fraction_*`）。
///
/// 退化输入一律返回 0（保守关闸）：
/// - `zoom_x <= 0`（未初始化）：无法估算 → 不启用；
/// - `total_ticks == 0`（空工程）：无内容可见 → 不启用；
/// - 非有限结果（NaN/INF）：不启用。
fn estimate_visible_fraction(
    zoom_x: f32,
    canvas_width: f32,
    total_ticks: u32,
    visible_key_count: usize,
    max_key_index: f32,
) -> f32 {
    if zoom_x <= 0.0 || canvas_width <= 0.0 || total_ticks == 0 {
        return 0.0;
    }
    let viewport_ticks = (canvas_width / zoom_x).max(0.0);
    let tick_fraction = (viewport_ticks / total_ticks as f32).min(1.0);
    let key_axis = (max_key_index + 1.0).max(1.0);
    let key_fraction = (visible_key_count as f32 / key_axis).min(1.0);
    let fraction = tick_fraction * key_fraction;
    if fraction.is_finite() {
        fraction.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

/// 主题颜色与基础几何量（按原函数首批计算的顺序聚合）。
struct BaseParams {
    width: u32,
    height: u32,
    bg_r: f64,
    bg_g: f64,
    bg_b: f64,
    bg_a: f64,
    colors: GridColors,
    ppq: u16,
    is_arrangement_mode: bool,
    max_key_index: f32,
}

/// 画布偏移/尺寸与键盘列、标尺尺寸。
struct CanvasRect {
    canvas_offset: (f32, f32),
    canvas_size: (f32, f32),
    keyboard_width: f32,
    ruler_height: f32,
}

impl Host {
    /// 构建渲染参数：按原顺序逐块计算，最后逐字段装配。
    pub(crate) fn build_render_params(&mut self, data: RenderData) -> RenderParams {
        let base = compute_base(self);
        let view = compute_canvas_rect(self, base.is_arrangement_mode);
        let arrangement_uniform = build_arrangement_uniform(
            self,
            &data,
            base.is_arrangement_mode,
            view.canvas_offset,
            &base.colors,
        );
        let velocity_panel_rect = compute_velocity_panel_rect(self, base.is_arrangement_mode);
        let content_dirty = take_content_dirty(self, base.width, base.height);
        let (subpixel_note_mode, vs_cull_mode) =
            compute_cull_modes(self, view.canvas_size, base.max_key_index);

        // 卷帘骨架：键盘列 / 滚动条 / 标尺全部由 egui 绘制（gfx 网格着色器
        // discard 键盘列，egui 标尺已支持拍号分段）。模型存在时 gfx 让出骨架。
        let piano_roll = self.root.egui_piano_roll_view();

        let ppq_f32 = base.ppq as f32;
        let (ticks_per_measure, ticks_per_beat) = RenderParams::ticks_from_first_time_signature(
            ppq_f32,
            &self.root.editor.editor_state.data.time_signatures,
        );
        let vertical = self.root.editor.editor_state.is_vertical_roll;
        let onion_cull_plan =
            build_onion_cull_plan_for_frame(self, &data, &view, vertical, base.is_arrangement_mode);
        let arrangement_cull_plan =
            build_arrangement_cull_plan_for_frame(self, &data, &view, base.is_arrangement_mode);

        RenderParams {
            viewport: ViewportParams {
                size: (base.width, base.height),
                logical_size: (data.viewport_size.width, data.viewport_size.height),
                scale_factor: self.render_ctx.viewport.scale_factor(),
                scroll: data.scroll,
                zoom: data.zoom,
                keyboard_width: view.keyboard_width,
                ruler_height: view.ruler_height,
                canvas_offset: (view.canvas_offset.0, view.canvas_offset.1),
                canvas_size: (view.canvas_size.0, view.canvas_size.1),
                max_key_index: base.max_key_index,
            },
            colors: RenderColors {
                background: [base.bg_r, base.bg_g, base.bg_b, base.bg_a],
                bg: base.colors.bg,
                bg_black_key: base.colors.black_key,
                bar_line: base.colors.bar_line,
                beat_line: base.colors.beat_line,
                half_beat_line: base.colors.half_beat_line,
                grid_line: base.colors.grid_line,
                key_line: base.colors.key_line,
            },
            time_base: TimeBaseParams {
                ppq: ppq_f32,
                ticks_per_measure,
                ticks_per_beat,
                time_signatures: self.root.editor.editor_state.data.time_signatures.clone(),
            },
            instances: RenderInstances {
                ruler_ticks: data.ruler_instances,
                cc_bars: data.cc_bar_instances,
                ..RenderInstances::default()
            },
            arrangement: ArrangementParams {
                active: base.is_arrangement_mode,
                overlay_instances: data.arrangement_overlay_instances,
                overlay_back_len: data.arrangement_overlay_back_len,
                track_order: data
                    .arrangement_track_order
                    .iter()
                    .map(|&t| t as u32)
                    .collect(),
                track_visible: data.arrangement_track_visible,
                uniform: arrangement_uniform,
                cull_plan: if arrangement_cull_plan.enabled {
                    Some(Box::new(arrangement_cull_plan))
                } else {
                    None
                },
                ..ArrangementParams::default()
            },
            velocity_panel_rect,
            // 离屏场景闸门：按「画布是否真的可见」而不是只认瀑布流。
            // 导出面板 / 渲染器入口 / 卷帘关闭时，渲染线程只处理命令与音符缓冲
            // 发布（瀑布流预览依赖），跳过网格/音符/洋葱皮这块最贵的 GPU 工作。
            layout: RollLayout {
                vertical,
                skip_chrome: piano_roll.is_some(),
            },
            toggles: RenderToggles {
                skip_scene: !self.root.editor_canvas_visible(),
                subpixel_notes: subpixel_note_mode,
                vs_cull: vs_cull_mode,
            },
            content_dirty,
            // CPU 洋葱皮（Q3 B）：只在 CPU 后端置位——渲染线程据此跳过 hires 贴图
            // 叠加层（半废稿本步不改造），并绘制 `onion.frame` 透明帧。
            onion: OnionParams {
                frame: data.cpu_onion_frame,
                cpu_active: self.onion_skin_backend == OnionSkinBackend::Cpu,
                // 洋葱皮全局开关（工具栏，默认关闭）：只闸渲染通道里的 hires 贴图
                // 洋葱皮叠加层——GPU 实例层由 `SetViewState.onion_visible` 走 uniform，
                // 两条路径都从同一真源取值，关闭即「彻底关闭」。
                visible: self.onion_skin_visible(),
                // GPU cull 范围裁剪：按 tick 窗口 + 可见音轨给每轨候选区间；
                // 版本不匹配/streaming/ghost 拖动等默认关闭（旧全量 cull）。
                cull_plan: if onion_cull_plan.enabled {
                    Some(Box::new(onion_cull_plan))
                } else {
                    None
                },
            },
            ..RenderParams::default()
        }
    }
}

/// 构建本帧洋葱皮 cull 裁剪计划（`RenderParams.onion.cull_plan`）。
///
/// 仅在以下条件都满足时启用：
/// - 非走带模式、渲染线程存在且洋葱皮发送通道干净（无失败分叉）；
/// - 非 ghost 拖动（拖动期间主轨 GPU 位置是临时值，与文档索引不一致）；
/// - 相机可反解出有效 tick 窗口（由纯函数 `build_onion_cull_plan` 决定）。
///
/// `data_seq` 取 UI 侧成功发送计数快照；渲染线程只在已消费计数相等时采纳。
fn build_onion_cull_plan_for_frame(
    root: &mut Host,
    data: &RenderData,
    view: &CanvasRect,
    vertical: bool,
    is_arrangement_mode: bool,
) -> OnionCullPlan {
    if is_arrangement_mode {
        return OnionCullPlan::default();
    }
    let Some(thread) = root.render_ctx.wgpu_render_thread.as_ref() else {
        return OnionCullPlan::default();
    };
    let data_seq = thread.onion_mutation_seq();
    if thread.onion_stream_unclean() {
        return OnionCullPlan::default();
    }
    if root.root.editor.has_active_ghost_delta_state() {
        return OnionCullPlan::default();
    }
    let onion_visible = root.onion_skin_visible();
    let onion_mode = root.onion_skin_mode();
    // CPU 单轨后端：GPU 洋葱皮缓冲只驻留当前轨（其余轨由 CPU 叠加层绘制），
    // 计划只列当前轨，避免为空缺轨做文档扫描/下发无效区间。
    let gpu_onion_visible = onion_visible && root.onion_skin_backend != OnionSkinBackend::Cpu;
    let data_ref = &root.root.editor.editor_state.data;
    let track_count = data_ref
        .document
        .as_ref()
        .map(|doc| doc.track_count())
        .unwrap_or(0);
    let current_track = data_ref.current_track;
    let onion_range = onion_track_range(onion_mode, current_track, track_count, onion_visible);
    let muted_tracks: Vec<usize> = root
        .root
        .sidebar
        .tracks
        .iter()
        .filter(|t| t.is_muted)
        .map(|t| t.id)
        .collect();
    let camera = OnionCullCamera {
        scroll: data.scroll,
        zoom: data.zoom,
        viewport_size: (data.viewport_size.width, data.viewport_size.height),
        canvas_offset: view.canvas_offset,
        canvas_size: view.canvas_size,
        keyboard_width: view.keyboard_width,
        vertical,
    };
    let visibility = OnionCullVisibility {
        current_track,
        muted_tracks: &muted_tracks,
        onion_visible: gpu_onion_visible,
        onion_range,
    };
    let document = root.root.editor.editor_state.data.document.as_ref();
    let state = &mut root.render_ctx.onion_skin_state;
    build_onion_cull_plan(state, document, &camera, &visibility, data_seq)
}

/// 构建本帧走带 cull 裁剪计划（`RenderParams.arrangement.cull_plan`）。
///
/// 启用条件与卷帘同源：渲染线程存在、洋葱皮发送通道干净（版本栅栏有效）、
/// 非 ghost 拖动；否则返回默认禁用计划（渲染侧回退全量 cull）。
///
/// 相机按走带公式构造（`keyboard_width = 0`，画布偏移取走带 canvas）；
/// 可见轨集合由 [`ArrangementCullView`] 按`可见泳道 y 范围 × 未静音`计算。
fn build_arrangement_cull_plan_for_frame(
    root: &mut Host,
    data: &RenderData,
    view: &CanvasRect,
    is_arrangement_mode: bool,
) -> OnionCullPlan {
    if !is_arrangement_mode {
        return OnionCullPlan::default();
    }
    let Some((data_seq, unclean)) = root
        .render_ctx
        .wgpu_render_thread
        .as_ref()
        .map(|thread| (thread.onion_mutation_seq(), thread.onion_stream_unclean()))
    else {
        return OnionCullPlan::default();
    };
    if unclean || root.root.editor.has_active_ghost_delta_state() {
        return OnionCullPlan::default();
    }

    let (scroll_y, zoom_y, track_height) = {
        let av = &root.root.arrangement_view.viewport;
        (av.scroll_y, av.zoom_y, av.track_height)
    };
    let arr_view = ArrangementCullView {
        track_order: &data.arrangement_track_order,
        track_visible: &data.arrangement_track_visible,
        scroll_y,
        zoom_y,
        track_height,
        canvas_offset_y: view.canvas_offset.1,
        viewport_height: data.viewport_size.height,
        note_height: lumino_gfx::ARRANGEMENT_NOTE_HEIGHT,
    };
    let camera = OnionCullCamera {
        scroll: (data.scroll.0, data.scroll.1),
        zoom: (data.zoom.0, data.zoom.1),
        viewport_size: (data.viewport_size.width, data.viewport_size.height),
        canvas_offset: view.canvas_offset,
        canvas_size: view.canvas_size,
        keyboard_width: 0.0,
        vertical: false,
    };
    let document = root.root.editor.editor_state.data.document.as_ref();
    let state = &mut root.render_ctx.onion_skin_state;
    build_arrangement_cull_plan(state, document, &camera, &arr_view, data_seq)
}

/// 计算主题颜色与基础几何量（原函数首批计算，顺序不变）。
fn compute_base(root: &Host) -> BaseParams {
    let es = &root.root.editor.editor_state;
    let physical_size = root.render_ctx.viewport.physical_size();
    let theme = root.root.theme();
    let colors = GridColors::from_theme(&theme);

    let bg_r = colors.bg[0] as f64;
    let bg_g = colors.bg[1] as f64;
    let bg_b = colors.bg[2] as f64;
    let bg_a = colors.bg[3] as f64;
    let ppq = es.view.ppq;
    let is_arrangement_mode = root.root.is_arrangement_mode();
    let max_key_index = if is_arrangement_mode {
        let av = &root.root.arrangement_view.viewport;
        let track_count = root.root.sidebar.tracks.len().max(1) as f32;
        track_count * av.track_height - av.track_height / 128.0
    } else {
        (es.view.visible_key_count.saturating_sub(1)) as f32
    };
    BaseParams {
        width: physical_size.width,
        height: physical_size.height,
        bg_r,
        bg_g,
        bg_b,
        bg_a,
        colors,
        ppq,
        is_arrangement_mode,
        max_key_index,
    }
}

/// 从视口信息计算画布矩形与键盘列/标尺尺寸。
fn compute_canvas_rect(root: &Host, is_arrangement_mode: bool) -> CanvasRect {
    let es = &root.root.editor.editor_state;
    // 从 collect_viewport_info 获取 canvas_offset 和 canvas_size
    let viewport_info = root.collect_viewport_info();
    let (canvas_offset, canvas_size, keyboard_width, ruler_height) = if is_arrangement_mode {
        (
            (viewport_info.canvas_offset.x, viewport_info.canvas_offset.y),
            (viewport_info.canvas_size.x, viewport_info.canvas_size.y),
            0.0,
            0.0,
        )
    } else {
        (
            (es.canvas.offset_x, es.canvas.offset_y),
            (es.canvas.size_x, es.canvas.size_y),
            es.view.keyboard_width,
            es.view.ruler_height,
        )
    };
    CanvasRect {
        canvas_offset,
        canvas_size,
        keyboard_width,
        ruler_height,
    }
}

/// 构建走带视图的 arrangement uniform（非走带模式返回默认值）。
fn build_arrangement_uniform(
    root: &Host,
    data: &RenderData,
    is_arrangement_mode: bool,
    canvas_offset: (f32, f32),
    colors: &GridColors,
) -> ArrangementUniform {
    // 构建 arrangement uniform
    let bg_color_arr = colors.bg;
    let bar_color = colors.bar_line;
    if is_arrangement_mode {
        let av = &root.root.arrangement_view.viewport;
        let track_count = root.root.sidebar.tracks.len().max(1) as f32;
        let mut track_colors = [[0.0_f32; 4]; 16];
        // 使用当前调色板的颜色（来自 PaletteManager），
        // 超出调色板颜色数的轨道循环取色
        for (i, slot) in track_colors.iter_mut().enumerate() {
            *slot = lumino_extras::palette::current_track_color_f32(i);
        }
        let playhead_x = if root.root.editor.playback_position > 0.0 {
            root.root.editor.playback_position * av.zoom_x - data.scroll.0
        } else {
            -1.0
        };
        ArrangementUniform {
            scroll: [data.scroll.0, data.scroll.1],
            zoom: data.zoom.0,
            track_height: av.track_height,
            // 垂直缩放必须透传：音符 GPU 裁剪/绘制管线用 track_height*zoom_y
            // 计算泳道高度，与 CPU 端 lane 背景（arrangement_instances.rs 用同一
            // viewport.zoom_y）保持一致，否则缩放时音符泳道高度与背景失配。
            zoom_y: av.zoom_y,
            viewport_size: [data.viewport_size.width, data.viewport_size.height],
            canvas_offset: [canvas_offset.0, canvas_offset.1],
            playhead_x,
            bg_color: [
                bg_color_arr[0],
                bg_color_arr[1],
                bg_color_arr[2],
                bg_color_arr[3],
            ],
            bar_color: [bar_color[0], bar_color[1], bar_color[2], bar_color[3]],
            playhead_color: [
                lumino_gfx::colors::AR_PLAYHEAD_COLOR.0,
                lumino_gfx::colors::AR_PLAYHEAD_COLOR.1,
                lumino_gfx::colors::AR_PLAYHEAD_COLOR.2,
                lumino_gfx::colors::AR_PLAYHEAD_COLOR.3,
            ],
            track_colors,
            track_count,
            ..Default::default()
        }
    } else {
        ArrangementUniform::default()
    }
}

/// 计算力度面板矩形（用于 wgpu scissor 裁剪）。
fn compute_velocity_panel_rect(
    root: &Host,
    is_arrangement_mode: bool,
) -> Option<(f32, f32, f32, f32)> {
    use crate::editor::velocity::PANEL_PADDING_Y;
    // 仅在自动化面板可见时设置，否则跳过 CC bar 渲染器 prepare/draw
    if is_arrangement_mode || !root.root.sidebar.automation_panel_visible {
        None
    } else {
        let es = &root.root.editor.editor_state;
        // velocity 面板在 grid Canvas 下方，间隔 0px
        const H_SCROLLBAR_HEIGHT: f32 = 20.0;
        Some((
            es.canvas.offset_x,
            es.canvas.offset_y + es.canvas.size_y + H_SCROLLBAR_HEIGHT,
            es.canvas.size_x,
            root.root.visual.velocity_panel_height + PANEL_PADDING_Y + 10.0,
        ))
    }
}

/// 计算内容脏标记并更新视口指纹（含 render_ctx 状态写入，顺序不可变）。
fn take_content_dirty(root: &mut Host, width: u32, height: u32) -> bool {
    // ── 内容脏标记（2026-10-01 滚动拖拽全程卡顿修复）──
    //
    // 决定调用方 present 前是否必须等待渲染线程提交本帧：
    // ① 生产者置位：音符编辑增量 / 洋葱皮重传 / 预览实例变化（新产生的数据）；
    // ② 首次提交、视口物理尺寸变化或**缩放因子变化**：渲染线程会重建离屏纹理，
    //    跳过等待可能拷到刚创建、尚未渲染的空纹理。
    //
    // REF-001 G-1：键里必须带缩放因子——DPI 从 100% 切到 150% 时物理尺寸可以完全
    // 不变，只按物理尺寸判会漏掉"视口变了"，渲染线程继续拿旧 DPI 的图。
    //
    // 注意：随视口每帧重算的派生实例（网格/标尺/走带覆盖层/CC 柱）**不**置位——
    // 它们落后一帧无感知，置位会让纯滚动帧永远走等待路径、免等待策略失效。
    let viewport_key = viewport_key(width, height, root.render_ctx.viewport.scale_factor());
    let viewport_changed = root.render_ctx.last_sent_viewport != Some(viewport_key);
    let content_dirty =
        std::mem::take(&mut root.render_ctx.render_content_dirty) || viewport_changed;
    root.render_ctx.last_sent_viewport = Some(viewport_key);
    content_dirty
}

/// 计算亚像素档位与 VS cull 直绘闸门（判据顺序与原来一致）。
fn compute_cull_modes(root: &Host, canvas_size: (f32, f32), max_key_index: f32) -> (bool, bool) {
    let es = &root.root.editor.editor_state;
    // ── 亚像素档位（PREF-004 P1）──
    //
    // 判据：最细可画音符（吸附精度，单位 tick）在时间轴缩放下也不足 1 像素，
    // 即 `zoom_x × snap_precision < 1`。此时：
    //   - quad 的形状/描边已无视觉意义（真机上 quad 路径会因 horiz_margin 巨大
    //     把整块判成描边色，反而更失真）；
    //   - 每音符仍要付「4 顶点 + 2 三角形」的图元固定成本，真机实测该成本
    //     是全景帧的主导项（16M 全景 draw 11.97ms vs cull 1.39ms）。
    // 因此切点图元直绘。仅横向卷帘生效（纵向转置版无点入口）。
    let subpixel_note_mode = !es.is_vertical_roll
        && es.view.zoom_x > 0.0
        && es.view.snap_precision > 0.0
        && es.view.zoom_x * es.view.snap_precision < 1.0;

    // ── VS cull 直绘闸门（PREF-005）──
    //
    // 直绘把「一趟 compute 扫全量」换成「顶点着色器为全部实例各跑一遍」，
    // 真机实测（RTX 2060）：全量可见时直绘快 ~12%，而放大档（1.5 万可见 /
    // 1600 万总数）直绘慢 8 倍。由 `0.65N < 0.10N + 0.65V` 得占优条件
    // `V > 0.85N`，故此处按「可见 tick 比例 × 可见 key 比例」估算可见占比，
    // 超过阈值才启用（留余量取 0.9，避免临界抖动）。
    //
    // 两条路径已由 `direct_tests` 证明逐位像素等价 ⇒ 闸门切换零视觉风险。
    let visible_fraction = estimate_visible_fraction(
        es.view.zoom_x,
        canvas_size.0,
        es.view.total_ticks,
        es.view.visible_key_count as usize,
        max_key_index,
    );
    let vs_cull_mode =
        !es.is_vertical_roll && visible_fraction > VS_CULL_VISIBLE_FRACTION_THRESHOLD;
    (subpixel_note_mode, vs_cull_mode)
}

#[cfg(test)]
mod tests {
    use super::{VS_CULL_VISIBLE_FRACTION_THRESHOLD, estimate_visible_fraction, viewport_key};

    /// 1920px 画布 + 128 键（max_key_index = 127）
    const CANVAS_W: f32 = 1920.0;
    const KEYS: usize = 128;
    const MAX_KEY: f32 = 127.0;

    /// REF-001 G-1：同物理尺寸、不同 DPI 必须被判为「视口变了」
    #[test]
    fn viewport_key_detects_scale_factor_change() {
        let at_100 = viewport_key(1920, 1080, 1.0);
        let at_150 = viewport_key(1920, 1080, 1.5);

        assert_ne!(
            at_100, at_150,
            "物理尺寸相同、缩放因子不同时，视口指纹必须不同——否则渲染线程不会重建离屏纹理"
        );
        assert_eq!(
            viewport_key(1920, 1080, 1.5),
            at_150,
            "同一视口重复取值必须稳定"
        );
    }

    /// 闸门必须**打开**：全曲缩放到屏 + 全键可见（可见占比 ≈ 1.0）。
    ///
    /// 这是直绘唯一占优的档位（实测省掉 cull pass ≈ 10%）。
    #[test]
    fn estimate_visible_fraction_full_view_opens_gate() {
        // 全曲 4M tick，zoom_x 取「整曲刚好入屏」
        let zoom_x = CANVAS_W / 4_000_000.0;
        let fraction = estimate_visible_fraction(zoom_x, CANVAS_W, 4_000_000, KEYS, MAX_KEY);
        assert!(
            fraction > VS_CULL_VISIBLE_FRACTION_THRESHOLD,
            "全曲视图应开闸，实际占比 {fraction}"
        );
    }

    /// 闸门必须**关闭**：放大档（可见 tick 占比极小）。
    ///
    /// 这是本卡最关键的回归守卫：该档实测直绘比 cull 慢 8 倍
    /// （1600 万音符 / 1.5 万可见：10.89ms vs 1.35ms）。
    #[test]
    fn estimate_visible_fraction_zoomed_in_keeps_gate_closed() {
        // 2 px/tick × 52 键可见
        let fraction = estimate_visible_fraction(2.0, CANVAS_W, 4_000_000, 52, MAX_KEY);
        assert!(
            fraction <= VS_CULL_VISIBLE_FRACTION_THRESHOLD,
            "放大档必须关闸（否则 8 倍回退），实际占比 {fraction}"
        );
        assert!(
            fraction < 0.01,
            "放大档可见占比应远低于阈值，实际 {fraction}"
        );
    }

    /// 退化输入一律保守关闸，不得产生 NaN/INF 让比较式误判为「开」。
    #[test]
    fn estimate_visible_fraction_degenerate_inputs_keep_gate_closed() {
        for (zoom_x, canvas_w, total_ticks, label) in [
            (0.0, CANVAS_W, 4_000_000, "zoom_x = 0"),
            (-1.0, CANVAS_W, 4_000_000, "zoom_x < 0"),
            (2.0, 0.0, 4_000_000, "画布宽 0"),
            (2.0, CANVAS_W, 0, "空工程 total_ticks = 0"),
            (f32::NAN, CANVAS_W, 4_000_000, "zoom_x = NaN"),
            (f32::INFINITY, CANVAS_W, 4_000_000, "zoom_x = INF"),
        ] {
            let fraction = estimate_visible_fraction(zoom_x, canvas_w, total_ticks, KEYS, MAX_KEY);
            assert!(
                fraction.is_finite() && fraction <= VS_CULL_VISIBLE_FRACTION_THRESHOLD,
                "{label}：应保守关闸，实际 {fraction}"
            );
        }
    }
}
