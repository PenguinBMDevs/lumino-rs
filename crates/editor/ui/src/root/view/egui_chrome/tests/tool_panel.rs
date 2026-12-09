//! 悬浮绘制工具条：模型镜像与动作翻译单测（从 `tests.rs` 拆出）。

use super::*;
use crate::toolbar::Popover;
use lumino_core::{BrushConfig, TextLayoutMode};
use lumino_ui_egui::chrome::{
    ShapeKind, ToolPanelItemKind, ToolPanelPanelOwner, ToolPanelSettingsPanel, ToolbarAction,
};

use crate::Message;
use crate::message::{BrushSettingsAction, EditorAction, FillDivisionAction};
use crate::toolbar::{Event as ToolbarEvent, ShapeType, Tool, ToolPanelItem};

fn root() -> Root {
    Root::new(&lumino_core::storage::config::UiConfig::default())
}

/// 打开悬浮条并取当前模型。
fn panel_model(root: &mut Root) -> lumino_ui_egui::chrome::ToolPanelModel {
    root.toolbar.tool_panel_open = true;
    root.egui_chrome_model().tool_panel.expect("应接管悬浮条")
}

/// 默认态：7 个工具常显、无面板、默认位置、全部未选中。
fn assert_panel_defaults(root: &mut Root) {
    let model = panel_model(root);
    assert_eq!(model.items.len(), 7, "全部绘制工具常显（含三点圆弧）");
    assert!(model.panel.is_none(), "默认无面板");
    assert_eq!(model.offset, (0.0, 44.0), "默认位置");
    assert!(model.items.iter().all(|item| !item.selected));
    assert!(
        model.items.iter().all(|item| !item.settings_request),
        "未启用条目点击 = 普通选择"
    );
}

/// 激活工具 → 对应条目高亮；已启用条目再次点击弹面板；填充开关独立。
fn assert_tool_selection(root: &mut Root) {
    root.toolbar.current_tool = Tool::Curve;
    let model = panel_model(root);
    assert!(model.items[1].selected && !model.items[1].settings_request);
    root.toolbar.current_tool = Tool::Brush;
    let model = panel_model(root);
    assert!(model.items[4].selected && model.items[4].settings_request);
    assert!(!model.items[1].selected);

    // 填充开关独立于当前工具：颜料桶可共存高亮。
    root.toolbar.current_tool = Tool::ShapeSelect;
    root.toolbar.fill_enabled = true;
    let model = panel_model(root);
    assert!(model.items[0].selected, "鼠标/选形");
    assert!(model.items[3].selected && model.items[3].settings_request);
}

/// 形状图标随当前图形类型。
fn assert_shape_icon(root: &mut Root) {
    root.toolbar.current_shape = ShapeType::Triangle;
    let model = panel_model(root);
    assert_eq!(
        model.items[5].icon,
        lumino_ui_egui::icons::Icon::ShapeTriangle
    );
}

/// 画刷面板：最大值取自 `BrushConfig`，行为文案与显隐跟随画笔。
fn assert_brush_panel(root: &mut Root) {
    root.toolbar.open_popover(Popover::BrushDropdown);
    let model = panel_model(root);
    assert_eq!(
        model.panel.as_ref().map(ToolPanelSettingsPanel::owner),
        Some(ToolPanelPanelOwner::Item(ToolPanelItemKind::Brush))
    );
    let Some(ToolPanelSettingsPanel::Brush(brush)) = model.panel else {
        panic!("应为画刷面板");
    };
    assert_eq!(brush.max, BrushConfig::MAX_THICKNESS);
    assert_eq!(brush.behavior, "绘制行为");
    assert_eq!(brush.show_behavior, brush.thickness > 1);
}

/// 形状面板：选中项跟随当前形状。
fn assert_shape_panel(root: &mut Root) {
    root.toolbar.close_popover(Popover::BrushDropdown);
    root.toolbar.open_popover(Popover::ShapeDropdown);
    let model = panel_model(root);
    let Some(ToolPanelSettingsPanel::Shape(shape)) = model.panel else {
        panic!("应为形状面板");
    };
    assert_eq!(shape.selected, ShapeKind::Triangle);
    #[cfg(lumino_shape_drawer_entry)]
    assert_eq!(shape.drawer, "形状抽屉");
}

