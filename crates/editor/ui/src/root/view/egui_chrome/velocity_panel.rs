//! 力度 / CC / Tempo 面板：生产状态 → egui 骨架模型。

mod automation;

use lumino_core::i18n::main_translations;
use lumino_ui_editor::velocity::EditMode;
use lumino_ui_editor::velocity::HIT_RADIUS;
use lumino_ui_editor::velocity::VelocityPanel;
use lumino_ui_editor::velocity::layout::{
    bend_value_to_y, generate_tempo_levels, tempo_bpm_to_y, velocity_to_y,
};
use lumino_ui_egui::velocity_panel::{
    AutomationLaneModel, LineStrength, TOOLBAR_HEIGHT, TempoPointModel, VelocityPanelAction,
    VelocityPanelModel, VelocityPointModel, VelocityView,
};

use crate::Message;
use crate::message::VelocityAction;
use crate::root::Root;
use crate::titlebar::mode_toggle::AppMode;

/// 水平滚动条高度（面板位于其下）。
const H_SCROLLBAR: f32 = 20.0;

impl Root {
    /// 本帧力度面板模型；面板不可见时返回 `None`。
    pub fn velocity_panel_model(&self) -> Option<VelocityPanelModel> {
        let (panel, toolbar, canvas) = velocity_panel_rects(self)?;
        let vp = &self.editor.velocity_panel;
        let view = &self.editor.editor_state.view;
        let mode = vp.edit_mode;
        let is_tempo = mode == EditMode::Tempo;
        let is_velocity = mode == EditMode::Velocity;
        // Conductor 轨道不能用 Pitch Bend：CC 下拉隐藏 Bend 选项（按 id 查表，与处理器口径一致）。
        let is_conductor = self
            .sidebar
            .tracks
            .iter()
            .find(|t| t.id == self.sidebar.selected_track)
            .is_some_and(|t| t.is_conductor);
        let (mode_label, cc_mode, cc_selected, info) =
            velocity_panel_header(self, mode, vp.selected_cc);
        let hlines = velocity_hlines(mode, canvas.height(), vp.tempo_max_bpm);
        let vlines = velocity_vlines(
            view.zoom_x,
            view.scroll_x,
            view.keyboard_width,
            canvas.width(),
            view.ppq as f32,
        );

        let (velocity_editing, velocity_points) =
            build_velocity_points_model(self, is_velocity, canvas);
        let (has_selection, selected_notes) = build_selection_model(self);
        let (tempo_editing, tempo_points) = build_tempo_points_model(self, is_tempo);
        let (eraser_tool, automation_editing, automation) =
            build_automation_model(self, mode, vp.selected_cc);

        let model = VelocityPanelModel {
            panel,
            toolbar,
            canvas,
            mode_label,
            mode_primary: is_tempo || is_velocity,
            cc_mode,
            allow_bend: !is_conductor,
            cc_selected,
            info,
            hlines,
            vlines,
            velocity_editing,
            velocity_points,
            has_selection,
            selected_notes,
            view: VelocityView {
                zoom_x: view.zoom_x,
                scroll_x: view.scroll_x,
                keyboard_width: view.keyboard_width,
                snap_precision: view.snap_precision,
            },
            tempo_editing,
            tempo_mode: is_tempo,
            tempo_points,
            tempo_max_bpm: vp.tempo_max_bpm,
            tempo_line_width: vp.automation_line_thickness,
            eraser_tool,
            automation_editing,
            automation,
            value_zoom: vp.value_zoom,
            value_scroll: vp.value_scroll,
        };
        debug_velocity_points(&model);
        debug_tempo_points(&model);
        debug_automation(&model);
        Some(model)
    }

