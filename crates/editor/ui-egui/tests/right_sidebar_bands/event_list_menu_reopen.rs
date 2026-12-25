//! 事件列表右键菜单与行编辑：打开态继续右键重开、落点锚定（与钢琴卷帘一致）、
//! 类型格单击改型选择器与详情格双击编辑。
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

/// 与父级 `harness` 同构但步长 5ms（双击窗口 300ms 内保两次点击，标题栏用例同法）。
fn harness_fast(
    model: ChromeModel,
) -> (
    egui_kittest::Harness<'static>,
    std::rc::Rc<std::cell::RefCell<Vec<RightSidebarAction>>>,
) {
    let actions = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let actions_w = actions.clone();
    let mut icons = lumino_ui_egui::icons::IconCache::default();
    let mut harness = egui_kittest::Harness::builder()
        .with_size(egui::vec2(1600.0, 900.0))
        .with_step_dt(0.005)
        .with_accessibility_check(false)
        .build_ui(move |ui| {
            lumino_ui_egui::chrome::show_bands(ui, &model, &mut icons);
            if let Some(action) = lumino_ui_egui::chrome::right_panel::take_action(ui.ctx()) {
                actions_w.borrow_mut().push(action);
            }
        });
    harness.run();
    (harness, actions)
}

/// 可编辑音符行模型（首行改造成三格可编辑 + 行引用/锚，供行编辑用例）。
fn editable_note_model() -> EventListPanelModel {
    use lumino_ui_egui::chrome::{
        EventListDetailField, EventListEditableKind, EventListRowAnchorModel, EventListRowRef,
    };
    let mut model = event_list_model();
    let note = model.rows[0].note.expect("首行应为音符行");
    let cell = |text: &str, field: EventListDetailField, max: i32| EventListDetailCellModel {
        label: match field {
            EventListDetailField::Key => "key".to_owned(),
            EventListDetailField::Velocity => "vel".to_owned(),
            _ => "gate".to_owned(),
        },
        text: text.to_owned(),
        field: Some(field),
        min: 0,
        max,
    };
    model.rows[0].cells = vec![
        cell("60", EventListDetailField::Key, 127),
        cell("100", EventListDetailField::Velocity, 127),
        cell("384", EventListDetailField::Gate, i32::MAX),
    ];
    model.rows[0].editable_kind = Some(EventListEditableKind::Note);
    model.rows[0].allow_bend = true;
    model.rows[0].row_ref = EventListRowRef::Note { track: 1, note };
    model.rows[0].anchor = EventListRowAnchorModel {
        tick: 384,
        track: Some(1),
        channel: 0,
        kind_rank: 0,
        secondary: 60,
        duration: 384,
    };
    model
}

/// 单击类型格：打开类型选择器（音符/CC/Bend），点 CC 回传改型动作且不跳转。
#[test]
fn event_list_kind_click_opens_selector_dispatches_cc() {
    use lumino_ui_egui::chrome::{EventListEditableKind, EventListRowRef};
    let (mut harness, actions) = harness(event_list_chrome(editable_note_model()));
    let kind = ctx_rect(&harness, "event-list:row:0:kind").expect("应记录类型格矩形");
    click(&mut harness, kind.center());
    harness.run();
    let cc = ctx_rect(&harness, "event-list:type-select:item:cc").expect("单击类型格应打开选择器");
    let bend =
        ctx_rect(&harness, "event-list:type-select:item:bend").expect("普通轨选择器应含 Bend 项");
    assert!(bend.top() > cc.top(), "选择器项序应为音符/CC/Bend");
    click(&mut harness, cc.center());
    let borrowed = actions.borrow().clone();
    let Some(RightSidebarAction::EventListRowTypeChanged { target, to, .. }) = borrowed.last()
    else {
        panic!("点 CC 应回传改型动作，实际: {borrowed:?}");
    };
    assert_eq!(*to, EventListEditableKind::Cc, "应回传改为 CC");
    assert!(
        matches!(target, EventListRowRef::Note { .. }),
        "目标应为原音符行"
    );
    assert!(
        !borrowed
            .iter()
            .any(|a| matches!(a, RightSidebarAction::EventListRowClicked { .. })),
        "类型格单击不得触发行跳转"
    );
}

