//! 左侧栏右键菜单：菜单项点击 / 背景关闭 / 占用登记。
//!
//! 形态为模板文字行式（实测宽）：落点为光标快照东南 16px（与钢琴卷帘一致），
//! 条目矩形以模板记录键为准（`sidebar-track-menu:item:{i}` 等）。

mod common;

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use common::raw_input_click as click;
use egui::{Event, Pos2, RawInput};
use egui_kittest::Harness;
use lumino_ui_egui::chrome::sidebar::{self, SidebarMenuAction};
use lumino_ui_egui::chrome::{
    SidebarGroup, SidebarMenuEntry, SidebarModel, SidebarPanel, SidebarPanelMenuModel,
    SidebarTrack, SidebarTrackMenuModel, menu,
};
use lumino_ui_egui::icons::Icon;
use lumino_ui_egui::layout;

fn track(id: usize, label: &str, name: &str) -> SidebarTrack {
    SidebarTrack {
        id,
        label: label.to_owned(),
        name: name.to_owned(),
        color: None,
        selected: id == 3,
        conductor: false,
        soloed: false,
        renaming: false,
        rename_buffer: String::new(),
    }
}

fn entries() -> Vec<SidebarMenuEntry> {
    [
        Icon::ContextMenuDelete,
        Icon::PencilOutline,
        Icon::ContextMenuColorPalette,
        Icon::ContextMenuChannel,
        Icon::ContextMenuPort,
    ]
    .into_iter()
    .map(|icon| SidebarMenuEntry {
        icon,
        label: "菜单项".to_owned(),
    })
    .collect()
}

fn base() -> SidebarModel {
    SidebarModel {
        panel_visible: true,
        panel_width: 200.0,
        active_group: Some(SidebarGroup::PianoRoll),
        file_active: true,
        panel: SidebarPanel::Tracks,
        tracks: Arc::new(vec![track(7, "A01", "Setup"), track(3, "A02", "Piano")]),
        track_list_title: "音轨列表".to_owned(),
        add_track_label: "添加音轨".to_owned(),
        ..SidebarModel::default()
    }
}

fn harness(model: SidebarModel) -> (Harness<'static>, Rc<RefCell<Vec<SidebarMenuAction>>>) {
    let actions = Rc::new(RefCell::new(Vec::new()));
    let actions_w = actions.clone();
    let mut icons = lumino_ui_egui::icons::IconCache::default();
    let mut harness = Harness::builder()
        .with_size(egui::vec2(layout::SIDEBAR_W, 600.0))
        .with_accessibility_check(false)
        .build_ui(move |ui| {
            lumino_ui_egui::fonts::install(ui.ctx());
            sidebar::show_model(ui, &model, &mut icons);
            if let Some(action) = sidebar::take_menu_action(ui.ctx()) {
                actions_w.borrow_mut().push(action);
            }
        });
    harness.run();
    (harness, actions)
}

/// 条目矩形中心（模板记录键；文字行实测宽以记录为准，不再手算几何）。
fn item_center(h: &Harness<'static>, key: &str) -> Pos2 {
    lumino_ui_egui::chrome::right_panel::rect(&h.ctx, key)
        .expect("应记录菜单条目矩形")
        .center()
}

#[test]
fn clicking_track_menu_item_reports_track_and_index() {
    for index in 0..5 {
        let (mut h, actions) = harness(SidebarModel {
            context_menu: Some(SidebarTrackMenuModel {
                track_id: 3,
                pos: Some(Pos2::new(90.0, 110.0)),
                entries: entries(),
            }),
            ..base()
        });
        let target = item_center(&h, &format!("sidebar-track-menu:item:{index}"));
        click(&mut h, target);
        assert_eq!(
            actions.borrow().last(),
            Some(&SidebarMenuAction::TrackItem { track_id: 3, index }),
            "第 {index} 项应回传目标音轨与下标"
        );
    }
}

#[test]
fn clicking_outside_track_menu_closes_it() {
    let (mut h, actions) = harness(SidebarModel {
        context_menu: Some(SidebarTrackMenuModel {
            track_id: 3,
            pos: Some(Pos2::new(90.0, 110.0)),
            entries: entries(),
        }),
        ..base()
    });
    click(&mut h, Pos2::new(layout::ROUTE_BAR_W + 20.0, 500.0));
    assert_eq!(
        actions.borrow().last(),
        Some(&SidebarMenuAction::CloseTrackMenu),
        "点面板空白应关闭音轨菜单"
    );
}