    /// egui 力度面板动作 → 生产消息。
    pub fn velocity_panel_message(&self, action: VelocityPanelAction) -> Message {
        match action {
            VelocityPanelAction::ToggleMode => Message::Velocity(VelocityAction::ToggleMode),
            VelocityPanelAction::CcSelected(cc) => {
                Message::Velocity(VelocityAction::CcOptionSelected(cc))
            }
            VelocityPanelAction::VelocityDragStart(index, velocity) => {
                Message::Velocity(VelocityAction::DragStart(index, velocity))
            }
            VelocityPanelAction::VelocityDragMove(index, velocity) => {
                Message::Velocity(VelocityAction::DragMove(index, velocity))
            }
            VelocityPanelAction::VelocityDragEnd => Message::Velocity(VelocityAction::DragEnd),
            VelocityPanelAction::VelocityCurveStart => {
                Message::Velocity(VelocityAction::CurveStart)
            }
            VelocityPanelAction::VelocityCurvePaint(updates) => {
                Message::Velocity(VelocityAction::CurvePaint(updates))
            }
            VelocityPanelAction::VelocityCurveEnd => Message::Velocity(VelocityAction::CurveEnd),
            VelocityPanelAction::TempoDragStart(index) => {
                Message::Velocity(VelocityAction::TempoDragStart(index))
            }
            VelocityPanelAction::TempoDragMove(index, bpm) => {
                Message::Velocity(VelocityAction::TempoDragMove(index, bpm))
            }
            VelocityPanelAction::TempoDragEnd => Message::Velocity(VelocityAction::TempoDragEnd),
            VelocityPanelAction::TempoAdd(tick, bpm) => {
                Message::Velocity(VelocityAction::TempoAdd(tick, bpm))
            }
            VelocityPanelAction::TempoDelete(index) => {
                Message::Velocity(VelocityAction::TempoDelete(index))
            }
            VelocityPanelAction::AutomationMove {
                track_idx,
                lane_idx,
                old_tick,
                old_value,
                new_tick,
                new_value,
                first,
            } => {
                let edit = lumino_note_core::AutomationEdit::Move {
                    track_idx,
                    lane_idx,
                    old_tick,
                    old_value,
                    new_tick,
                    new_value,
                };
                if first {
                    Message::Velocity(VelocityAction::AutomationEdit(edit))
                } else {
                    Message::Velocity(VelocityAction::AutomationBatch(vec![edit]))
                }
            }
            VelocityPanelAction::AutomationAdd {
                track_idx,
                controller,
                tick,
                value,
            } => {
                let target = match controller {
                    Some(controller) => lumino_note_core::AutomationTarget::CC { controller },
                    None => lumino_note_core::AutomationTarget::PitchBend,
                };
                Message::Velocity(VelocityAction::AutomationEdit(
                    lumino_note_core::AutomationEdit::Add {
                        track_idx,
                        target,
                        channel: 0,
                        tick,
                        value,
                        shape: lumino_note_core::SegmentShape::default(),
                    },
                ))
            }
            VelocityPanelAction::AutomationDelete {
                track_idx,
                lane_idx,
                tick,
            } => Message::Velocity(VelocityAction::AutomationEdit(
                lumino_note_core::AutomationEdit::Delete {
                    track_idx,
                    lane_idx,
                    tick,
                },
            )),
            VelocityPanelAction::Wheel { delta_x, delta_y } => {
                Message::Velocity(VelocityAction::WheelScrolled { delta_x, delta_y })
            }
            VelocityPanelAction::Resize(height) => Message::VelocityPanelResize(height),
        }
    }
}

/// 水平网格线：按编辑模式取 Tempo / Bend / 力度刻度。
fn velocity_hlines(mode: EditMode, h: f32, tempo_max_bpm: f64) -> Vec<(f32, String)> {
    if mode == EditMode::Tempo {
        generate_tempo_levels(tempo_max_bpm)
            .into_iter()
            .map(|bpm| (tempo_bpm_to_y(bpm, tempo_max_bpm, h), format!("{bpm:.0}")))
            .collect()
    } else if mode == EditMode::Bend {
        [
            (-8192.0, "-8k"),
            (-4096.0, "-4k"),
            (0.0, "0"),
            (4096.0, "+4k"),
            (8191.0, "+8k"),
        ]
        .into_iter()
        .map(|(v, label)| (bend_value_to_y(v as i16, h), label.to_owned()))
        .collect()
    } else {
        [0u8, 32, 64, 96, 127]
            .into_iter()
            .map(|v| (velocity_to_y(v, h), v.to_string()))
            .collect()
    }
}

