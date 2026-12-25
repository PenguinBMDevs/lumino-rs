//! 钢琴卷帘右键菜单（egui 版）：单竖列布局 / 点击 / 置灰 / 键盘导航 / 滚动 / 画布占用。

mod common;

use egui_kittest::Harness;
use lumino_message::{
    ContextMenuAvailability, ContextMenuTarget, PianoRollContextMenuAction,
    PianoRollContextMenuItem,
};
use lumino_ui_egui::chrome;
use lumino_ui_egui::piano_roll_context_menu::{self, PianoRollMenuModel};

fn full_availability() -> ContextMenuAvailability {
    ContextMenuAvailability {
        has_note_selection: true,
        has_knife_source: true,
        has_knife: true,
        has_pasteable_notes: true,
    }
}

fn model(target: ContextMenuTarget) -> PianoRollMenuModel {
    PianoRollMenuModel {
        position: egui::pos2(400.0, 300.0),
        available: egui::Rect::from_min_max(egui::pos2(248.0, 102.0), egui::pos2(1448.0, 902.0)),
        target,
        // 既有用例验证布局 / 点击 / 键盘：默认所有状态条件满足，避免被置灰干扰。
        availability: full_availability(),
    }
}

/// 在 `pos` 处向下滚动 `notches` 格（Point 单位，单帧生效）。
fn wheel(harness: &mut Harness<'static>, pos: egui::Pos2, notches: usize) {
    let mut input = egui::RawInput::default();
    input.events.push(egui::Event::PointerMoved(pos));
    for _ in 0..notches {
        input.events.push(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, -5.0),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
            modifiers: egui::Modifiers::default(),
        });
    }
    *harness.input_mut() = input;
    harness.run();
}

#[test]
fn first_row_click_emits_cut() {
    let menu = model(ContextMenuTarget::Notes);
    let (mut h, actions) = common::piano_menu_harness(menu);
    let layout = common::menu_layout_of(&h);
    common::raw_input_click(&mut h, common::menu_row_center(&layout, 0));
    assert_eq!(
        actions.borrow().last(),
        Some(&PianoRollContextMenuAction::ItemClicked(
            PianoRollContextMenuItem::Cut
        )),
        "第一行必须是「剪切」：{:?}",
        actions.borrow()
    );
}

#[test]
fn knife_row_click_emits_knife() {
    // 音符目标：常规 8 行之后是设刀 / 取消刀（DEBT-17 从常规组移出）。
    let menu = model(ContextMenuTarget::Notes);
    let (mut h, actions) = common::piano_menu_harness(menu);
    let layout = common::menu_layout_of(&h);
    common::raw_input_click(&mut h, common::menu_row_center(&layout, 8));
    assert_eq!(
        actions.borrow().last(),
        Some(&PianoRollContextMenuAction::ItemClicked(
            PianoRollContextMenuItem::MouldSetKnife
        )),
        "常规组之后第一行应为「以选中内容为刀」：{:?}",
        actions.borrow()
    );
}

#[test]
fn insert_cc_row_click_emits_insert_at_playhead() {
    // 音符目标末行（常规 8 + 设刀/取消刀之后）：在演奏指示线处插入 CC。
    let menu = model(ContextMenuTarget::Notes);
    let (mut h, actions) = common::piano_menu_harness(menu);
    let layout = common::menu_layout_of(&h);
    common::raw_input_click(&mut h, common::menu_row_center(&layout, 10));
    assert_eq!(
        actions.borrow().last(),
        Some(&PianoRollContextMenuAction::ItemClicked(
            PianoRollContextMenuItem::InsertCcAtPlayhead
        )),
        "末行应为「在演奏指示线处插入 CC 事件」：{:?}",
        actions.borrow()
    );
}

#[test]
fn disabled_regular_item_ignores_click() {
    // 待确认图形：常规组的剪切只作用于音符 → 置灰且点击无动作。
    let menu = model(ContextMenuTarget::PendingDrawnShape);
    let (mut h, actions) = common::piano_menu_harness(menu);
    let layout = common::menu_layout_of(&h);
    common::raw_input_click(&mut h, common::menu_row_center(&layout, 0));
    assert!(
        actions.borrow().is_empty(),
        "置灰项不得产生动作：{:?}",
        actions.borrow()
    );
}

#[test]
fn enabled_regular_delete_still_works_for_pending() {
    // 常规组第 4 项「删除」对待确认图形有效（与 DeleteDrawnShape 同一条路径）。
    let menu = model(ContextMenuTarget::PendingDrawnShape);
    let (mut h, actions) = common::piano_menu_harness(menu);
    let layout = common::menu_layout_of(&h);
    common::raw_input_click(&mut h, common::menu_row_center(&layout, 3));
    assert_eq!(
        actions.borrow().last(),
        Some(&PianoRollContextMenuAction::ItemClicked(
            PianoRollContextMenuItem::Delete
        )),
        "常规组删除应保持可用：{:?}",
        actions.borrow()
    );
}