#[test]
fn panel_menu_item_and_close() {
    let model = SidebarModel {
        panel_menu: Some(SidebarPanelMenuModel {
            pos: egui::pos2(100.0, 120.0),
            entries: entries()[..1].to_vec(),
        }),
        ..base()
    };
    let (mut h, actions) = harness(model.clone());
    let target = item_center(&h, "sidebar-panel-menu:item:0");
    click(&mut h, target);
    assert_eq!(
        actions.borrow().last(),
        Some(&SidebarMenuAction::PanelItem(0))
    );

    let (mut h, actions) = harness(model);
    click(&mut h, Pos2::new(layout::ROUTE_BAR_W + 20.0, 500.0));
    assert_eq!(
        actions.borrow().last(),
        Some(&SidebarMenuAction::ClosePanelMenu)
    );
}

#[test]
fn escape_closes_track_menu() {
    let (mut h, actions) = harness(SidebarModel {
        context_menu: Some(SidebarTrackMenuModel {
            track_id: 3,
            pos: Some(Pos2::new(90.0, 110.0)),
            entries: entries(),
        }),
        ..base()
    });
    *h.input_mut() = RawInput {
        events: vec![Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        }],
        ..Default::default()
    };
    h.run();
    assert_eq!(
        actions.borrow().last(),
        Some(&SidebarMenuAction::CloseTrackMenu),
        "Esc 应关闭音轨菜单"
    );
}

/// 模板内置重开（适配器零改动受益）：菜单打开时在面板本体上再次右键，
/// 菜单移到本次光标东南原地重开，不产生条目/关闭动作。
/// 回归门禁：此前只有面板外右键能经行命中换行重开，面板上右键无反应。
#[test]
fn secondary_click_on_track_panel_reopens_at_cursor() {
    let (mut h, actions) = harness(SidebarModel {
        context_menu: Some(SidebarTrackMenuModel {
            track_id: 3,
            pos: Some(Pos2::new(90.0, 110.0)),
            entries: entries(),
        }),
        ..base()
    });
    // 面板内边距角（避开条目行命中区本身）：面板范围 x106.., y126..。
    let on_panel = Pos2::new(110.0, 130.0);
    let mut input = RawInput::default();
    input.events.push(Event::PointerMoved(on_panel));
    input.events.push(Event::PointerButton {
        pos: on_panel,
        button: egui::PointerButton::Secondary,
        pressed: true,
        modifiers: Default::default(),
    });
    input.events.push(Event::PointerButton {
        pos: on_panel,
        button: egui::PointerButton::Secondary,
        pressed: false,
        modifiers: Default::default(),
    });
    *h.input_mut() = input;
    h.run();
    assert!(
        actions.borrow().is_empty(),
        "模板内置重开不得产生条目/关闭动作：{:?}",
        actions.borrow()
    );
    let expected = Pos2::new(110.0 + 16.0, 130.0 + 16.0);
    let blocked = menu::take_blocked(&h.ctx);
    assert!(
        blocked.iter().any(|r| r.min == expected),
        "面板应重开到光标东南 16px {expected:?}，占用表: {blocked:?}"
    );
}

/// 菜单本体必须被 egui 的**图层**独占，并且**同步登记占用表**。
///
/// `layer_id_at` 是稳定态的主判定；但 `Area` 第一次出现的帧是 sizing pass
/// （`interactable == false`），图层命中不到——只依赖图层会留下「打开首帧
/// 点击穿透」的窗口。因此登记表是首帧兜底，两份数据必须同时存在。
#[test]
fn menu_rect_is_owned_by_foreground_layer() {
    let (h, _) = harness(SidebarModel {
        context_menu: Some(SidebarTrackMenuModel {
            track_id: 3,
            pos: Some(Pos2::new(90.0, 110.0)),
            entries: entries(),
        }),
        ..base()
    });
    let probe = item_center(&h, "sidebar-track-menu:item:0");
    let layer = h.ctx.layer_id_at(probe).expect("菜单图层应存在");
    assert_ne!(
        layer.order,
        egui::Order::Background,
        "菜单本体必须由独立图层独占命中（否则同一次点击会穿透到画布）"
    );
    // 首帧兜底：图层的 sizing pass 期间 `layer_id_at` 不可用，占用表必须顶上。
    let blocked = menu::take_blocked(&h.ctx);
    assert!(
        blocked.iter().any(|r| r.contains(probe)),
        "菜单必须登记占用表，否则 Area 首帧会漏点击"
    );
    // 落点统一口径：面板左上角 = 光标快照 + 东南 16px（与钢琴卷帘一致）。
    assert!(
        blocked
            .iter()
            .any(|r| r.min == Pos2::new(90.0 + 16.0, 110.0 + 16.0)),
        "菜单面板应锚在光标东南 16px，占用表: {blocked:?}"
    );
}
