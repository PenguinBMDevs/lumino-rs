//! CPU 洋葱皮接入 Host 渲染链路（Q3 B：GPU 只保留当前轨 + CPU 叠加层）。
//!
//! # 分工
//!
//! - **GPU**：当前轨（主音轨）——常驻 GPU 音符缓冲，事件级增量更新；
//! - **CPU**（本模块）：非当前轨 + 非静音轨——`lumino-cpu-onion` 光栅成透明背景
//!   RGBA8 帧，经 `lumino_gfx::CpuOnionFrame` 交渲染线程作为叠加层绘制
//!   （网格之后、GPU 洋葱皮与当前轨之前）。
//!
//! # 每帧流程（`collect_render_data` → 本模块 → `RenderData` → `RenderParams`）
//!
//! 1. 后端不是 `Cpu` → 彻底停用（释放渲染器/索引），`frame = None`（默认路径零变化）；
//! 2. 走带模式 / 纵向卷帘 / 无文档 / 相机退化 → 本帧不绘制；
//! 3. 相机换算到**物理像素**（与 GPU 主轨屏幕坐标同口径，见 [`camera`]）；
//! 4. 静音表按**文档轨数**展开（侧栏音轨 id 越界安全忽略）；
//! 5. 状态机冻结：指纹不变 → 复用上一帧与同一 `version`；变化 → 重新 `render_full`、
//!    版本递增并置内容脏（`mark_render_content_dirty`），保证 present 等到新帧。
//!
//! # 本步已知边界（Step 4b / Step 5b 已接管项）
//!
//! - `track_notes_gen` 变化但**没有原子变更记录**时仍可能整份索引重建
//!   （Step 5a 已对可表达的增量走 `with_changes_fast`，剩直接写路径按受影响轨补齐）；
//! - 每帧像素仍做**整帧快照**（`Vec<u8>` → `Arc<[u8]>`）：Step 5b 只把 **GPU 上传**
//!   降成脏矩形（`CpuOnionFrame::dirty_rect`），CPU 侧拷贝未变——
//!   区域重绘是原地改写渲染缓冲，不与上一帧共享；
//! - 纵向卷帘本步直接跳过 CPU 帧（坐标未做转置，画上去会错位）；
//!   走带模式的音符层复用 GPU 段表绘制全部音轨，因此走带布局下不启用单轨模式；
//! - Step 4a 只在**切换点**设闸：加载 MIDI 后禁止切换（`onion_backend_locked`）、
//!   走带/瀑布流/导出中/视频导出面板仅打开时拒绝切到 CPU、纵向卷帘下切 CPU 会先自动
//!   退回横向（`host::dialog::apply::onion`）；
//! - 力度颜色显示（`settings.display.velocity_color_enabled`）只在 GPU 钢琴卷帘
//!   着色器生效：本 CPU 叠加层绘制的非当前轨保持轨道基色，只随 GPU 渲染的主轨
//!   会按力度调整亮度——已知差异已在 `lumino-cpu-onion` crate 文档登记（2026-12 确认
//!   暂不实现 CPU 侧），后续接入时需同步 `NoteStyle` 的力度维度。
//! - Step 4b 补**入口**闸：已处在 CPU 后端时，纵向卷帘 / 工程走带 / 全屏瀑布流 /
//!   右侧栏钢琴瀑布预览 / 视频导出面板与开始导出一律拒绝 + Toast
//!   （`root::handlers::cpu_guard`，Runner 侧另有最终兜底），因此下面的
//!   「纵向往带直接跳过」分支只是**纵深防御**，不再是用户可达的静默降级。

use lumino_core::storage::config::OnionSkinBackend;
use lumino_gfx::CpuOnionFrame;
use lumino_midi_model::MidiDocument;

use crate::host::Host;
use crate::host::render::onion_skin::mute_fingerprint_of;
use crate::sidebar::Sidebar;

mod camera;
mod density_cache;
mod output;
mod plan;
mod state;

pub(crate) use camera::snap_scroll_x;
pub(crate) use state::CpuOnionState;

use camera::CpuOnionCameraInput;
use output::CpuOnionOutput;
use state::CpuOnionFrameKey;

impl Host {
    /// 当前洋葱皮渲染后端（只读）。
    pub fn onion_skin_backend(&self) -> OnionSkinBackend {
        self.onion_skin_backend
    }

