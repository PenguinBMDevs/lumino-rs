//! 钢琴卷帘演奏指示线与上下文菜单测试

use super::*;

#[test]
fn test_playhead_actions_do_not_change_notes() {
    let mut root = create_root();

    // 演奏指示线移动不应被识别为音符变化
    assert!(
        !root.handle_editor_action(crate::message::EditorAction::Scrubbed { tick: 100.0 }),
        "Scrubbed 不应改变音符"
    );
    assert!(
        !root.handle_editor_action(crate::message::EditorAction::IndicatorDragStart { x: 50.0 }),
        "IndicatorDragStart 不应改变音符"
    );
    assert!(
        !root.handle_editor_action(crate::message::EditorAction::IndicatorDragMove { x: 60.0 }),
        "IndicatorDragMove 不应改变音符"
    );
    assert!(
        !root.handle_editor_action(crate::message::EditorAction::Scrolled {
            delta_x: 10.0,
            delta_y: 0.0,
        }),
        "Scrolled 不应改变音符"
    );
}

/// UI 消息链路：钢琴卷帘恢复缩小下限（横向声明下限、纵向铺满动态下限），
/// 放大仍钳到声明最大上限。
#[test]
fn test_piano_roll_zoom_messages_clamp_min_and_max() {
    use crate::constants::editor::zoom::{MAX_ZOOM_X, MAX_ZOOM_Y, MIN_ZOOM_X, MIN_ZOOM_Y};

    let mut root = create_root();
    root.editor.editor_state.canvas.size_x = 800.0;
    root.editor.editor_state.canvas.size_y = 600.0;

    root.update(Message::ZoomYChanged {
        zoom: MAX_ZOOM_Y * 4.0,
        fixed_ratio: 0.5,
    });
    let zoom_y = root.editor.editor_state.view.zoom_y;
    assert!(
        (zoom_y - MAX_ZOOM_Y).abs() < 1e-4,
        "UI 层竖向缩放应钳到最大 {MAX_ZOOM_Y}，实际 {zoom_y}"
    );

    root.update(Message::ZoomXChanged {
        zoom: MAX_ZOOM_X * 4.0,
        fixed_ratio: 0.5,
    });
    let zoom_x = root.editor.editor_state.view.zoom_x;
    assert!(
        (zoom_x - MAX_ZOOM_X).abs() < 1e-6,
        "UI 层横向缩放应钳到最大 {MAX_ZOOM_X}，实际 {zoom_x}"
    );

    // 纵向缩小按“可见键填满视口高度”动态钳正。
    let state = &root.editor.editor_state;
    let vh = state.canvas.size_y - state.view.ruler_height;
    let expected_min_y = (vh / state.view.visible_key_count as f32).clamp(MIN_ZOOM_Y, MAX_ZOOM_Y);
    root.update(Message::ZoomYChanged {
        zoom: 0.0001,
        fixed_ratio: 0.5,
    });
    let zoom_y = root.editor.editor_state.view.zoom_y;
    assert!(
        (zoom_y - expected_min_y).abs() < 1e-4,
        "UI 层竖向缩放应钳到铺满视口下限 {expected_min_y}，实际 {zoom_y}"
    );

    // 横向缩小钳到 MIN_ZOOM_X。
    root.update(Message::ZoomXChanged {
        zoom: 0.00001,
        fixed_ratio: 0.5,
    });
    let zoom_x = root.editor.editor_state.view.zoom_x;
    assert!(
        (zoom_x - MIN_ZOOM_X).abs() < 1e-12,
        "UI 层横向缩放应钳到最小 {MIN_ZOOM_X}，实际 {zoom_x}"
    );
}

