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
