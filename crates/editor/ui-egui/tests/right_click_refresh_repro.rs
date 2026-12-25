//! 回归：右键按下被刷新帧抢先结算时不得丢事件。
//!
//! 真实时序口径：harness step_dt=1/60，`step()` 单步进帧（对齐生产 about_to_wait 补帧）。
//! 生产链：Press(R) → about_to_wait 刷新帧抢先把「仅按下」喂给 egui → Release(R) 后到的帧才结算松开。
//! 旧实现认松开帧 `secondary_clicked`：跨帧点击须满足 egui 漂移（6pt）/时长（0.8s）门槛，
//! 持键漂移或长持即丢右键，音轨行还会转成排序拖拽。修复后右键认按下帧（与画布同口径）。

mod common;

use std::sync::Arc;

use egui::{Event, PointerButton, Pos2, RawInput};
use lumino_ui_egui::chrome::sidebar::SidebarPanelAction;
use lumino_ui_egui::chrome::{SidebarGroup, SidebarModel, SidebarPanel};
use lumino_ui_egui::layout;

fn model() -> SidebarModel {
    SidebarModel {
        panel_visible: true,
        panel_width: 200.0,
        active_group: Some(SidebarGroup::PianoRoll),
        file_active: true,
        panel: SidebarPanel::Tracks,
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

/// 1/60 步长的单步 harness：每 `step()` 恰一帧，与生产刷新帧同口径。
fn harness() -> (
    egui_kittest::Harness<'static>,
    std::rc::Rc<std::cell::RefCell<Vec<SidebarPanelAction>>>,
) {
    let actions = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let actions_w = actions.clone();
    let model = model();
    let mut icons = lumino_ui_egui::icons::IconCache::default();
    let mut harness = egui_kittest::Harness::builder()
        .with_size(egui::vec2(layout::SIDEBAR_W, 600.0))
        .with_accessibility_check(false)
        .with_step_dt(1.0 / 60.0)
        .build_ui(move |ui| {
            lumino_ui_egui::fonts::install(ui.ctx());
            lumino_ui_egui::chrome::sidebar::show_model(ui, &model, &mut icons);
            if let Some(action) = lumino_ui_egui::chrome::sidebar::take_action(ui.ctx()) {
                actions_w.borrow_mut().push(action);
            }
        });
    // 稳定首帧：让行矩形进入命中栈（生产里是长期运行的界面）。
    harness.run();
    (harness, actions)
}

fn step_with(h: &mut egui_kittest::Harness<'static>, events: Vec<Event>) {
    *h.input_mut() = RawInput {
        events,
        ..Default::default()
    };
    h.step();
}

fn secondary(pos: Pos2, pressed: bool) -> Event {
    Event::PointerButton {
        pos,
        button: PointerButton::Secondary,
        pressed,
        modifiers: Default::default(),
    }
}

fn opened(actions: &[SidebarPanelAction]) -> bool {
    actions
        .iter()
        .any(|a| matches!(a, SidebarPanelAction::OpenTrackMenu(3)))
}

/// 对照组：按下+松开同一帧（空闲期 flush-on-release 口径）。
#[test]
fn repro_same_frame_secondary_click() {
    let (mut h, actions) = harness();
    let pos = row_center(1);
    step_with(
        &mut h,
        vec![
            Event::PointerMoved(pos),
            secondary(pos, true),
            secondary(pos, false),
        ],
    );
    assert!(
        opened(&actions.borrow()),
        "同帧右键应开菜单，实际：{:?}",
        actions.borrow()
    );
}

/// 刷新帧抢先：按下单独成帧，松开下一帧（播放期about_to_wait补帧口径）。
#[test]
fn repro_cross_frame_secondary_click() {
    let (mut h, actions) = harness();
    let pos = row_center(1);
    step_with(&mut h, vec![Event::PointerMoved(pos), secondary(pos, true)]);
    step_with(&mut h, vec![secondary(pos, false)]);
    assert!(
        opened(&actions.borrow()),
        "跨帧右键应开菜单，实际：{:?}",
        actions.borrow()
    );
}

/// 按下后插入 9 个空刷新帧（持键 150ms，播放期连续补帧）。
#[test]
fn repro_cross_frame_with_refresh_frames_between() {
    let (mut h, actions) = harness();
    let pos = row_center(1);
    step_with(&mut h, vec![Event::PointerMoved(pos), secondary(pos, true)]);
    for _ in 0..9 {
        step_with(&mut h, vec![]);
    }
    step_with(&mut h, vec![secondary(pos, false)]);
    assert!(
        opened(&actions.borrow()),
        "插入刷新帧后仍应开菜单，实际：{:?}",
        actions.borrow()
    );
}

/// 持键期间指针漂移两帧（真人右键按压常伴随 2~3mm 手漂；egui max_click_dist=6pt）。
/// 回归门禁：漂移不得吞掉右键，更不得转成排序拖拽。
#[test]
fn repro_cross_frame_with_moves_between() {
    let (mut h, actions) = harness();
    let pos = row_center(1);
    step_with(&mut h, vec![Event::PointerMoved(pos), secondary(pos, true)]);
    step_with(
        &mut h,
        vec![Event::PointerMoved(Pos2::new(pos.x + 4.0, pos.y))],
    );
    step_with(
        &mut h,
        vec![Event::PointerMoved(Pos2::new(pos.x + 8.0, pos.y))],
    );
    step_with(&mut h, vec![secondary(pos, false)]);
    assert!(
        opened(&actions.borrow()),
        "漂移后仍应开菜单，实际：{:?}",
        actions.borrow()
    );
    assert!(
        !actions.borrow().iter().any(|a| matches!(
            a,
            SidebarPanelAction::ReorderStarted(_) | SidebarPanelAction::ReorderEnded { .. }
        )),
        "副键不得转成排序拖拽，实际：{:?}",
        actions.borrow()
    );
}

/// 持键超过 egui max_click_duration（0.8s）松开：按下帧判定不受时长门槛约束。
#[test]
fn repro_long_hold_then_release_still_opens() {
    let (mut h, actions) = harness();
    let pos = row_center(1);
    step_with(&mut h, vec![Event::PointerMoved(pos), secondary(pos, true)]);
    for _ in 0..60 {
        step_with(&mut h, vec![]);
    }
    step_with(&mut h, vec![secondary(pos, false)]);
    assert!(
        opened(&actions.borrow()),
        "长持后仍应开菜单，实际：{:?}",
        actions.borrow()
    );
}

/// 面板空白右键：刷新帧抢先结算按下 + 持键漂移后仍应开面板菜单，
/// 且不得被行右键同时触发（双发回归）。
#[test]
fn repro_blank_secondary_press_with_drift_opens_panel_menu_only() {
    let (mut h, actions) = harness();
    let pos = Pos2::new(layout::ROUTE_BAR_W + 40.0, 400.0);
    step_with(&mut h, vec![Event::PointerMoved(pos), secondary(pos, true)]);
    step_with(
        &mut h,
        vec![Event::PointerMoved(Pos2::new(pos.x + 8.0, pos.y))],
    );
    step_with(&mut h, vec![secondary(pos, false)]);
    assert_eq!(
        actions.borrow().as_slice(),
        &[SidebarPanelAction::OpenPanelMenu],
        "空白右键漂移后应只开面板菜单，实际：{:?}",
        actions.borrow()
    );
}
