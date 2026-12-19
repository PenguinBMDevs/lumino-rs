//! CC 柱状条实例构建 — build_cc_bar_instances

use crate::host::Host;
use lumino_gfx::{CcBarColors, CcBarData, CcBarViewParams};

/// 收集当前模式的数据点：力度点 / CC 点 / 弯音点（三者中至多一个非空）。
fn collect_cc_bar_points(
    editor: &crate::editor::Editor,
    is_bend: bool,
    is_velocity: bool,
    cc_number: u8,
) -> (
    Vec<crate::editor::velocity::VelocityPoint>,
    Vec<crate::editor::velocity::CcPoint>,
    Vec<crate::editor::velocity::BendPoint>,
) {
    // Velocity 模式从 notes 获取力度点
    // 2026-08 单一权威源：从 document 读取（track_notes 缓存已删除）
    let velocity_points = if is_velocity {
        crate::editor::velocity::VelocityPanel::build_velocity_points(
            editor.editor_state.data.current_track_notes(),
            // gfx 离屏力度曲线需要全集：按可见窗口裁剪会让窗口外曲线断裂。
            None,
        )
    } else {
        Vec::new()
    };

    // CC/Bend 模式从 automation_lanes 获取控制点
    let (cc_points, bend_points) = if is_bend {
        let bend_pts = crate::editor::velocity::VelocityPanel::build_bend_points(editor);
        (Vec::new(), bend_pts)
    } else if !is_velocity {
        let cc_pts = crate::editor::velocity::VelocityPanel::build_cc_points(editor, cc_number);
        (cc_pts, Vec::new())
    } else {
        (Vec::new(), Vec::new())
    };

    (velocity_points, cc_points, bend_points)
}

/// 当前模式对应的自动化车道（Bend → PitchBend，CC → 对应控制器，Velocity/Tempo 无车道）。
fn cc_bar_automation_lane(
    editor: &crate::editor::Editor,
    is_bend: bool,
    is_velocity: bool,
    cc_number: u8,
) -> Option<&lumino_note_core::AutomationLane> {
    let track_idx = editor.editor_state.data.current_track as u16;
    if is_bend {
        editor
            .editor_state
            .data
            .find_automation_lane(track_idx, &lumino_note_core::AutomationTarget::PitchBend)
            .and_then(|idx| {
                editor
                    .editor_state
                    .data
                    .automation_lanes
                    .get(idx)
                    .map(|a| &**a)
            })
    } else if !is_velocity {
        editor
            .editor_state
            .data
            .find_automation_lane(
                track_idx,
                &lumino_note_core::AutomationTarget::CC {
                    controller: cc_number,
                },
            )
            .and_then(|idx| {
                editor
                    .editor_state
                    .data
                    .automation_lanes
                    .get(idx)
                    .map(|a| &**a)
            })
    } else {
        None
    }
}

impl Host {
    /// 构建 CC 柱状条实例（背景/网格/中心线）
    pub(crate) fn build_cc_bar_instances(&self) -> Vec<lumino_gfx::CcBarInstance> {
        use crate::editor::grid::theme::ThemeExt;
        use crate::editor::velocity::EditMode;

        let editor = &self.root.editor;
        let panel = &editor.velocity_panel;

        // 根据编辑模式获取数据点和模式参数
        let (is_bend, is_velocity, cc_number) = match panel.edit_mode {
            EditMode::Bend => (true, false, 0u8),
            EditMode::Cc(n) => (false, false, n),
            EditMode::Velocity => (false, true, 0u8),
            EditMode::Tempo => (false, false, 0u8),
        };

        let (velocity_points, cc_points, bend_points) =
            collect_cc_bar_points(editor, is_bend, is_velocity, cc_number);
        let automation_lane = cc_bar_automation_lane(editor, is_bend, is_velocity, cc_number);

        let view = &editor.editor_state.view;
        let canvas = &editor.editor_state.canvas;
        let theme = self.root.theme();
        let panel_height = self.root.visual.velocity_panel_height;

        // 颜色（gfx 离屏目标是 sRGB：交给 uniform 的分量必须是线性值，
        // 否则力度/CC 面板底色会比卷帘网格亮一截——与 GridColors::from_theme 同口径）
        let note_color = theme.extended_palette().primary.weak.color.into_linear();
        let bar_color = [note_color[0], note_color[1], note_color[2], 0.30];

        let bg = theme.extended_palette().background.base.color.into_linear();
        let bg_color = [bg[0], bg[1], bg[2], 1.0];

        let handle = theme
            .extended_palette()
            .background
            .strong
            .color
            .into_linear();
        let handle_color = [handle[0], handle[1], handle[2], 0.25];

        let text_c = theme.text_color().into_linear();
        let grab_alpha = if theme.is_light() { 0.40 } else { 0.35 };
        let grab_color = [text_c[0], text_c[1], text_c[2], grab_alpha];

        let cc_view_params = CcBarViewParams {
            panel_height,
            keyboard_width: view.keyboard_width,
            scroll_x: view.scroll_x,
            zoom_x: view.zoom_x,
            canvas_offset_x: canvas.offset_x,
            canvas_offset_y: canvas.offset_y,
            canvas_size_x: canvas.size_x,
            canvas_size_y: canvas.size_y,
            value_zoom: panel.value_zoom,
            value_scroll: panel.value_scroll,
            line_thickness: panel.automation_line_thickness,
        };
        let cc_colors = CcBarColors {
            bar_color,
            bg_color,
            handle_color,
            grab_color,
        };
        let cc_data = CcBarData {
            velocity_points: &velocity_points,
            cc_points: &cc_points,
            bend_points: &bend_points,
            automation_lane,
            velocity_curve_style: self.root.settings.display.velocity_curve_style,
        };

        lumino_gfx::build_cc_bar_instances(&panel.edit_mode, &cc_view_params, &cc_data, &cc_colors)
    }
}