/// 垂直网格线：小节/拍/半拍按可见时间窗生成，都做边界裁剪。
fn velocity_vlines(
    zoom_x: f32,
    scroll_x: f32,
    keyboard_width: f32,
    canvas_width: f32,
    ppq: f32,
) -> Vec<(f32, LineStrength)> {
    let tpm = ppq * 4.0;
    let vis_start = scroll_x / zoom_x;
    let vis_end = (scroll_x + canvas_width - keyboard_width) / zoom_x;
    let mut vlines = Vec::new();
    if zoom_x > 0.0 && vis_end > vis_start {
        let mut push = |tick: f32, strength| {
            let x = tick * zoom_x - scroll_x + keyboard_width;
            if x >= 0.0 && x <= canvas_width {
                vlines.push((x, strength));
            }
        };
        let m0 = (vis_start / tpm).floor() as u32;
        let m1 = (vis_end / tpm).ceil() as u32;
        for m in m0..=m1.min(m0 + 4096) {
            push(m as f32 * tpm, LineStrength::Measure);
        }
        let b0 = (vis_start / ppq).floor() as u32;
        let b1 = (vis_end / ppq).ceil() as u32;
        for b in b0..=b1.min(b0 + 16384) {
            let tick = b as f32 * ppq;
            if (tick % tpm).abs() > f32::EPSILON {
                push(tick, LineStrength::Beat);
            }
        }
        if zoom_x > 0.05 {
            let hb = ppq / 2.0;
            let h0 = (vis_start / hb).floor() as u32;
            let h1 = (vis_end / hb).ceil() as u32;
            for i in h0..=h1.min(h0 + 32768) {
                let tick = i as f32 * hb;
                if (tick % tpm).abs() > f32::EPSILON && (tick % ppq).abs() > f32::EPSILON {
                    push(tick, LineStrength::HalfBeat);
                }
            }
        }
    }
    vlines
}

/// 调试开关开启时打印力度点的屏幕坐标。
fn debug_velocity_points(model: &VelocityPanelModel) {
    if model.velocity_editing
        && std::env::var_os("LUMINO_EGUI_DEBUG_RECTS").is_some_and(|v| v != "0")
    {
        let screen: Vec<(f32, f32)> = model
            .velocity_points
            .iter()
            .map(|p| {
                (
                    model.canvas.left() + p.tick * model.view.zoom_x - model.view.scroll_x
                        + model.view.keyboard_width,
                    model.canvas.top() + velocity_to_y(p.velocity, model.canvas.height()),
                )
            })
            .collect();
        tracing::info!(?screen, mode = %model.mode_label, "DEBUG velocity points");
    }
}

/// 调试开关开启时打印 Tempo 控制点的屏幕坐标。
fn debug_tempo_points(model: &VelocityPanelModel) {
    if model.tempo_editing && std::env::var_os("LUMINO_EGUI_DEBUG_RECTS").is_some_and(|v| v != "0")
    {
        let screen: Vec<(f32, f32)> = model
            .tempo_points
            .iter()
            .map(|p| {
                (
                    model.canvas.left() + p.tick * model.view.zoom_x - model.view.scroll_x
                        + model.view.keyboard_width,
                    model.canvas.top()
                        + tempo_bpm_to_y(p.bpm, model.tempo_max_bpm, model.canvas.height()),
                )
            })
            .collect();
        tracing::info!(?screen, "DEBUG tempo points");
    }
}

