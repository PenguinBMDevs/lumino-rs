//! 事件列表右键菜单：打开态继续右键重开 + 落点锚定（与钢琴卷帘一致）。
//!
//! 独立子模块：父文件 `right_sidebar_bands.rs` 已贴测试文件 800 行上限，
//! 本文件经 `mod event_list_menu_reopen` 复用父级 harness 与模型工厂。

use super::*;

/// 菜单已打开时在别行（行右侧、菜单面板之外）继续右键：必须按新行重开
/// （载荷换成新行音符），且不得触发行跳转。回归门禁：打开态曾直接跳过
/// 整行命中收集，副键被吞、菜单停在旧位置旧目标。
#[test]
fn event_list_secondary_click_while_menu_open_reopens() {
    let mut model = event_list_model();
    model.context_menu = Some(event_list_context_menu_model());
    let (mut harness, actions) = harness(event_list_chrome(model));
    let row = event_list_row_rect(&harness, 2);
    let target = egui::pos2(row.right() - 12.0, row.center().y);
    secondary_click(&mut harness, target);
    let borrowed = actions.borrow().clone();
    let Some(RightSidebarAction::EventListContextMenuOpened {
        notes,
        tick,
        track,
        note,
        ..
    }) = borrowed.last()
    else {
        panic!("菜单打开时右键别行应重开，实际动作: {borrowed:?}");
    };
    assert_eq!((*tick, *track), (1920, Some(1)), "锚点应换成新右键行");
    assert_eq!(notes.len(), 1, "载荷应为新行自身音符");
    assert_eq!(notes[0].note.key, 64);
    assert_eq!(note.map(|n| n.key), Some(64));
    assert!(
        !borrowed
            .iter()
            .any(|a| matches!(a, RightSidebarAction::EventListRowClicked { .. })),
        "打开态右键不得触发行跳转"
    );
}

/// 落点统一口径：面板左上角 = 行区 body 原点 + 快照坐标 + 东南 16px。
/// body 相对整面板原点为 (+8, +30)（内边距 + 顶栏），快照为 (8, 8)：
/// 相对可用区（整面板）原点应为 (+32, +54)。回归门禁：绘制曾误用整面板
/// 原点作基，菜单落在光标西北侧 30px。
#[test]
fn event_list_context_menu_panel_anchors_southeast_of_cursor() {
    let mut model = event_list_model();
    model.context_menu = Some(event_list_context_menu_model());
    let (harness, _actions) = harness(event_list_chrome(model));
    let backdrop =
        lumino_ui_egui::chrome::right_panel::rect(&harness.ctx, "event-list:ctx:backdrop")
            .expect("应记录可用区");
    let delete =
        lumino_ui_egui::chrome::right_panel::rect(&harness.ctx, "event-list:ctx:item:delete")
            .expect("应记录菜单删除项矩形");
    let blocked = lumino_ui_egui::chrome::menu::take_blocked(&harness.ctx);
    let panel = blocked
        .iter()
        .find(|r| r.width() < backdrop.width() && r.contains(delete.center()))
        .expect("占用表应含菜单面板矩形");
    assert_eq!(
        panel.min,
        egui::pos2(backdrop.left() + 32.0, backdrop.top() + 54.0),
        "菜单面板应落在光标东南 16px（body 基 + 快照 + OFFSET）"
    );
}

/// 菜单打开态：点条目回传条目动作；点菜单外背板回传关闭动作。
/// （自父文件迁入：父文件贴 800 行上限，菜单用例统一在本子模块续写。）
#[test]
fn event_list_context_menu_item_and_backdrop_dispatch() {
    let mut model = event_list_model();
    model.context_menu = Some(event_list_context_menu_model());
    let (mut harness, actions) = harness(event_list_chrome(model));
    let item =
        lumino_ui_egui::chrome::right_panel::rect(&harness.ctx, "event-list:ctx:item:delete")
            .expect("应记录菜单删除项矩形");
    click(&mut harness, item.center());
    assert_eq!(
        actions.borrow().last(),
        Some(&RightSidebarAction::EventListContextMenuItemClicked(
            EventListMenuItemKind::Delete
        )),
        "点击删除项应回传条目动作"
    );
    let panel =
        lumino_ui_egui::chrome::right_panel::panel_rect(&harness.ctx).expect("应记录面板矩形");
    click(
        &mut harness,
        egui::pos2(panel.max.x - 6.0, panel.max.y - 6.0),
    );
    assert_eq!(
        actions.borrow().last(),
        Some(&RightSidebarAction::EventListContextMenuClosed),
        "点击菜单外背板应回传关闭动作"
    );
}