    /// 洋葱皮后端是否锁定（**加载 MIDI 后禁止切换**的用户硬约束）。
    ///
    /// 判定取会话锁（`host::session_lock::MidiLoadLock`），即「**是否加载过真实
    /// MIDI/工程**」这一单一真源：
    /// - 真实 MIDI/工程载入 → `Host::set_midi_document` → 锁定；
    /// - 启动 / 新建 / 关闭工程 → `Host::init_blank_project` → 解锁。
    ///
    /// **刻意不用 `document.is_some()`**：启动即会 `init_blank_project` 挂一份 2 轨
    /// 空白 `MidiDocument`，用「有文档」当锁会让设置页后端下拉从第一帧起永久锁定——
    /// 空白工程里既选不了 CPU 也切不回 GPU，功能等于不可用。用户约束是「加载 MIDI
    /// 后禁止切换」，空白工程不是加载 MIDI。
    ///
    /// 设置对话框是独立 `Host`（Root 里没有会话状态），因此锁定态必须由主窗口
    /// 主动注入（`Host::set_settings_onion_backend_locked`），对话框不得自行判定。
    pub fn onion_backend_locked(&self) -> bool {
        self.midi_load.is_loaded()
    }

    /// 切换洋葱皮渲染后端（由设置页触发；调用前必须过 `apply_onion_backend_switch` 守卫）。
    ///
    /// 切换必须让三样缓存都失效：
    /// - GPU 段表：单轨 ↔ 全轨语义变化 → 强制下一次全量会话；
    /// - CPU 帧：指纹包含后端语义，直接清空由下一帧重建；
    /// - 编辑器侧的 CPU 洋葱皮脏区记录开关：只有 CPU 后端才值得为每笔编辑付费
    ///   （见 `EditorData::set_cpu_onion_dirty_enabled`，默认 GPU 零开销）。
    pub fn set_onion_skin_backend(&mut self, backend: OnionSkinBackend) {
        if self.onion_skin_backend == backend {
            return;
        }
        self.onion_skin_backend = backend;
        self.render_ctx.onion_skin_state.force_full_next();
        self.cpu_onion_state.deactivate();
        // CPU 瀑布流状态与纹理视图随后端切换一起失效（切回 GPU 由 KeyboardRenderer 重建）
        self.deactivate_cpu_waterfall();
        // 切到 CPU 开启记录；切回 GPU 关闭并清空残留脏区（关闭动作内含 clear）
        self.root
            .editor
            .editor_state
            .data
            .set_cpu_onion_dirty_enabled(backend == OnionSkinBackend::Cpu);
        self.mark_dirty();
    }

    /// 生成/复用 CPU 洋葱皮帧（每帧由 `collect_render_data` 调用）。
    ///
    /// 返回 `Some(frame)` 时调用方必须把它放进 `RenderData::cpu_onion_frame`，
    /// 由 `build_render_params` 透传到 `RenderParams::onion.frame`。
    ///
    /// 帧自带 `dirty_rect`（区域重绘时为具体矩形，整帧/复用帧为 `None`），透传
    /// 时**不得剥离**——gfx 据此把整帧上传降成局部上传（Step 5b）。
    ///
    /// 只有**重新光栅化**的帧才置内容脏（`render_content_dirty`）——复用帧与
    /// 「只更新快照/索引」的帧都不置位，否则纯滚动/当前轨拖动会退化成每帧等待
    /// 渲染线程，present 节奏崩掉。
    pub(crate) fn update_cpu_onion_frame(&mut self, render_scroll_x: f32) -> Option<CpuOnionFrame> {
        crate::profiling::tracy_span!("ui.cpu_onion.update_frame");
        match cpu_onion_frame_gate(self.onion_skin_backend, self.onion_skin_visible()) {
            // 默认后端是 GPU：本步完全不参与，零行为变化
            CpuOnionFrameGate::Deactivate => {
                self.cpu_onion_state.deactivate();
                // 防御：异常路径下残留的脏区不得泄漏到下一次切回 CPU
                self.root.editor.editor_state.data.clear_cpu_onion_dirty();
                return None;
            }
            // 洋葱皮全局开关关闭：本帧不画，但**不卸载、不 drop 脏区**——
            // 渲染器/帧缓存/脏区全部保留，重新打开时按累积脏区一次性补齐
            // （`track_notes_gen` 变化另有整帧兜底）。关闭期间不为编辑付光栅化成本。
            CpuOnionFrameGate::Hidden => return None,
            CpuOnionFrameGate::Draw => {}
        }
        let output = build_cpu_onion_output(self, render_scroll_x);
        if self.cpu_onion_state.has_pending_build() {
            // P3：大文档索引/密度在后台构建，持续请求重绘轮询结果；
            // 完成后下一帧 `poll_pending_build` 安装并直接渲染。
            self.window_ctx.window.request_redraw();
        }
        // 区域重绘时把脏区打出来（trace）：gfx 侧按它做局部上传，出问题时这是
        // 唯一能对齐「CPU 认为变了哪块」与「GPU 写了哪块」的现场
        if let Some(rect) = output.dirty {
            tracing::trace!(
                x = rect.x,
                y = rect.y,
                width = rect.width,
                height = rect.height,
                "[cpu-onion] 区域重绘（gfx 只上传该矩形）"
            );
        }
        if output.rebuilt {
            crate::profiling::tracy_plot!("ui.cpu_onion.rebuilt", 1.0);
            self.render_ctx.mark_render_content_dirty();
        } else {
            crate::profiling::tracy_plot!("ui.cpu_onion.rebuilt", 0.0);
        }
        crate::profiling::tracy_plot!(
            "ui.cpu_onion.has_dirty_rect",
            if output.dirty.is_some() { 1.0 } else { 0.0 }
        );
        output.frame
    }
}

