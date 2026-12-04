//! 形状抽屉库/变换/插入动作（DRAW-033B2）

use crate::host::{DialogResult, ShapeInsertOptions};
use crate::message::ShapeDrawerAction;
use crate::root::Root;
use crate::state::root_state::ShapeDrawerState;
use lumino_core::shape::{ShapeDrawing, ShapeLibrary, delete_drawing, save_drawing};
use lumino_core::{tr, trf};

impl Root {
    /// 处理形状抽屉动作；文件 I/O 与插入请求在此收口，Canvas 只做画板。
    pub(crate) fn handle_shape_drawer_action(&mut self, action: ShapeDrawerAction) {
        // DRAW-032：区域色号上限由主窗口注入（抽屉是独立窗口，自己那份 editor_state 不参与生成）
        let max_colour = self.state.shape_drawer.max_colour;
        self.state
            .shape_drawer
            .doc
            .borrow_mut()
            .set_max_colour(max_colour);
        let state = &mut self.state.shape_drawer;
        match action {
            ShapeDrawerAction::SetName(name) => {
                state.name_input = name;
            }
            ShapeDrawerAction::Select(id) => select_drawing(state, &id),
            ShapeDrawerAction::New => reset_drawing_document(state),
            ShapeDrawerAction::Save | ShapeDrawerAction::Rename => save_current(state),
            ShapeDrawerAction::Delete => delete_current(state),
            ShapeDrawerAction::Copy => copy_selection(state),
            ShapeDrawerAction::Paste => paste_clipboard(state),
            ShapeDrawerAction::FlipHorizontal => flip_drawing_horizontal(state),
            ShapeDrawerAction::FlipVertical => flip_drawing_vertical(state),
            ShapeDrawerAction::Rotate90 => rotate_drawing90(state),
            ShapeDrawerAction::Insert => {
                prepare_insert_drawing(state, &mut self.state.dialog_result);
            }
            ShapeDrawerAction::PanelDragStart => {
                state.panel_dragging = true;
            }
            ShapeDrawerAction::PanelDragEnd => {
                state.panel_dragging = false;
            }
            ShapeDrawerAction::SetPanelWidth(width) => set_panel_width(state, width),
            ShapeDrawerAction::ToggleAreaMode => toggle_area_mode(state),
            ShapeDrawerAction::SetAreaColour(colour) => apply_area_colour(state, colour),
            ShapeDrawerAction::ClearAreas => clear_drawing_areas(state),
            ShapeDrawerAction::CycleFill => {
                let fill = state.doc.borrow_mut().cycle_fill();
                state.status = Some(trf!("填充：{fill}", fill = format!("{fill:?}")));
            }
            ShapeDrawerAction::CycleAlign => {
                let align = state.doc.borrow_mut().cycle_align();
                state.status = Some(trf!("落位：{align}", align = format!("{align:?}")));
            }
            ShapeDrawerAction::CycleEnds => {
                let ends = state.doc.borrow_mut().cycle_ends();
                state.status = Some(trf!("末端：{ends}", ends = format!("{ends:?}")));
            }
            ShapeDrawerAction::ToggleUnion => {
                let on = state.doc.borrow_mut().toggle_union();
                state.status = Some(trf!("重叠填充：{state}", state = switch_label(on)));
            }
            ShapeDrawerAction::ToggleApart => {
                let on = state.doc.borrow_mut().toggle_apart();
                state.status = Some(trf!("描边独立通道：{state}", state = switch_label(on)));
            }
            ShapeDrawerAction::ToggleBorders => {
                let on = state.doc.borrow_mut().toggle_borders();
                state.status = Some(trf!("交界描边：{state}", state = switch_label(on)));
            }
            ShapeDrawerAction::SetGateBeats(beats) => apply_gate_beats(state, beats),
            ShapeDrawerAction::SetInsertBeats(text) => state.insert_beats_text = text,
            ShapeDrawerAction::SetInsertKeys(text) => state.insert_keys_text = text,
            ShapeDrawerAction::ToggleInsertFit => {
                state.insert_fit_contain = !state.insert_fit_contain;
            }
            ShapeDrawerAction::SetScalePercent(text) => state.scale_percent_text = text,
            ShapeDrawerAction::ApplyScale => apply_scale(state),
            ShapeDrawerAction::ToggleAnchorBend => toggle_anchor_bend(state),
        }
    }
}

/// 开关状态文案（开 / 关）。
fn switch_label(on: bool) -> &'static str {
    if on { tr!("开") } else { tr!("关") }
}

/// 新建空画板：清空文档、选中与状态栏
fn reset_drawing_document(state: &mut ShapeDrawerState) {
    *state.doc.borrow_mut() = Default::default();
    state.selected = None;
    state.name_input = "New Shape".to_string();
    state.status = None;
}

