//! 左侧栏音轨列表：行点击 / 独奏点击 / 添加行点击 / 命中区占用。
//!
//! 真机回归点：音轨行原先只有 `Sense::hover()`，点行选不中音轨；添加行点击会
//! 同时被画布处理（一次点击加两条音轨）；独奏 `S` 一度只画文字没接命中
//! （点击退化为选择音轨）。三件事都在这里钉死。

mod common;

use std::sync::Arc;

use egui::{Event, PointerButton, Pos2, RawInput};
use egui_kittest::Harness;
use lumino_ui_egui::chrome::sidebar::{self, SidebarPanelAction};
use lumino_ui_egui::chrome::{
    SidebarGroup, SidebarMenuEntry, SidebarModel, SidebarPanel, SidebarTrackMenuModel, menu,
};
use lumino_ui_egui::icons::Icon;
use lumino_ui_egui::layout;

fn model() -> SidebarModel {
    SidebarModel {
        panel_visible: true,
        panel_width: 200.0,
        active_group: Some(SidebarGroup::PianoRoll),
        file_active: true,
        panel: SidebarPanel::Tracks,
        // ID 故意不是 0..n，验证回传的是音轨 ID 而不是下标。
        tracks: Arc::new(vec![
            common::sidebar_track(7, "A01", "Setup", false),
            common::sidebar_track(3, "A02", "Piano", true),
            common::sidebar_track(11, "A03", "Strings", false),
        ]),
        track_list_title: "音轨列表".to_owned(),
        add_track_label: "添加音轨".to_owned(),
        ..SidebarModel::default()
    }
}

fn row_center(index: usize) -> Pos2 {
    let top = layout::TRACK_LIST_HEADER_H + layout::TRACK_ROW_H * index as f32;
    Pos2::new(
        layout::ROUTE_BAR_W + 8.0 + 80.0,
        top + layout::TRACK_ROW_H / 2.0,
    )
}

/// 第 `index` 行右侧 `S` 的点击点（与绘制同源：行内容右边界再左移 5px）。
fn solo_center(index: usize) -> Pos2 {
    let top = layout::TRACK_LIST_HEADER_H + layout::TRACK_ROW_H * index as f32;
    let content_right = layout::ROUTE_BAR_W + (layout::SIDEBAR_PANEL_W - 6.0);
    let inner_right = content_right - 8.0 - (layout::TRACK_BUTTON_PAD_X + layout::TRACK_ROW_PAD);
    Pos2::new(inner_right - 5.0, top + layout::TRACK_ROW_H / 2.0)
}

#[test]
fn clicking_a_row_reports_its_track_id() {
    for (index, id) in [(0usize, 7usize), (1, 3), (2, 11)] {
        let (mut h, actions) = common::sidebar_harness(model());
        common::raw_input_click(&mut h, row_center(index));
        assert_eq!(
            actions.borrow().last(),
            Some(&SidebarPanelAction::SelectTrack(id)),
            "第 {index} 行应回传音轨 ID {id}（不是下标）"
        );
    }
}

#[test]
fn clicking_solo_reports_solo_toggle_for_its_track() {
    for (index, id) in [(0usize, 7usize), (1, 3), (2, 11)] {
        let (mut h, actions) = common::sidebar_harness(model());
        common::raw_input_click(&mut h, solo_center(index));
        assert_eq!(
            actions.borrow().as_slice(),
            &[SidebarPanelAction::TrackSoloToggled(id)],
            "点第 {index} 行的 S 应只回传独奏切换（音轨 {id}），不能变成选择"
        );
    }
}

#[test]
fn clicking_add_row_requests_one_track() {
    let (mut h, actions) = common::sidebar_harness(model());
    let top = layout::TRACK_LIST_HEADER_H + layout::TRACK_ROW_H * 3.0;
    common::raw_input_click(
        &mut h,
        Pos2::new(
            layout::ROUTE_BAR_W + 8.0 + 80.0,
            top + layout::TRACK_ADD_ROW_H / 2.0,
        ),
    );
    assert_eq!(
        actions.borrow().as_slice(),
        &[SidebarPanelAction::AddTrack],
        "点添加行必须**恰好**产生一次 AddTrack（否则会加两条音轨）"
    );
}

#[test]
fn rows_and_add_row_are_blocked_from_legacy() {
    let (h, _) = common::sidebar_harness(model());
    let blocked = menu::take_blocked(&h.ctx);
    assert!(
        blocked.iter().any(|r| r.contains(row_center(0))),
        "音轨行必须进入占用区"
    );
    let add_y =
        layout::TRACK_LIST_HEADER_H + layout::TRACK_ROW_H * 3.0 + layout::TRACK_ADD_ROW_H / 2.0;
    assert!(
        blocked
            .iter()
            .any(|r| r.contains(Pos2::new(layout::ROUTE_BAR_W + 80.0, add_y))),
        "添加行必须进入占用区"
    );
}