/// 本帧不绘制时的空输出（只负责构造返回值）。
///
/// 帧缓存由调用方按各分支语义清理：`clear_frame` 与脏区的保留/丢弃在各分支
/// 并不相同，因此不在这里一并处理。
fn empty_cpu_onion_output() -> CpuOnionOutput {
    CpuOnionOutput {
        frame: None,
        rebuilt: false,
        // 不绘制：没有帧，也就没有「相对上一帧的脏区」
        dirty: None,
    }
}

/// 收集静音映射：`(文档轨长的静音表, 静音音轨 id 列表)`。
///
/// 静音 id 来自 `Sidebar` 的按代次缓存（无静音时零遍历）；`muted` 掩码只填
/// 命中的少数索引，不再每帧扫描 25k 条轨。侧栏音轨 id 可能超出文档轨数
/// （删轨/协作同步中间态）——越界 id 只进指纹、不进静音表，绝不越界索引。
fn collect_muted_tracks(sidebar: &Sidebar, track_count: usize) -> (Vec<bool>, Vec<usize>) {
    let ids = sidebar.muted_track_ids_cached();
    let mut muted = vec![false; track_count];
    for &id in &ids {
        if let Some(slot) = muted.get_mut(id) {
            *slot = true;
        }
    }
    (muted, ids)
}

/// CPU 洋葱皮帧的生成本帧闸门（纯函数：Host 侧只做派发，契约可单测）。
///
/// 三态而不是两个 `if`：`Deactivate` 与 `Hidden` 的**处置完全不同**——混在一起
/// 很容易把「关闭洋葱皮开关」写成「停用 CPU 后端」，那会 drop 帧缓存并把关闭
/// 期间累积的脏区静默丢掉（重新打开时画面停在旧内容）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CpuOnionFrameGate {
    /// 生成 / 复用帧
    Draw,
    /// 后端不是 CPU：停用渲染器并清脏区（默认 GPU 后端路径）
    Deactivate,
    /// 洋葱皮全局开关关闭：本帧不画，渲染器 / 帧缓存 / 脏区全部保留
    Hidden,
}

/// 判定本帧 CPU 洋葱皮帧的处置（后端优先：非 CPU 后端一律停用）。
pub(crate) fn cpu_onion_frame_gate(
    backend: OnionSkinBackend,
    onion_visible: bool,
) -> CpuOnionFrameGate {
    if backend != OnionSkinBackend::Cpu {
        CpuOnionFrameGate::Deactivate
    } else if onion_visible {
        CpuOnionFrameGate::Draw
    } else {
        CpuOnionFrameGate::Hidden
    }
}