/// 复制当前图形 stroke 到抽屉剪贴板
fn copy_selection(state: &mut ShapeDrawerState) {
    state.clipboard = state.doc.borrow().strokes.clone();
    state.status = Some(trf!(
        "已复制 {count} 条 stroke",
        count = state.clipboard.len()
    ));
}

/// 粘贴抽屉剪贴板
fn paste_clipboard(state: &mut ShapeDrawerState) {
    let clipboard = state.clipboard.clone();
    if state.doc.borrow_mut().paste_strokes(&clipboard) {
        state.status = Some(tr!("已粘贴").to_string());
    } else {
        state.status = Some(tr!("剪贴板为空").to_string());
    }
}

/// 水平翻转当前图形
fn flip_drawing_horizontal(state: &mut ShapeDrawerState) {
    if state.doc.borrow_mut().flip_horizontal() {
        state.status = Some(tr!("已水平翻转").to_string());
    }
}

/// 垂直翻转当前图形
fn flip_drawing_vertical(state: &mut ShapeDrawerState) {
    if state.doc.borrow_mut().flip_vertical() {
        state.status = Some(tr!("已垂直翻转").to_string());
    }
}

/// 顺时针旋转当前图形 90°
fn rotate_drawing90(state: &mut ShapeDrawerState) {
    if state.doc.borrow_mut().rotate90() {
        state.status = Some(tr!("已旋转 90°").to_string());
    }
}

/// 组装插入请求：参数校验失败只回显状态，不产生 dialog 结果
fn prepare_insert_drawing(state: &mut ShapeDrawerState, dialog_result: &mut Option<DialogResult>) {
    match current_drawing(state) {
        Ok(drawing) => match parse_insert_options(state) {
            Ok(options) => {
                *dialog_result = Some(DialogResult::InsertShapeDrawing {
                    drawing: Box::new(drawing),
                    options,
                });
                state.status = Some(tr!("正在插入当前工程").to_string());
            }
            Err(error) => state.status = Some(error),
        },
        Err(error) => state.status = Some(error),
    }
}

/// 拖动分割线时更新库面板宽度（仅有限值，范围 180..=520）
fn set_panel_width(state: &mut ShapeDrawerState, width: f32) {
    if state.panel_dragging && width.is_finite() {
        state.panel_width = width.clamp(180.0, 520.0);
    }
}

/// 切换区域着色模式，并说明不支持的情形
fn toggle_area_mode(state: &mut ShapeDrawerState) {
    let enabled = !state.doc.borrow().area_mode;
    if state.doc.borrow_mut().set_area_mode(enabled) {
        state.status = Some(if enabled {
            tr!("区域着色：点击闭合图形内部").to_string()
        } else {
            tr!("已退出区域着色").to_string()
        });
    } else {
        state.status = Some(tr!("多笔画/开放图形暂不支持区域着色").to_string());
    }
}

/// 设置区域色号；通道 10 需工程级开关，不静默失败
fn apply_area_colour(state: &mut ShapeDrawerState, colour: u8) {
    if state.doc.borrow_mut().set_area_colour(colour) {
        state.status = Some(trf!("区域色：{colour}", colour = colour));
    } else if colour > state.doc.borrow().max_colour {
        // DRAW-032：16 = GM 通道 10，需工程级开关；不静默失败
        state.status =
            Some(tr!("16 仅用于通道 10：请先在「工程设置 → 启用通道 10」中开启").to_string());
    }
}

/// 清空当前图形的区域点
fn clear_drawing_areas(state: &mut ShapeDrawerState) {
    if state.doc.borrow_mut().clear_areas() {
        state.status = Some(tr!("已清空区域色").to_string());
    }
}

/// 设置 Spam 门长，越界时回显允许区间
fn apply_gate_beats(state: &mut ShapeDrawerState, beats: f32) {
    if state.doc.borrow_mut().set_gate_beats(beats) {
        state.status = Some(trf!("门长：{beats} 拍", beats = format!("{beats:.4}")));
    } else {
        state.status = Some(tr!("门长需在 0.001..=8 拍之间").to_string());
    }
}

/// 应用抽屉内缩放百分比（25..=200）
fn apply_scale(state: &mut ShapeDrawerState) {
    let percent = state.scale_percent_text.trim().parse::<f32>().ok();
    match percent {
        Some(percent) if (25.0..=200.0).contains(&percent) => {
            if state.doc.borrow_mut().scale_selection(percent / 100.0) {
                state.status = Some(trf!("已缩放 {percent}%", percent = percent));
            } else {
                state.status = Some(tr!("没有可缩放的 stroke").to_string());
            }
        }
        _ => state.status = Some(tr!("缩放百分比需在 25–200").to_string()),
    }
}