/// 调试开关开启时打印自动化锚点（含 lane 索引与通道）。
fn debug_automation(model: &VelocityPanelModel) {
    if model.automation_editing
        && std::env::var_os("LUMINO_EGUI_DEBUG_RECTS").is_some_and(|v| v != "0")
    {
        let anchors: Vec<(f32, f32)> = model
            .automation
            .as_ref()
            .map(|lane| {
                lane.anchors
                    .iter()
                    .map(|a| {
                        (
                            model.canvas.left() + a.tick as f32 * model.view.zoom_x
                                - model.view.scroll_x
                                + model.view.keyboard_width,
                            model.canvas.top()
                                + (model.canvas.height()
                                    - (a.value as f32 / lane.max_value) * model.canvas.height()),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        tracing::info!(
            ?anchors,
            lane_idx = ?model.automation.as_ref().and_then(|l| l.lane_idx),
            controller = ?model.automation.as_ref().and_then(|l| l.controller),
            canvas = ?model.canvas,
            "DEBUG automation"
        );
    }
}

/// 面板/工具栏/数据区几何；不可见或尺寸不足时沿用原有两道提前返回。
fn velocity_panel_rects(root: &Root) -> Option<(egui::Rect, egui::Rect, egui::Rect)> {
    let sidebar = &root.sidebar;
    if !sidebar.automation_panel_visible
        || !sidebar.piano_roll_visible
        || sidebar.is_arrangement_route()
        || sidebar.audio_export_visible
        || sidebar.video_export_visible
        || root.state.current_mode == AppMode::Waterfall
        || root.is_renderer_entry_active()
    {
        return None;
    }
    let canvas = &root.editor.editor_state.canvas;
    let panel = egui::Rect::from_min_size(
        egui::pos2(
            canvas.offset_x,
            canvas.offset_y + canvas.size_y + H_SCROLLBAR,
        ),
        egui::vec2(canvas.size_x, root.visual.velocity_panel_height),
    );
    if panel.width() <= 0.0 || panel.height() <= TOOLBAR_HEIGHT + 1.0 {
        return None;
    }
    let toolbar = egui::Rect::from_min_size(
        panel.min,
        egui::vec2(panel.width(), TOOLBAR_HEIGHT.min(panel.height())),
    );
    let canvas_rect =
        egui::Rect::from_min_max(egui::pos2(panel.left(), toolbar.bottom()), panel.max);
    Some((panel, toolbar, canvas_rect))
}

/// 工具栏文案：模式标签、CC 下拉项与右侧信息（按原分支序查表）。
fn velocity_panel_header(
    root: &Root,
    mode: EditMode,
    selected_cc: u8,
) -> (String, bool, String, String) {
    let translations = main_translations(root.settings.display.language);
    let is_tempo = mode == EditMode::Tempo;
    let is_velocity = mode == EditMode::Velocity;
    let mode_label = if is_tempo {
        translations.velocity_panel_tempo.to_owned()
    } else if is_velocity {
        translations.velocity_panel_velocity.to_owned()
    } else if mode == EditMode::Bend {
        "Bend".to_owned()
    } else {
        "CC".to_owned()
    };
    let cc_mode = mode.is_cc();
    let cc_selected = if mode == EditMode::Bend {
        lumino_note_core::BendDisplay.to_string()
    } else {
        lumino_note_core::CcDisplay(selected_cc).to_string()
    };
    let info = if is_tempo {
        translations.velocity_panel_tempo_info.to_owned()
    } else if is_velocity {
        translations.velocity_panel_velocity_info.to_owned()
    } else if mode == EditMode::Bend {
        "Bend: -8192..8191".to_owned()
    } else {
        lumino_note_core::CcDisplay(selected_cc).to_string()
    };
    (mode_label, cc_mode, cc_selected, info)
}

/// 力度模式 + 曲线工具 → egui 接管力度编辑，并给出可见力度点快照。
fn build_velocity_points_model(
    root: &Root,
    is_velocity: bool,
    canvas: egui::Rect,
) -> (bool, Vec<VelocityPointModel>) {
    let velocity_editing =
        is_velocity && root.editor.editor_state.current_tool() == lumino_message::Tool::Curve;
    let velocity_points = if velocity_editing {
        let view = &root.editor.editor_state.view;
        // tick→x 映射取自 ui-egui 的 draw.rs / input.rs：
        //   x_local = tick * zoom_x - scroll_x + keyboard_width（相对 canvas 左边缘）
        // 反解 x_local ∈ [0, canvas.width()] 得可见 tick 闭区间。
        let visible_ticks = if view.zoom_x <= 0.0
            || !view.zoom_x.is_finite()
            || canvas.width() <= 0.0
            || canvas.height() <= 0.0
        {
            None
        } else {
            let min_tick = (view.scroll_x - view.keyboard_width) / view.zoom_x;
            let max_tick = (view.scroll_x - view.keyboard_width + canvas.width()) / view.zoom_x;
            if !min_tick.is_finite() || !max_tick.is_finite() {
                None
            } else {
                // 两侧各留余量，避免边缘点被裁掉后曲线断裂：
                // 余量 = max(命中半径 HIT_RADIUS 换算的 tick 数, 2.0 tick)。
                // 用命中半径而非点位半径：画布外但仍在命中范围内的点必须保留，
                // 否则「画布边缘内 10px 可点中」的交互会与改动前不一致。
                let margin = (HIT_RADIUS / view.zoom_x).max(2.0);
                Some((min_tick - margin, max_tick + margin))
            }
        };
        VelocityPanel::build_velocity_points(
            root.editor.editor_state.data.current_track_notes(),
            visible_ticks,
        )
        .into_iter()
        .map(|point| VelocityPointModel {
            note_index: point.note_index,
            tick: point.tick,
            velocity: point.velocity,
        })
        .collect()
    } else {
        Vec::new()
    };
    (velocity_editing, velocity_points)
}

/// 选中集快照：曲线绘制只影响选中音符。
fn build_selection_model(root: &Root) -> (bool, Vec<usize>) {
    let has_selection = root.editor.has_selection();
    let selected_notes = if has_selection {
        root.editor
            .editor_state
            .interaction
            .selected_notes
            .iter()
            .collect()
    } else {
        Vec::new()
    };
    (has_selection, selected_notes)
}

/// Tempo 编辑态（曲线 / 橡皮）与 Tempo 控制点快照。
fn build_tempo_points_model(root: &Root, is_tempo: bool) -> (bool, Vec<TempoPointModel>) {
    let tempo_editing = is_tempo
        && matches!(
            root.editor.editor_state.current_tool(),
            lumino_message::Tool::Curve
                | lumino_message::Tool::Eraser
                | lumino_message::Tool::DrawEraser
        );
    let tempo_points = if is_tempo {
        VelocityPanel::build_tempo_points(&root.editor)
            .into_iter()
            .map(|point| TempoPointModel {
                tick: point.tick,
                bpm: point.bpm,
            })
            .collect()
    } else {
        Vec::new()
    };
    (tempo_editing, tempo_points)
}

/// 橡皮/曲线工具态与自动化 lane 快照（仅 Bend / CC 模式构建）。
fn build_automation_model(
    root: &Root,
    mode: EditMode,
    selected_cc: u8,
) -> (bool, bool, Option<AutomationLaneModel>) {
    let eraser_tool = matches!(
        root.editor.editor_state.current_tool(),
        lumino_message::Tool::Eraser | lumino_message::Tool::DrawEraser
    );
    let curve_tool = root.editor.editor_state.current_tool() == lumino_message::Tool::Curve;
    let automation_editing =
        (mode == EditMode::Bend || mode.is_cc()) && (curve_tool || eraser_tool);
    let automation = if mode == EditMode::Bend || mode.is_cc() {
        automation::lane_model(
            &root.editor.editor_state.data,
            mode == EditMode::Bend,
            selected_cc,
        )
    } else {
        None
    };
    (eraser_tool, automation_editing, automation)
}