#[test]
fn right_click_opens_track_menu_and_blank_opens_panel_menu() {
    let right = |h: &mut Harness<'static>, pos: Pos2| {
        let mut input = RawInput::default();
        input.events.push(Event::PointerMoved(pos));
        input.events.push(Event::PointerButton {
            pos,
            button: PointerButton::Secondary,
            pressed: true,
            modifiers: Default::default(),
        });
        input.events.push(Event::PointerButton {
            pos,
            button: PointerButton::Secondary,
            pressed: false,
            modifiers: Default::default(),
        });
        *h.input_mut() = input;
        h.run();
    };

    // 行右键 → 打开该行菜单（带回音轨 ID）。
    let (mut h, actions) = common::sidebar_harness(model());
    right(&mut h, row_center(1));
    assert_eq!(
        actions.borrow().last(),
        Some(&sidebar::SidebarPanelAction::OpenTrackMenu(3)),
        "右键第 2 行应打开音轨 3 的菜单"
    );

    // 面板空白右键 → 打开面板菜单。
    let (mut h, actions) = common::sidebar_harness(model());
    right(&mut h, Pos2::new(layout::ROUTE_BAR_W + 40.0, 400.0));
    assert_eq!(
        actions.borrow().last(),
        Some(&sidebar::SidebarPanelAction::OpenPanelMenu),
        "右键空白应打开面板菜单"
    );
}

/// 菜单已打开（目标为音轨 3）时在别行继续右键：必须按新行重开（换目标），
/// 新落点由宿主按本次光标重新快照。回归门禁：打开态门禁会吞掉这次右键。
#[test]
fn right_click_while_track_menu_open_retargets_to_new_row() {
    let mut model = model();
    model.context_menu = Some(SidebarTrackMenuModel {
        track_id: 3,
        pos: Some(row_center(1)),
        entries: vec![SidebarMenuEntry {
            icon: Icon::ContextMenuDelete,
            label: "删除".to_owned(),
        }],
    });
    let (mut h, actions) = common::sidebar_harness(model);
    let target = row_center(0);
    let mut input = RawInput::default();
    input.events.push(Event::PointerMoved(target));
    input.events.push(Event::PointerButton {
        pos: target,
        button: PointerButton::Secondary,
        pressed: true,
        modifiers: Default::default(),
    });
    input.events.push(Event::PointerButton {
        pos: target,
        button: PointerButton::Secondary,
        pressed: false,
        modifiers: Default::default(),
    });
    *h.input_mut() = input;
    h.run();
    assert_eq!(
        actions.borrow().last(),
        Some(&sidebar::SidebarPanelAction::OpenTrackMenu(7)),
        "菜单打开时右键第 1 行应按新行（音轨 7）重开，实际：{:?}",
        actions.borrow()
    );
}

#[test]
fn dragging_a_row_reports_reorder_start_move_and_end() {
    let (mut h, actions) = common::sidebar_harness(model());
    let start = row_center(0);
    let mut input = RawInput::default();
    input.events.push(Event::PointerMoved(start));
    input.events.push(Event::PointerButton {
        pos: start,
        button: PointerButton::Primary,
        pressed: true,
        modifiers: Default::default(),
    });
    *h.input_mut() = input;
    h.run();

    // 逐步下移到第 3 行以下（越过 egui 的拖拽阈值并给出插入位）。
    for step in 1..=8 {
        let y = start.y + step as f32 * 14.0;
        let mut input = RawInput::default();
        input
            .events
            .push(Event::PointerMoved(Pos2::new(start.x, y)));
        *h.input_mut() = input;
        h.run();
    }
    let target = Pos2::new(start.x, row_center(2).y + 30.0);
    let mut input = RawInput::default();
    input.events.push(Event::PointerButton {
        pos: target,
        button: PointerButton::Primary,
        pressed: false,
        modifiers: Default::default(),
    });
    *h.input_mut() = input;
    h.run();

    let got = actions.borrow();
    assert!(
        got.iter()
            .any(|a| matches!(a, sidebar::SidebarPanelAction::ReorderStarted(7))),
        "应回传 ReorderStarted(7)：{got:?}"
    );
    assert!(
        got.iter().any(|a| matches!(
            a,
            sidebar::SidebarPanelAction::ReorderEnded { index } if *index >= 2
        )),
        "应回传最终插入下标（≥2）：{got:?}"
    );
    assert!(
        got.iter().any(|a| matches!(
            a,
            sidebar::SidebarPanelAction::ReorderMoved { index } if *index >= 2
        )),
        "拖拽中应回传插入位置：{got:?}"
    );
}

#[test]
fn blank_area_of_panel_yields_no_action() {
    let (mut h, actions) = common::sidebar_harness(SidebarModel {
        panel: SidebarPanel::Blank,
        ..model()
    });
    common::raw_input_click(&mut h, Pos2::new(layout::ROUTE_BAR_W + 80.0, 300.0));
    assert!(actions.borrow().is_empty(), "空白面板不应产生动作");
}