/// 双击详情 key 格进输入：键入数字后 Enter 提交（UI 钳制到格上限 127）。
#[test]
fn event_list_detail_double_click_edits_key_cell() {
    use lumino_ui_egui::chrome::EventListDetailField;
    let (mut harness, actions) = harness_fast(event_list_chrome(editable_note_model()));
    let cell = ctx_rect(&harness, "event-list:row:0:cell:0").expect("应记录 key 格矩形");
    click(&mut harness, cell.center());
    click(&mut harness, cell.center());
    harness.run();
    assert!(
        ctx_rect(&harness, "event-list:row:0:cell-edit").is_some(),
        "双击详情格应进入行内编辑（编辑器矩形未出现）"
    );
    for _ in 0..3 {
        harness
            .input_mut()
            .events
            .push(egui::Event::Text("9".to_owned()));
        harness.run();
    }
    press_key(&mut harness, egui::Key::Enter);
    let borrowed = actions.borrow().clone();
    let Some(RightSidebarAction::EventListDetailCellEdited { field, value, .. }) = borrowed.last()
    else {
        panic!("Enter 应提交改格动作，实际: {borrowed:?}");
    };
    assert_eq!(*field, EventListDetailField::Key, "应提交 key 格");
    assert_eq!(*value, 127, "键入 6099 应被格上限钳为 127");
}

/// 可编辑 CC 行模型（首行改造成 CC 号/值两格 + 三角入口）。
fn cc_editable_model() -> EventListPanelModel {
    use lumino_ui_egui::chrome::{
        EventListDetailField, EventListEditableKind, EventListRowAnchorModel, EventListRowRef,
    };
    let mut model = event_list_model();
    let cell = |label: &str, text: &str, field: EventListDetailField| EventListDetailCellModel {
        label: label.to_owned(),
        text: text.to_owned(),
        field: Some(field),
        min: 0,
        max: 127,
    };
    model.rows[0].kind = "CC".to_owned();
    model.rows[0].cells = vec![
        cell("CC", "7", EventListDetailField::CcNumber),
        cell("val", "64", EventListDetailField::CcValue),
    ];
    model.rows[0].note = None;
    model.rows[0].editable_kind = Some(EventListEditableKind::Cc);
    model.rows[0].allow_bend = true;
    model.rows[0].row_ref = EventListRowRef::Cc {
        track: 1,
        channel: 0,
        tick: 384,
        controller: 7,
        value: 64,
    };
    model.rows[0].anchor = EventListRowAnchorModel {
        tick: 384,
        track: Some(1),
        channel: 0,
        kind_rank: 1,
        secondary: 64,
        duration: 0,
    };
    model
}

/// CC 号格三角：点击展开 CC 选择菜单（紧凑弹层），点 CC3 回传改号动作。
/// 选视口内完全可见的 CC3（CC7 中心落在 220 高视口裁剪边外，egui 不算命中）。
#[test]
fn event_list_cc_triangle_opens_menu_and_dispatches_number() {
    use lumino_ui_egui::chrome::EventListDetailField;
    let (mut harness, actions) = harness(event_list_chrome(cc_editable_model()));
    let tri = ctx_rect(&harness, "event-list:row:0:cell-tri").expect("CC 号格应有三角入口矩形");
    assert!(
        ctx_rect(&harness, "event-list:cc-menu:panel").is_none(),
        "未点击三角时菜单不应出现"
    );
    click(&mut harness, tri.center());
    let panel = ctx_rect(&harness, "event-list:cc-menu:panel").expect("点击三角应展开 CC 菜单");
    assert!(
        panel.width() <= 224.0 && panel.height() <= 228.0,
        "弹层应为力度面板式紧凑尺寸，实际 {panel:?}"
    );
    // 跑两帧让 Area 度过 sizing pass（弹层矩形稳定后 item 坐标才准）。
    harness.run();
    harness.run();
    let item = ctx_rect(&harness, "event-list:cc-menu:item:3").expect("菜单应含 CC3 项");
    move_to(&mut harness, item.center());
    click(&mut harness, item.center());
    let borrowed = actions.borrow().clone();
    let Some(RightSidebarAction::EventListDetailCellEdited { field, value, .. }) = borrowed.last()
    else {
        panic!("点 CC3 应回传改号动作，实际: {borrowed:?}");
    };
    assert_eq!(
        (*field, *value),
        (EventListDetailField::CcNumber, 3),
        "应回传 CcNumber=3"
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