/// 画布尺寸变化后，未填满视口的钢琴卷帘自动抬到铺满下限，避免 resize 后露白。
#[test]
fn test_piano_roll_canvas_bounds_restores_fill_min_zoom() {
    use crate::constants::editor::zoom::{MAX_ZOOM_Y, MIN_ZOOM_Y};

    let mut root = create_root();
    root.editor.editor_state.view.zoom_y = 1.0;
    root.update(Message::CanvasBoundsChanged {
        offset: crate::message::Point2::new(0.0, 0.0),
        size: crate::message::Size2::new(800.0, 600.0),
    });
    let state = &root.editor.editor_state;
    let expected = ((state.canvas.size_y - state.view.ruler_height)
        / state.view.visible_key_count as f32)
        .clamp(MIN_ZOOM_Y, MAX_ZOOM_Y);
    assert!(
        (state.view.zoom_y - expected).abs() < 1e-4,
        "横向卷帘视口变化后应铺满到 {expected}，实际 {}",
        state.view.zoom_y
    );

    // 已经放大到铺满值以上的视图不得被拉回。
    root.editor.editor_state.view.zoom_y = MAX_ZOOM_Y;
    root.update(Message::CanvasBoundsChanged {
        offset: crate::message::Point2::new(0.0, 0.0),
        size: crate::message::Size2::new(800.0, 600.0),
    });
    assert!(
        (root.editor.editor_state.view.zoom_y - MAX_ZOOM_Y).abs() < 1e-4,
        "已放大的视图不应因视口同步被缩小"
    );

    // 纵向卷帘：键盘按画布宽度铺满。
    root.editor.editor_state.is_vertical_roll = true;
    root.editor.editor_state.view.zoom_y = 1.0;
    root.update(Message::CanvasBoundsChanged {
        offset: crate::message::Point2::new(0.0, 0.0),
        size: crate::message::Size2::new(600.0, 800.0),
    });
    let state = &root.editor.editor_state;
    let expected =
        (state.canvas.size_x / state.view.visible_key_count as f32).clamp(MIN_ZOOM_Y, MAX_ZOOM_Y);
    assert!(
        (state.view.zoom_y - expected).abs() < 1e-4,
        "纵向卷帘视口变化后应按宽度铺满到 {expected}，实际 {}",
        state.view.zoom_y
    );
}