/// 带「插入」父项的事件列表模型（子项工厂与生产快照同构，本轮仅入口）。
fn insert_menu_model() -> EventListPanelModel {
    let leaf = |kind, label: &str| EventListMenuItemModel {
        kind,
        label: label.to_owned(),
        enabled: true,
        hint: String::new(),
        submenu: Vec::new(),
    };
    let mut model = event_list_model();
    let mut menu = event_list_context_menu_model();
    menu.items.insert(
        2,
        EventListMenuItemModel {
            kind: EventListMenuItemKind::Insert,
            label: "插入".to_owned(),
            enabled: true,
            hint: String::new(),
            submenu: vec![
                leaf(EventListMenuItemKind::InsertBefore, "在前方插入"),
                leaf(EventListMenuItemKind::InsertAfter, "在后方插入"),
            ],
        },
    );
    model.context_menu = Some(menu);
    model
}

fn ctx_rect(harness: &egui_kittest::Harness<'static>, key: &str) -> Option<egui::Rect> {
    lumino_ui_egui::chrome::right_panel::rect(&harness.ctx, key)
}

/// 悬停展开：未悬停时子项不渲染；悬停父项同帧展开（贴右、零缝两子项）。
#[test]
fn event_list_insert_submenu_hover_expands() {
    let (mut harness, _actions) = harness(event_list_chrome(insert_menu_model()));
    let insert_row = ctx_rect(&harness, "event-list:ctx:item:insert").expect("应记录插入父项矩形");
    assert!(
        ctx_rect(&harness, "event-list:ctx:item:insert-before").is_none(),
        "未悬停/点击父项时子菜单不得展开"
    );
    move_to(&mut harness, insert_row.center());
    let before = ctx_rect(&harness, "event-list:ctx:item:insert-before").expect("悬停应展开子菜单");
    let after = ctx_rect(&harness, "event-list:ctx:item:insert-after").expect("应含在后方插入子项");
    // 本 harness 事件面板窄（可用区 ≈194）：子面板放不下于任一侧时按几何
    // 规则钳入空间大的一侧（见 geometry 单测三态）。此处只锁集成契约：
    // 子项完整落在可用区内；精确贴边由几何纯函数单测负责。
    let backdrop = ctx_rect(&harness, "event-list:ctx:backdrop").expect("应记录可用区");
    assert!(
        backdrop.contains_rect(before) && backdrop.contains_rect(after),
        "子项须完整落在可用区内，backdrop={backdrop:?} before={before:?} after={after:?}"
    );
    assert_eq!(
        before.top() - insert_row.top(),
        8.0,
        "子项首行应与父行同高对齐（仅差面板内边距）"
    );
    assert_eq!(after.top() - before.bottom(), 0.0, "子项行间应零缝连续");
}

/// 子项点击：回传专属插入动作（Before），不走条目点击通道。
#[test]
fn event_list_insert_submenu_child_click_dispatches_before() {
    use lumino_ui_egui::chrome::EventListInsertPosition;
    let (mut harness, actions) = harness(event_list_chrome(insert_menu_model()));
    let insert_row = ctx_rect(&harness, "event-list:ctx:item:insert").expect("应记录插入父项矩形");
    move_to(&mut harness, insert_row.center());
    let before = ctx_rect(&harness, "event-list:ctx:item:insert-before").expect("悬停应展开子菜单");
    click(&mut harness, before.center());
    assert_eq!(
        actions.borrow().last(),
        Some(&RightSidebarAction::EventListContextMenuInsertClicked(
            EventListInsertPosition::Before
        )),
        "点击在前方插入应回传专属插入动作"
    );
}

/// 键盘路径：↓↓ 到「插入」父项、Enter 只展开（不回传动作），子菜单内
/// ↓ 到「在后方插入」再 Enter → 回传 InsertClicked(After)。
#[test]
fn event_list_insert_submenu_keyboard_flow_dispatches_after() {
    use lumino_ui_egui::chrome::EventListInsertPosition;
    let (mut harness, actions) = harness(event_list_chrome(insert_menu_model()));
    press_key(&mut harness, egui::Key::ArrowDown);
    press_key(&mut harness, egui::Key::ArrowDown);
    press_key(&mut harness, egui::Key::Enter);
    assert!(
        ctx_rect(&harness, "event-list:ctx:item:insert-after").is_some(),
        "Enter 于父项应展开子菜单"
    );
    assert!(
        actions.borrow().is_empty(),
        "展开本身不得回传任何动作，实际: {:?}",
        actions.borrow()
    );
    press_key(&mut harness, egui::Key::ArrowDown);
    press_key(&mut harness, egui::Key::Enter);
    assert_eq!(
        actions.borrow().last(),
        Some(&RightSidebarAction::EventListContextMenuInsertClicked(
            EventListInsertPosition::After
        )),
        "子菜单内 Enter 应回传在后方插入"
    );
}