/// 分音符填充面板：输入值透传、无错误态、确认与取消文案非空。
fn assert_fill_panel(root: &mut Root) {
    root.toolbar.close_popover(Popover::ShapeDropdown);
    root.state.dialogs.fill_division_dialog.is_open = true;
    root.state.dialogs.fill_division_dialog.value = "16".to_owned();
    let model = panel_model(root);
    let Some(ToolPanelSettingsPanel::FillDivision(fill)) = model.panel else {
        panic!("应为填充面板");
    };
    assert_eq!(fill.value, "16");
    assert_eq!(fill.error, None);
    assert!(!fill.ok.is_empty() && !fill.cancel.is_empty());
}

/// 文字参数面板：当前字体必然在候选里（字体扫描为空时也成立）。
fn assert_text_panel(root: &mut Root) {
    root.state.dialogs.fill_division_dialog.is_open = false;
    root.toolbar.open_popover(Popover::TextParams);
    let model = panel_model(root);
    let Some(ToolPanelSettingsPanel::TextParams(text)) = model.panel else {
        panic!("应为文字参数面板");
    };
    let current = &root.editor.editor_state.text_tool.params.font;
    assert!(
        text.fonts.iter().any(|font| font == current),
        "当前字体必须在候选列表内"
    );
}

/// 粗细面板：值 / 最小值 / 文案跟随画笔与配置。
fn assert_thickness_panel(root: &mut Root) {
    root.toolbar.close_popover(Popover::TextParams);
    root.toolbar.open_popover(Popover::ThicknessPanel);
    root.toolbar.brush.set_thickness(42);
    let model = panel_model(root);
    let Some(ToolPanelSettingsPanel::Thickness(thickness)) = model.panel else {
        panic!("应为粗细面板");
    };
    assert_eq!(thickness.value, 42);
    assert_eq!(thickness.min, BrushConfig::MIN_THICKNESS);
    assert!(thickness.value_text.contains("42"));
    assert!(!thickness.hint.is_empty());
    assert!(model.thickness_selected);
}

#[test]
fn tool_panel_model_reflects_production_state() {
    let mut root = root();
    root.toolbar.tool_panel_open = true;
    assert_panel_defaults(&mut root);
    assert_tool_selection(&mut root);
    assert_shape_icon(&mut root);
    assert_brush_panel(&mut root);
    assert_shape_panel(&mut root);
    assert_fill_panel(&mut root);
    assert_text_panel(&mut root);
    assert_thickness_panel(&mut root);
}

#[test]
fn tool_panel_actions_map_to_production_messages() {
    let mut root = root();
    root.toolbar.tool_panel_open = true;

    assert_tool_panel_item_actions(&mut root);
    assert_tool_panel_drag_actions(&mut root);
    assert_tool_panel_close_actions(&mut root);
    assert_tool_panel_extra_actions(&mut root);
    assert_tool_panel_text_actions(&mut root);
}
fn assert_tool_panel_item_actions(root: &mut Root) {
    assert!(matches!(
        root.toolbar_action_message(&ToolbarAction::ToolPanelItem {
            kind: ToolPanelItemKind::Curve,
            settings: false,
        }),
        Some(Message::Toolbar(ToolbarEvent::ToolPanelItemSelected(
            ToolPanelItem::Curve
        )))
    ));
    assert!(matches!(
        root.toolbar_action_message(&ToolbarAction::ToolPanelItem {
            kind: ToolPanelItemKind::Brush,
            settings: true,
        }),
        Some(Message::Toolbar(
            ToolbarEvent::ToolPanelItemSettingsRequested(ToolPanelItem::Brush)
        ))
    ));
    assert!(matches!(
        root.toolbar_action_message(&ToolbarAction::ShapeSelected(ShapeKind::Circle)),
        Some(Message::Toolbar(ToolbarEvent::ShapeTypeSelected(
            ShapeType::Circle
        )))
    ));
    assert!(matches!(
        root.toolbar_action_message(&ToolbarAction::ThicknessChanged(42)),
        Some(Message::Toolbar(ToolbarEvent::DrawThicknessChanged(42)))
    ));
    assert!(matches!(
        root.toolbar_action_message(&ToolbarAction::FillDivisionChanged("16".to_owned())),
        Some(Message::FillDivision(FillDivisionAction::ValueChanged(value))) if value == "16"
    ));
    assert!(matches!(
        root.toolbar_action_message(&ToolbarAction::FillDivisionConfirm),
        Some(Message::FillDivision(FillDivisionAction::Confirm))
    ));
    assert!(matches!(
        root.toolbar_action_message(&ToolbarAction::FillDisable),
        Some(Message::Toolbar(ToolbarEvent::FillToggled(false)))
    ));
}