/// 切换选中锚点的 Smooth/Corner，未选中时提示操作入口
fn toggle_anchor_bend(state: &mut ShapeDrawerState) {
    if state.doc.borrow_mut().toggle_selected_anchor_bend() {
        state.status = Some(tr!("已切换锚点弯折").to_string());
    } else {
        state.status = Some(tr!("请先在 Select 工具下选中曲线锚点").to_string());
    }
}

fn select_drawing(state: &mut ShapeDrawerState, id: &str) {
    let Some(drawing) = state.library.find(id).cloned() else {
        state.status = Some(trf!("找不到图形 {id}", id = id));
        return;
    };
    state.doc.borrow_mut().load_drawing(&drawing);
    state.selected = Some(drawing.id.clone());
    state.name_input = drawing.name;
    state.status = None;
}

fn current_drawing(state: &ShapeDrawerState) -> Result<ShapeDrawing, String> {
    let name = state.name_input.trim();
    if name.is_empty() {
        return Err(tr!("形状名称不能为空").to_string());
    }
    let selected_user = state
        .selected
        .as_deref()
        .filter(|id| state.library.user.iter().any(|drawing| drawing.id == *id));
    let base = selected_user.unwrap_or(name);
    let keep_selected = selected_user.is_some();
    let id = unique_user_id(state, base, keep_selected);
    Ok(state.doc.borrow().to_drawing(id, name.to_string()))
}

/// 解析抽屉插入参数（与主窗 `insert_shape_drawing` 使用同一套校验）
fn parse_insert_options(state: &ShapeDrawerState) -> Result<ShapeInsertOptions, String> {
    let beats = state
        .insert_beats_text
        .trim()
        .parse::<f32>()
        .ok()
        .filter(|value| value.is_finite() && *value > 0.0)
        .ok_or_else(|| tr!("插入宽度需为正数（拍）").to_string())?;
    let keys = state
        .insert_keys_text
        .trim()
        .parse::<f32>()
        .ok()
        .filter(|value| value.is_finite() && (1.0..=128.0).contains(value))
        .ok_or_else(|| tr!("插入高度需在 1–128 key").to_string())?;
    Ok(ShapeInsertOptions {
        beats,
        keys,
        fit_contain: state.insert_fit_contain,
    })
}

fn unique_user_id(state: &ShapeDrawerState, base: &str, keep_selected: bool) -> String {
    let taken = |id: &str| {
        state.library.builtin.iter().any(|drawing| drawing.id == id)
            || state.library.user.iter().any(|drawing| drawing.id == id)
    };
    if keep_selected
        && !state
            .library
            .builtin
            .iter()
            .any(|drawing| drawing.id == base)
    {
        return base.to_string();
    }
    if !taken(base) {
        return base.to_string();
    }
    for suffix in 2..=u32::MAX {
        let candidate = format!("{base}-{suffix}");
        if !taken(&candidate) {
            return candidate;
        }
    }
    format!("{base}-dup")
}

fn save_current(state: &mut ShapeDrawerState) {
    if state.shapes_dir.as_os_str().is_empty() {
        state.status = Some(tr!("形状库目录尚未注入").to_string());
        return;
    }
    let drawing = match current_drawing(state) {
        Ok(drawing) => drawing,
        Err(error) => {
            state.status = Some(error);
            return;
        }
    };
    match save_drawing(&state.shapes_dir, &drawing) {
        Ok(()) => {
            state.selected = Some(drawing.id.clone());
            state.name_input = drawing.name.clone();
            reload_library(state);
            state.status = Some(trf!("已保存 {name}", name = drawing.name));
        }
        Err(error) => state.status = Some(trf!("保存失败：{error}", error = error)),
    }
}

fn delete_current(state: &mut ShapeDrawerState) {
    let Some(id) = state.selected.clone() else {
        state.status = Some(tr!("请先选择库内图形").to_string());
        return;
    };
    if state.shapes_dir.as_os_str().is_empty() {
        state.status = Some(tr!("形状库目录尚未注入").to_string());
        return;
    }
    match delete_drawing(&state.shapes_dir, &id) {
        Ok(true) => {
            reload_library(state);
            state.selected = None;
            *state.doc.borrow_mut() = Default::default();
            state.name_input = "New Shape".to_string();
            state.status = Some(trf!("已删除 {id}", id = id));
        }
        Ok(false) => state.status = Some(trf!("图形 {id} 不存在", id = id)),
        Err(error) => state.status = Some(trf!("删除失败：{error}", error = error)),
    }
}

fn reload_library(state: &mut ShapeDrawerState) {
    if state.shapes_dir.as_os_str().is_empty() {
        state.library = ShapeLibrary::with_builtins();
        state.warnings.clear();
        return;
    }
    let (library, warnings) = ShapeLibrary::load_dir(&state.shapes_dir);
    state.library = library;
    state.warnings = warnings;
}