#[test]
fn keyboard_moves_within_single_column() {
    let menu = model(ContextMenuTarget::Notes);
    let (mut h, actions) = common::piano_menu_harness(menu);
    common::press_key(&mut h, egui::Key::ArrowDown);
    common::press_key(&mut h, egui::Key::ArrowDown);
    common::press_key(&mut h, egui::Key::Enter);
    assert_eq!(
        actions.borrow().last(),
        Some(&PianoRollContextMenuAction::ItemClicked(
            PianoRollContextMenuItem::Paste
        )),
        "上下方向键应列内移动：{:?}",
        actions.borrow()
    );
}

#[test]
fn keyboard_reaches_knife_row_and_confirms() {
    let menu = model(ContextMenuTarget::Notes);
    let (mut h, actions) = common::piano_menu_harness(menu);
    for _ in 0..8 {
        common::press_key(&mut h, egui::Key::ArrowDown);
    }
    common::press_key(&mut h, egui::Key::Enter);
    assert_eq!(
        actions.borrow().last(),
        Some(&PianoRollContextMenuAction::ItemClicked(
            PianoRollContextMenuItem::MouldSetKnife
        )),
        "下移 8 行应到设刀、回车触发：{:?}",
        actions.borrow()
    );
}

#[test]
fn keyboard_skips_disabled_item() {
    // 待确认图形：首行是置灰的剪切，回车不得产生动作。
    let menu = model(ContextMenuTarget::PendingDrawnShape);
    let (mut h, actions) = common::piano_menu_harness(menu);
    common::press_key(&mut h, egui::Key::Enter);
    assert!(
        actions.borrow().is_empty(),
        "回车落在置灰项上不得触发：{:?}",
        actions.borrow()
    );
}

#[test]
fn hover_across_separator_keeps_menu_open() {
    let menu = model(ContextMenuTarget::PendingDrawnShape);
    let (mut h, actions) = common::piano_menu_harness(menu);
    let layout = common::menu_layout_of(&h);
    let last_regular = piano_roll_context_menu::item_rect(&layout, 7);
    let first_special = piano_roll_context_menu::item_rect(&layout, 8);
    let gap = egui::pos2(
        last_regular.center().x,
        (last_regular.bottom() + first_special.top()) * 0.5,
    );
    for pos in [last_regular.center(), gap, first_special.center()] {
        let mut input = egui::RawInput::default();
        input.events.push(egui::Event::PointerMoved(pos));
        *h.input_mut() = input;
        h.run();
    }
    assert!(
        !actions
            .borrow()
            .contains(&PianoRollContextMenuAction::Close),
        "悬停不得关闭菜单：{:?}",
        actions.borrow()
    );
    let blocked = chrome::menu::take_blocked(&h.ctx);
    assert!(
        blocked.iter().any(|rect| rect.contains(gap)),
        "菜单仍打开时必须继续占用画布：{blocked:?}"
    );
}

#[test]
fn outside_click_closes_and_canvas_is_blocked() {
    let menu = model(ContextMenuTarget::Notes);
    let (mut h, actions) = common::piano_menu_harness(menu);
    // 画布内、面板外：关闭。
    let outside = egui::pos2(800.0, 850.0);
    common::raw_input_click(&mut h, outside);
    assert_eq!(
        actions.borrow().last(),
        Some(&PianoRollContextMenuAction::Close),
        "画布空白处点击应关闭菜单：{:?}",
        actions.borrow()
    );
    // 打开期间整块画布进入占用区：同一次点击不能再落到画布/上一代。
    let blocked = chrome::menu::take_blocked(&h.ctx);
    assert!(
        blocked.iter().any(|rect| rect.contains(outside)),
        "菜单打开期间画布必须占用：{blocked:?}"
    );
}

/// 模板内置重开：在菜单面板上再次右键，菜单移到本次光标东南原地重开
/// （目标/条目不变、不产生关闭或条目动作），且锚点在调用方位置不变时
/// 持续生效（下一帧仍在新位置）。回归门禁：此前只有面板外右键经宿主
/// 换目标重开，面板本体上右键无任何反应。
#[test]
fn secondary_click_on_panel_reopens_at_cursor() {
    let menu = model(ContextMenuTarget::Notes);
    let (mut h, actions) = common::piano_menu_harness(menu);
    let layout = common::menu_layout_of(&h);
    let on_panel = common::menu_row_center(&layout, 1);
    let mut input = egui::RawInput::default();
    input.events.push(egui::Event::PointerMoved(on_panel));
    input.events.push(egui::Event::PointerButton {
        pos: on_panel,
        button: egui::PointerButton::Secondary,
        pressed: true,
        modifiers: Default::default(),
    });
    input.events.push(egui::Event::PointerButton {
        pos: on_panel,
        button: egui::PointerButton::Secondary,
        pressed: false,
        modifiers: Default::default(),
    });
    *h.input_mut() = input;
    h.run();
    let expected = egui::pos2(on_panel.x + 16.0, on_panel.y + 16.0);
    assert_eq!(
        common::menu_layout_of(&h).panel.min,
        expected,
        "面板内重开应把面板左上角移到光标东南 16px"
    );
    assert!(
        actions.borrow().is_empty(),
        "模板内置重开不得产生条目/关闭动作：{:?}",
        actions.borrow()
    );
    h.run();
    assert_eq!(
        common::menu_layout_of(&h).panel.min,
        expected,
        "重开锚点应在后续帧持续生效"
    );
}

