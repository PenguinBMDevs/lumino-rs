//! 画布几何同步：egui 布局 → 编辑器 / 走带画布矩形。
//!
//! 上一代 `Grid` program 曾在 `update()` 里发 `CanvasBoundsChanged`；egui 独占
//! 整窗后 上一代 不再布局，改由本模块用与 egui 外壳完全同源的 insets 计算。
//! 几何只在变化时写回，避免无谓的状态变更与重绘。

use lumino_ui_egui::chrome::ChromeModel;
use lumino_ui_egui::layout;

use crate::host::Host;
use crate::message::{Message, Point2, Size2};

/// 浮点比较容差（亚像素差异不值得触发一次全量重算）。
const EPSILON: f32 = 0.01;

impl Host {
    /// 用本帧 egui 布局刷新编辑器画布几何。
    ///
    /// 纵向卷帘（布局不同，尚未迁移）与走带之外的特殊视图保持原样：返回
    /// `None` 时不写回，几何沿用上一帧 / 上一代 旧值。
    pub(crate) fn sync_canvas_bounds(&mut self, _model: &ChromeModel, window_area: egui::Rect) {
        let Some((offset, size)) = self.canvas_geometry(window_area) else {
            return;
        };

        let canvas = &self.root.editor.editor_state.canvas;
        let changed = (canvas.offset_x - offset.0).abs() > EPSILON
            || (canvas.offset_y - offset.1).abs() > EPSILON
            || (canvas.size_x - size.0).abs() > EPSILON
            || (canvas.size_y - size.1).abs() > EPSILON;
        if !changed {
            return;
        }

        self.process_message(Message::CanvasBoundsChanged {
            offset: Point2::new(offset.0, offset.1),
            size: Size2::new(size.0, size.1),
        });
    }

    /// 本帧画布 `(offset, size)`；无法确定时返回 `None`。
    ///
    /// `size` 已扣掉左/右侧栏（含图标列与展开面板）和滚动条，是画布可见
    /// 宽度的唯一权威：`Root::canvas_overlay_clip` 等覆盖层裁剪必须以此为准，
    /// 不得再按侧栏宽度二次扣减（否则右侧覆盖层会被裁窄一个侧栏宽度）。
    fn canvas_geometry(&self, window_area: egui::Rect) -> Option<((f32, f32), (f32, f32))> {
        if self.root.is_arrangement_mode() {
            let geometry = crate::host::render::arrangement_geometry::arrangement_canvas_geometry(
                window_area.width(),
                window_area.height(),
                self.root.sidebar.width() as f32,
                self.root.toolbar.height(),
                if cfg!(target_os = "macos") { 0.0 } else { 30.0 },
            );
            return Some((
                (geometry.offset.x, geometry.offset.y),
                (geometry.size.x, geometry.size.y),
            ));
        }

        // insets 与 `Root::egui_piano_roll_model` 完全同源（见 `egui_chrome.rs`）。
        let sidebar = &self.root.sidebar;
        let left = 48.0
            + if sidebar.panel_visible {
                sidebar.panel_width
            } else {
                0.0
            };
        let right = if self.root.right_sidebar_visible() {
            48.0 + if self.root.right_sidebar.panel_visible {
                self.root.right_sidebar.panel_width
            } else {
                0.0
            }
        } else {
            0.0
        };
        let top = (if cfg!(target_os = "macos") && self.root.settings.synth.use_native_titlebar {
            0.0
        } else {
            layout::TITLEBAR_H
        }) + self.root.toolbar.height;
        let bottom = layout::STATUSBAR_H
            + if sidebar.automation_panel_visible {
                self.root.visual.velocity_panel_height
            } else {
                0.0
            };

        // 卷帘区（横向 / 纵向同布局）在两条滚动条内侧：与 上一代
        // `column![row![canvas, vscroll], hscroll]` 一致，两条 20px 都要扣掉。
        let width = (window_area.width() - left - right - layout::SCROLLBAR).max(1.0);
        let height = (window_area.height() - top - bottom - layout::SCROLLBAR).max(1.0);
        Some(((left, top), (width, height)))
    }

    /// 本帧画布命中模型：画布矩形 + 该处应有的光标。
    ///
    /// 矩形取 `editor_state.canvas`（与 `refresh_canvas_cursor` 的判定同源），
    /// 因此可能与本帧刚同步的几何差一帧——只影响 hover 判定，不影响命中语义。
    /// 画布不可见、尺寸为零或指针被 egui 占用时返回 `None`。
    pub(crate) fn canvas_hit_model(&self) -> Option<lumino_ui_egui::chrome::CanvasHitModel> {
        let cursor = self.canvas_cursor?;
        if !self.root.editor_canvas_visible() || self.egui_owns_pointer() {
            return None;
        }
        let canvas = &self.root.editor.editor_state.canvas;
        if canvas.size_x <= 0.0 || canvas.size_y <= 0.0 {
            return None;
        }
        Some(lumino_ui_egui::chrome::CanvasHitModel {
            rect: egui::Rect::from_min_size(
                egui::pos2(canvas.offset_x, canvas.offset_y),
                egui::vec2(canvas.size_x, canvas.size_y),
            ),
            cursor,
        })
    }
}