/// 真正的 UI 层闭环：从卷帘骨架滚动条发出动作 → 消息 → 编辑器，
/// 放大能到声明最大缩放（缩小下限由编辑器与画布同步钳正）。
#[test]
fn test_piano_roll_scrollbar_drag_clamps_to_declared_max() {
    let mut root = create_root();
    root.editor.editor_state.canvas.size_x = 800.0;
    root.editor.editor_state.canvas.size_y = 600.0;
    let ctx = egui::Context::default();
    let window = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 700.0));

    let send = |ctx: &egui::Context,
                root: &mut Root,
                events: Vec<egui::Event>,
                window: egui::Rect| {
        let view = root.egui_piano_roll_view().expect("默认卷帘骨架模型");
        let area = view.area(window);
        let raw = egui::RawInput {
            screen_rect: Some(window),
            events,
            ..Default::default()
        };
        let mut output = ctx.run_ui(raw, |ui| {
            let child = ui.new_child(egui::UiBuilder::new().max_rect(area));
            lumino_ui_egui::chrome::piano_roll::draw_chrome(&child, &view);
        });
        // 测试不接管渲染后端，纹理增量主动丢弃，避免 Drop 断言。
        output.textures_delta.clear();
        if let Some(directed) = lumino_ui_egui::scrollbar::take_action(ctx) {
            let msg = match (directed.vertical, directed.action) {
                (true, lumino_ui_egui::scrollbar::ScrollbarAction::Scroll(y)) => {
                    Message::ScrollbarScrolledY(y)
                }
                (false, lumino_ui_egui::scrollbar::ScrollbarAction::Scroll(x)) => {
                    Message::ScrollbarScrolled(x)
                }
                (true, lumino_ui_egui::scrollbar::ScrollbarAction::Zoom { zoom, fixed_ratio }) => {
                    Message::ZoomYChanged { zoom, fixed_ratio }
                }
                (false, lumino_ui_egui::scrollbar::ScrollbarAction::Zoom { zoom, fixed_ratio }) => {
                    Message::ZoomXChanged { zoom, fixed_ratio }
                }
            };
            root.update(msg);
        }
    };

    // 预热两帧，让 egui 完成首帧布局与字体表。
    send(&ctx, &mut root, Vec::new(), window);
    send(&ctx, &mut root, Vec::new(), window);

    // 竖向：按滚动条滑块下缘（时间轴纵向/普通卷帘右侧），向上拖到窗口外。
    let view = root.egui_piano_roll_view().expect("卷帘模型");
    let area = view.area(window);
    let canvas_h = (area.height() - 20.0).max(0.0);
    let track_h = (canvas_h - 4.0).max(0.0);
    let thumb_h = (track_h * view.thumb_y_ratio).clamp(20.0, track_h.max(20.0));
    let end_y = (area.top() + 2.0 + thumb_h - 2.0).min(area.bottom() - 20.0);
    let x = area.right() - 10.0;
    send(
        &ctx,
        &mut root,
        vec![
            egui::Event::PointerMoved(egui::pos2(x, end_y)),
            egui::Event::PointerButton {
                pos: egui::pos2(x, end_y),
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::default(),
            },
        ],
        window,
    );
    send(
        &ctx,
        &mut root,
        vec![egui::Event::PointerMoved(egui::pos2(x, 0.0))],
        window,
    );
    let zoom_y = root.editor.editor_state.view.zoom_y;
    assert!(
        (zoom_y - crate::constants::editor::zoom::MAX_ZOOM_Y).abs() < 1e-3,
        "UI 竖向滚动条拖拽应钳到最大缩放 {}，实际 {zoom_y}",
        crate::constants::editor::zoom::MAX_ZOOM_Y
    );
    send(
        &ctx,
        &mut root,
        vec![egui::Event::PointerButton {
            pos: egui::pos2(x, 0.0),
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::default(),
        }],
        window,
    );

    // 横向：按水平滚动条滑块右缘，向左拖到窗口外。
    let view = root.egui_piano_roll_view().expect("卷帘模型");
    let area = view.area(window);
    let canvas_w = (area.width() - 20.0).max(0.0);
    let track_w = (canvas_w - 4.0).max(0.0);
    let thumb_w = (track_w * view.thumb_x_ratio).clamp(20.0, track_w.max(20.0));
    let end_x = (area.left() + 2.0 + thumb_w - 2.0).min(area.right() - 20.0);
    let y = area.bottom() - 10.0;
    send(
        &ctx,
        &mut root,
        vec![
            egui::Event::PointerMoved(egui::pos2(end_x, y)),
            egui::Event::PointerButton {
                pos: egui::pos2(end_x, y),
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::default(),
            },
        ],
        window,
    );
    send(
        &ctx,
        &mut root,
        vec![egui::Event::PointerMoved(egui::pos2(0.0, y))],
        window,
    );
    let zoom_x = root.editor.editor_state.view.zoom_x;
    assert!(
        (zoom_x - crate::constants::editor::zoom::MAX_ZOOM_X).abs() < 1e-3,
        "UI 横向滚动条拖拽应钳到最大缩放 {}，实际 {zoom_x}",
        crate::constants::editor::zoom::MAX_ZOOM_X
    );
    send(
        &ctx,
        &mut root,
        vec![egui::Event::PointerButton {
            pos: egui::pos2(0.0, y),
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::default(),
        }],
        window,
    );
}

#[test]
fn test_piano_roll_context_menu_open_close() {
    let mut root = create_root();

    // 初始状态菜单关闭
    assert!(!root.editor.context_menu.open);
    assert!(root.editor.context_menu.position.is_none());

    // 打开菜单
    root.update(Message::PianoRollContextMenu(
        lumino_message::PianoRollContextMenuAction::Open {
            position: lumino_message::Point2::new(120.0, 80.0),
            target: lumino_message::ContextMenuTarget::Notes,
        },
    ));
    assert!(root.editor.context_menu.open);
    assert_eq!(
        root.editor.context_menu.position,
        Some(lumino_ui_core::geom::Point::new(120.0, 80.0))
    );

    // 关闭菜单
    root.update(Message::PianoRollContextMenu(
        lumino_message::PianoRollContextMenuAction::Close,
    ));
    assert!(!root.editor.context_menu.open);
    assert!(root.editor.context_menu.position.is_none());
}

