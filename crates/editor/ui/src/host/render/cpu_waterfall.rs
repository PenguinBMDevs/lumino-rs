//! CPU 瀑布流播放器接入 Host 渲染链路。
//!
//! 仅 `onion_skin_backend == Cpu` 时走本模块（GPU 路径保持 `waterfall_keyboard.rs`
//! 原样）：
//! - 全屏播放器（`AppMode::Waterfall`）：滚动 = `waterfall_player_scroll_x(playback)`；
//! - 渲染器入口剪辑预览：锚点 = `clip_preview_tick()`（出带清空视图）；
//! - 右侧栏钢琴瀑布流预览：随卷帘 `scroll_x` / `zoom_x`，尺寸按面板宽高；
//! - CPU 渲染器产出透明底 RGBA8，经持久 `Rgba8Unorm` 纹理上传后写入既有
//!   `waterfall_player.view` / `right_sidebar.piano_waterfall.waterfall_view`。
//!
//! 大文档索引与 LOD 金字塔在 `lumino-cpu-onion::spawn_background_job` 后台构建
//! （`ui` 内不新增线程站点，满足 `boundary_guard`）；在飞期间保持上一帧并请求重绘。

mod state;

use lumino_cpu_onion::waterfall::WaterfallParams;

use crate::host::Host;
use crate::right_sidebar::core::RESIZE_HANDLE_WIDTH;
use crate::right_sidebar::piano_waterfall::keyboard_renderer::{
    KEY_HEIGHT_RATIO, MAX_KEY_HEIGHT, MIN_KEY_HEIGHT,
};
use crate::titlebar::mode_toggle::AppMode;

pub(crate) use state::CpuWaterfallState;
use state::{WaterfallRequest, WaterfallTarget};

impl Host {
    /// CPU 后端下的瀑布流入口统一调度（由 `ensure_piano_waterfall_keyboard` 分派）。
    pub(crate) fn update_cpu_waterfall(&mut self) {
        crate::profiling::tracy_span!("ui.cpu_waterfall.update");
        let request = crate::profiling::tracy_zone!("ui.cpu_waterfall.collect_request", {
            self.collect_cpu_waterfall_request()
        });
        let Some(request) = request else {
            self.clear_cpu_waterfall_views();
            return;
        };
        let device = self.render_ctx.device.clone();
        let queue = self.render_ctx.queue.clone();
        let epoch = self.render_ctx.epoch;
        let outcome = {
            let Some(document) = self.root.editor.editor_state.data.document.as_ref() else {
                self.clear_cpu_waterfall_views();
                return;
            };
            self.cpu_waterfall_state
                .update(&device, &queue, epoch, document, &request)
        };
        crate::profiling::tracy_zone!("ui.cpu_waterfall.apply_view", {
            self.apply_cpu_waterfall_outcome(&request, outcome.view, epoch);
        });
        if outcome.pending {
            self.window_ctx.window.request_redraw();
        }
    }

    /// 切后端 / 清退时释放 CPU 瀑布流状态与两条纹理视图。
    pub(crate) fn deactivate_cpu_waterfall(&mut self) {
        self.cpu_waterfall_state.deactivate();
        self.clear_cpu_waterfall_views();
    }

    /// 清空全屏/预览共用的瀑布流视图缓存（CPU 路径退出或入口切换时调用）。
    fn clear_cpu_waterfall_views(&mut self) {
        let player = &mut self.root.waterfall_player;
        player.view = None;
        player.cached_signature = None;
        player.cached_epoch = None;
        let sidebar = &mut self.root.right_sidebar.piano_waterfall;
        sidebar.waterfall_view = None;
        sidebar.cached_signature = None;
        sidebar.cached_epoch = None;
    }

    fn apply_cpu_waterfall_outcome(
        &mut self,
        request: &WaterfallRequest,
        view: Option<std::sync::Arc<wgpu::TextureView>>,
        epoch: lumino_gfx::GpuEpoch,
    ) {
        match request.target {
            WaterfallTarget::Fullscreen | WaterfallTarget::EntryPreview => {
                let player = &mut self.root.waterfall_player;
                player.view = view;
                player.cached_signature = None;
                player.cached_epoch = Some(epoch);
                let sidebar = &mut self.root.right_sidebar.piano_waterfall;
                sidebar.waterfall_view = None;
                sidebar.cached_signature = None;
                sidebar.cached_epoch = None;
            }
            WaterfallTarget::SidebarPreview => {
                let sidebar = &mut self.root.right_sidebar.piano_waterfall;
                sidebar.waterfall_view = view;
                sidebar.cached_signature = None;
                sidebar.cached_epoch = Some(epoch);
                let player = &mut self.root.waterfall_player;
                player.view = None;
                player.cached_signature = None;
                player.cached_epoch = None;
            }
        }
    }

    /// 采集本帧 CPU 瀑布流目标与参数；无目标/无文档/剪辑预览出带时返回 `None`。
    fn collect_cpu_waterfall_request(&mut self) -> Option<WaterfallRequest> {
        let es = &self.root.editor.editor_state;
        es.data.document.as_ref()?;
        let zoom_x = es.view.zoom_x;
        let key_count = if self.root.settings.display.enable_256key {
            256
        } else {
            128
        };
        let current_track = es.data.current_track;
        let palette_idx = lumino_extras::palette::current_palette_idx();
        let document_gen = es.data.track_notes_gen;

        let (target, width, height, scroll_x) = if self.root.state.current_mode
            == AppMode::Waterfall
        {
            let size = *self.root.waterfall_player.size.borrow();
            let (width, height) = size.unwrap_or((1280, 720));
            let scroll_x = self
                .root
                .editor
                .waterfall_player_scroll_x(self.root.editor.playback_position);
            (WaterfallTarget::Fullscreen, width, height, scroll_x)
        } else if self.root.is_renderer_entry_active() {
            let anchor_tick = self.root.clip_preview_tick()?;
            let size = *self.root.waterfall_player.size.borrow();
            let (width, height) = size.unwrap_or((1920, 1080));
            let scroll_x = anchor_tick as f32 * zoom_x;
            (WaterfallTarget::EntryPreview, width, height, scroll_x)
        } else if self.sidebar_waterfall_active() {
            let width = (self.root.right_sidebar.panel_width - RESIZE_HANDLE_WIDTH).max(1.0) as u32;
            let panel_height = self.render_ctx.viewport.logical_size().height.max(1.0);
            let kb_h = (width as f32 * KEY_HEIGHT_RATIO).clamp(MIN_KEY_HEIGHT, MAX_KEY_HEIGHT);
            let height = panel_height.max(kb_h + 1.0) as u32;
            (
                WaterfallTarget::SidebarPreview,
                width,
                height,
                es.view.scroll_x,
            )
        } else {
            return None;
        };

        let mut params =
            WaterfallParams::new(width, height, key_count, zoom_x, scroll_x, current_track);
        params.palette_idx = palette_idx;
        params.document_gen = document_gen;
        Some(WaterfallRequest { target, params })
    }

    fn sidebar_waterfall_active(&self) -> bool {
        let sidebar = &self.root.right_sidebar;
        sidebar.panel_visible
            && sidebar.active_panel == crate::right_sidebar::RightSidebarPanel::PianoWaterfall
            && self.root.right_sidebar_visible()
    }
}