/// 收集相机/静音/指纹/脏区并驱动帧状态机（不置内容脏，由调用方决定）。
///
/// `render_scroll_x` 是**吸附到物理像素后**的逻辑横向滚动（由
/// `collect_render_data` 计算，GPU 网格/当前轨共用同一值），保证 CPU 帧
/// 与网格逐像素对齐；纵向滚动仍用 `es.view.scroll_y`。
fn build_cpu_onion_output(root: &mut Host, render_scroll_x: f32) -> CpuOnionOutput {
    crate::profiling::tracy_span!("ui.cpu_onion.build_output");
    // 走带模式：渲染通道在 arrangement 分支提前返回，CPU 叠加层结构上不会绘制；
    // 纵向卷帘：本步坐标未转置（Step 4 禁用 CPU 后端），跳过以免错位；
    // 全屏瀑布流：主区域由 CPU 瀑布流播放器独占（egui 外部纹理），水平洋葱层不可见。
    //
    // **不 take 脏区**：这些路径只是「暂时看不到」，回到钢琴卷帘后必须一次性
    // 消费掉这段时间的编辑，否则脏区被静默丢弃 → CPU 帧永久停在旧内容。
    if root.root.is_arrangement_mode()
        || root.root.editor.editor_state.is_vertical_roll
        || root.root.state.current_mode == crate::titlebar::mode_toggle::AppMode::Waterfall
    {
        root.cpu_onion_state.clear_frame();
        return empty_cpu_onion_output();
    }

    let input = cpu_onion_camera_input(root, render_scroll_x);
    let track_count = root
        .root
        .editor
        .editor_state
        .data
        .document
        .as_ref()
        .map_or(0, MidiDocument::track_count);
    let Some(mut geometry) = input.to_physical() else {
        root.cpu_onion_state.clear_frame();
        return empty_cpu_onion_output();
    };
    // 横向滚动已由 Host 吸附到物理像素；这里再 round 一次，消除
    // `logical × scale` 的 f32 尾差（125%/150% DPI 下 10.000001 → 10），
    // 保证 `shift_frame(dx)` 的整数增量与整帧渲染逐像素同口径。
    geometry.camera.scroll_x = (input.scroll.0 * input.scale_factor).round();
    if track_count == 0 {
        // 无文档：本帧不绘制；脏区保留（下次加载必然走整帧兜底）
        root.cpu_onion_state.clear_frame();
        return empty_cpu_onion_output();
    }

    let (muted, mut muted_ids) = crate::profiling::tracy_zone!("ui.cpu_onion.collect_muted", {
        collect_muted_tracks(&root.root.sidebar, track_count)
    });
    // 每帧消费一次脏区；`onion_dirty_tracks` 是「变化来源」的独立真源
    // （GPU 洋葱皮也在用，不能 take，只 clone）。
    let (dirty, direct_edits, direct_overflow, direct_bbox, dirty_tracks) =
        crate::profiling::tracy_zone!("ui.cpu_onion.take_dirty", {
            let data = &mut root.root.editor.editor_state.data;
            let (direct, overflow, bbox) = data.take_cpu_onion_direct_edits();
            (
                data.take_cpu_onion_dirty(),
                direct,
                overflow,
                bbox,
                data.onion_dirty_tracks.clone(),
            )
        });
    let es = &root.root.editor.editor_state;
    let Some(document) = es.data.document.as_ref() else {
        root.cpu_onion_state.clear_frame();
        return empty_cpu_onion_output();
    };
    let dirty = root.cpu_onion_state.merge_direct_edits(
        document,
        dirty,
        &direct_edits,
        direct_overflow,
        direct_bbox,
    );
    let key = CpuOnionFrameKey {
        track_notes_gen: es.data.track_notes_gen,
        current_track: es.data.current_track,
        mute_fingerprint: crate::profiling::tracy_zone!("ui.cpu_onion.mute_fingerprint", {
            mute_fingerprint_of(&mut muted_ids)
        }),
        palette_idx: lumino_extras::palette::current_palette_idx(),
        geometry,
    };
    root.cpu_onion_state
        .update(key, document, &muted, dirty, dirty_tracks.as_ref())
}

/// 收集相机输入（逻辑像素；横向滚动沿用调用方已吸附物理像素的值）。
fn cpu_onion_camera_input(root: &Host, render_scroll_x: f32) -> CpuOnionCameraInput {
    let es = &root.root.editor.editor_state;
    CpuOnionCameraInput {
        scale_factor: root.render_ctx.viewport.scale_factor(),
        canvas_offset: (es.canvas.offset_x, es.canvas.offset_y),
        canvas_size: (es.canvas.size_x, es.canvas.size_y),
        // canvas 是**整块**（含键盘栏/标尺）：内容区原点必须再内缩这两项，
        // 否则 CPU 音符相对 GPU 网格整体左移 keyboard_width、上移 ruler_height
        keyboard_width: es.view.keyboard_width,
        ruler_height: es.view.ruler_height,
        // 与 GPU 主轨同一数据源：钢琴卷帘的 scroll/zoom（逻辑像素）
        // 横向滚动已吸附物理像素，纵向仍用实时值（本步不做纵向增量）
        scroll: (render_scroll_x, es.view.scroll_y),
        zoom: (es.view.zoom_x, es.view.zoom_y),
        key_count: es.view.visible_key_count,
    }
}

#[cfg(test)]
mod tests;