#[test]
fn test_piano_roll_context_menu_item_click_closes_and_dispatches() {
    let mut root = create_root();

    // 打开菜单
    root.update(Message::PianoRollContextMenu(
        lumino_message::PianoRollContextMenuAction::Open {
            position: lumino_message::Point2::new(100.0, 100.0),
            target: lumino_message::ContextMenuTarget::Notes,
        },
    ));
    assert!(root.editor.context_menu.open);

    // 添加一个音符，使全选有意义（document 唯一权威源）
    attach_test_document(&mut root);
    root.editor.editor_state.data.insert_note(
        root.editor.editor_state.data.current_track,
        crate::editor::note::Note::new(0.0, 60, 480.0),
    );

    // 点击全选：菜单关闭且音符被选中
    root.update(Message::PianoRollContextMenu(
        lumino_message::PianoRollContextMenuAction::ItemClicked(
            lumino_message::PianoRollContextMenuItem::SelectAll,
        ),
    ));
    assert!(!root.editor.context_menu.open);
    assert_eq!(root.editor.editor_state.interaction.selected_notes.len(), 1);
}

#[test]
fn test_context_menu_shape_list_opens_readonly_panel() {
    use lumino_core::shape::{ShapeKind, ShapeModel};

    let mut root = create_root();
    root.editor.editor_state.data.current_track = 1;
    root.editor.editor_state.canvas.size_x = 1000.0;
    root.editor.editor_state.canvas.size_y = 600.0;
    let model = ShapeModel::new(0, 1, ShapeKind::Polyline, 1.0);
    root.editor.editor_state.shape_store.insert(model, 0);

    root.update(Message::PianoRollContextMenu(
        lumino_message::PianoRollContextMenuAction::ItemClicked(
            lumino_message::PianoRollContextMenuItem::ShapeList,
        ),
    ));

    assert!(
        !root.shape_list_model().is_empty(),
        "点击「形状列表」后应打开只读列表（有模型行）"
    );
}

/// 图形目标右键菜单：Open 记录目标（决定渲染条目集），删除项走 DeletePressed 链路
#[test]
fn test_piano_roll_context_menu_drawn_shape_target() {
    let mut root = create_root();

    root.update(Message::PianoRollContextMenu(
        lumino_message::PianoRollContextMenuAction::Open {
            position: lumino_message::Point2::new(60.0, 40.0),
            target: lumino_message::ContextMenuTarget::DrawnShape,
        },
    ));
    assert!(root.editor.context_menu.open);
    assert_eq!(
        root.editor.context_menu.target,
        lumino_message::ContextMenuTarget::DrawnShape,
        "图形目标应被记录（渲染层据此只显示「删除」）"
    );

    // 无命中图形时点删除：安全退化（不 panic、菜单关闭）
    root.update(Message::PianoRollContextMenu(
        lumino_message::PianoRollContextMenuAction::ItemClicked(
            lumino_message::PianoRollContextMenuItem::DeleteDrawnShape,
        ),
    ));
    assert!(!root.editor.context_menu.open, "点菜单项应关闭菜单");
}

/// 右键菜单可用性：随音符选区与刀的会话状态变化（置灰判据的唯一来源）。
#[test]
fn test_context_menu_availability_follows_selection_and_knife() {
    let mut root = create_root();
    attach_test_document(&mut root);

    // 先打开菜单（空文档 → 无选区、无刀源、无刀）。
    root.update(Message::PianoRollContextMenu(
        lumino_message::PianoRollContextMenuAction::Open {
            position: lumino_message::Point2::new(100.0, 100.0),
            target: lumino_message::ContextMenuTarget::Notes,
        },
    ));
    let model = root.piano_roll_context_menu_model().expect("菜单应已打开");
    assert!(!model.availability.has_note_selection);
    assert!(!model.availability.has_knife_source);
    assert!(!model.availability.has_knife);

    // 加入并选中一个音符 → 剪切/复制/删除/批量编辑与设刀都具备前置状态。
    root.editor.editor_state.data.insert_note(
        root.editor.editor_state.data.current_track,
        crate::editor::note::Note::new(0.0, 60, 480.0),
    );
    root.editor.select_all_notes();
    let model = root.piano_roll_context_menu_model().expect("菜单应已打开");
    assert!(model.availability.has_note_selection);
    assert!(model.availability.has_knife_source);

    // 设刀 → 取消刀可用。
    root.editor.mould_set_knife().expect("有选中音符时应能设刀");
    let model = root.piano_roll_context_menu_model().expect("菜单应已打开");
    assert!(model.availability.has_knife);

    // 取消刀 → 回到不可用。
    assert!(root.editor.mould_clear_knife(), "设过刀后应能取消");
    let model = root.piano_roll_context_menu_model().expect("菜单应已打开");
    assert!(!model.availability.has_knife);
}