#[test]
fn drawn_shape_menu_is_single_column() {
    // DEC-001：已 Bake 图形 5 项只读单列。
    let menu = model(ContextMenuTarget::DrawnShape);
    let (h, _actions) = common::piano_menu_harness(menu);
    let layout = common::menu_layout_of(&h);
    assert_eq!(layout.row_count(), 5, "单列五行");
    assert_eq!(layout.panel.height(), 5.0 * 24.0 + 16.0, "五行高");
    // 列宽随最长文字 + 图标 + 内边距变化，只校验下界不再固定为 56。
    assert!(layout.panel.width() >= 16.0 + 16.0 + 8.0);
    assert!(layout.panel.width() <= menu.available.width());
}

#[test]
fn notes_menu_is_single_column() {
    let menu = model(ContextMenuTarget::Notes);
    let (h, _actions) = common::piano_menu_harness(menu);
    let layout = common::menu_layout_of(&h);
    assert_eq!(layout.row_count(), 11, "8 常规 + 2 设刀 + 1 插入 CC");
    assert_eq!(layout.panel.height(), 11.0 * 24.0 + 9.0 + 16.0);
    assert_eq!(layout.max_scroll(), 0.0, "1080p 放得下，不滚动");
}

#[test]
fn pending_menu_fits_available_height() {
    // 1080p：27 行 = 673px（含分组线），仍在 800px 可用区内。
    let menu = model(ContextMenuTarget::PendingDrawnShape);
    let (h, _actions) = common::piano_menu_harness(menu);
    let layout = common::menu_layout_of(&h);
    assert_eq!(layout.row_count(), 27, "8 常规 + 19 专属");
    assert_eq!(layout.panel.height(), 27.0 * 24.0 + 9.0 + 16.0);
    assert!(layout.max_scroll() == 0.0, "1080p 不滚动");
    assert!(menu.available.contains_rect(layout.panel));
}

#[test]
fn pending_menu_scrolls_inside_720p_canvas() {
    // 720p：可用区高度 600，27 行放不下 → 面板钳到 600，滚轮滚到底。
    let mut menu = model(ContextMenuTarget::PendingDrawnShape);
    menu.available = egui::Rect::from_min_max(egui::pos2(248.0, 102.0), egui::pos2(1448.0, 702.0));
    menu.position = egui::pos2(600.0, 690.0);
    let (mut h, actions) = common::piano_menu_harness(menu);
    let top = common::menu_layout_of(&h);
    assert_eq!(top.panel.height(), 600.0);
    assert!(top.max_scroll() > 0.0, "27 行在 600px 内必须可滚动");
    assert_eq!(top.scroll(), 0.0);

    // 滚轮在面板内滚动到底。
    wheel(&mut h, top.panel.center(), 16);
    let scrolled = common::menu_layout_of(&h);
    assert!(
        (scrolled.scroll() - scrolled.max_scroll()).abs() < 0.01,
        "滚轮应把菜单滚到底：scroll={} max={}",
        scrolled.scroll(),
        scrolled.max_scroll()
    );

    // 滚动后才露出的末行可点击。
    common::raw_input_click(&mut h, common::menu_row_center(&scrolled, 26));
    assert_eq!(
        actions.borrow().last(),
        Some(&PianoRollContextMenuAction::ItemClicked(
            PianoRollContextMenuItem::ReturnToDrawer
        )),
        "滚动后的末行应可点击：{:?}",
        actions.borrow()
    );
}

#[test]
fn pending_menu_flips_inside_720p_canvas() {
    // 720p：靠近底边右键时翻到上方且不越界。
    let mut menu = model(ContextMenuTarget::PendingDrawnShape);
    menu.available = egui::Rect::from_min_max(egui::pos2(248.0, 102.0), egui::pos2(1448.0, 702.0));
    menu.position = egui::pos2(600.0, 690.0);
    let (h, _actions) = common::piano_menu_harness(menu);
    let layout = common::menu_layout_of(&h);
    assert!(
        layout.panel.top() >= menu.available.top(),
        "{:?} 越界",
        layout.panel
    );
    assert!(layout.panel.left() >= menu.available.left());
    assert!(layout.panel.bottom() <= menu.available.bottom());
}