fn assert_tool_panel_drag_actions(root: &mut Root) {
    // 拖拽三个动作。
    assert!(matches!(
        root.toolbar_action_message(&ToolbarAction::ToolPanelDragStarted),
        Some(Message::Toolbar(ToolbarEvent::ToolPanelDragStarted))
    ));
    assert!(matches!(
        root.toolbar_action_message(&ToolbarAction::ToolPanelDragged { x: 12.0, y: 34.0 }),
        Some(Message::Toolbar(ToolbarEvent::ToolPanelDragged(x, y))) if x == 12.0 && y == 34.0
    ));
    assert!(matches!(
        root.toolbar_action_message(&ToolbarAction::ToolPanelDragEnded),
        Some(Message::Toolbar(ToolbarEvent::ToolPanelDragEnded))
    ));
}

fn assert_tool_panel_close_actions(root: &mut Root) {
    // 五个面板的关闭动作。
    assert!(matches!(
        root.toolbar_action_message(&ToolbarAction::CloseBrushPanel),
        Some(Message::Toolbar(ToolbarEvent::CloseBrushDropdown))
    ));
    assert!(matches!(
        root.toolbar_action_message(&ToolbarAction::CloseShapePanel),
        Some(Message::Toolbar(ToolbarEvent::CloseShapeDropdown))
    ));
    assert!(matches!(
        root.toolbar_action_message(&ToolbarAction::CloseFillPanel),
        Some(Message::FillDivision(FillDivisionAction::CloseDialog))
    ));
    assert!(matches!(
        root.toolbar_action_message(&ToolbarAction::CloseTextPanel),
        Some(Message::Toolbar(ToolbarEvent::CloseTextParamsPanel))
    ));
    assert!(matches!(
        root.toolbar_action_message(&ToolbarAction::CloseThicknessPanel),
        Some(Message::Toolbar(ToolbarEvent::CloseThicknessPanel))
    ));
}

fn assert_tool_panel_extra_actions(root: &mut Root) {
    // 齿轮 / 形状抽屉（正式发布构建不编译）/ 绘制行为。
    assert!(matches!(
        root.toolbar_action_message(&ToolbarAction::OpenDrawSettings),
        Some(Message::Toolbar(ToolbarEvent::OpenDrawSettingsDialog))
    ));
    #[cfg(lumino_shape_drawer_entry)]
    assert!(matches!(
        root.toolbar_action_message(&ToolbarAction::OpenShapeDrawer),
        Some(Message::Toolbar(ToolbarEvent::OpenShapeDrawerDialog))
    ));
    assert!(matches!(
        root.toolbar_action_message(&ToolbarAction::BrushSettingsOpen),
        Some(Message::BrushSettings(BrushSettingsAction::OpenDialog(_)))
    ));
}

fn assert_tool_panel_text_actions(root: &mut Root) {
    // 文字参数：整体回传 + 模式切换目标由生产当前模式推导。
    let mut params = root.editor.editor_state.text_tool.params.clone();
    params.size = 48.0;
    assert!(matches!(
        root.toolbar_action_message(&ToolbarAction::TextParamsChanged(params.clone())),
        Some(Message::EditorAction(EditorAction::TextParamsChanged(next))) if next.size == 48.0
    ));
    let expected = match root.editor.editor_state.text_tool.layout_mode {
        TextLayoutMode::LegacyBox => TextLayoutMode::Parametric,
        TextLayoutMode::Parametric => TextLayoutMode::LegacyBox,
    };
    assert!(matches!(
        root.toolbar_action_message(&ToolbarAction::TextLayoutModeToggle),
        Some(Message::EditorAction(EditorAction::TextLayoutModeChanged(mode))) if mode == expected
    ));
    assert!(matches!(
        root.toolbar_action_message(&ToolbarAction::TextParamsReset),
        Some(Message::EditorAction(EditorAction::TextParamsReset))
    ));
}
