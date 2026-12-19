//! 滚动条（egui）：拖拽滑块滚动、点击轨道跳转、边缘拖拽缩放。

use std::cell::RefCell;
use std::rc::Rc;

use egui_kittest::Harness;
use lumino_ui_egui::scrollbar::{self, ScrollbarAction, ScrollbarModel};

fn model(vertical: bool) -> ScrollbarModel {
    let rect = if vertical {
        egui::Rect::from_min_size(egui::pos2(380.0, 0.0), egui::vec2(20.0, 400.0))
    } else {
        egui::Rect::from_min_size(egui::pos2(0.0, 380.0), egui::vec2(400.0, 20.0))
    };
    ScrollbarModel {
        rect,
        scroll: 0.0,
        max_scroll: 2000.0,
        zoom: 1.0,
        viewport: if vertical { Some(380.0) } else { None },
        thumb_ratio: None,
        vertical,
    }
}

fn harness(
    model: ScrollbarModel,
) -> (
    Harness<'static>,
    Rc<RefCell<Vec<scrollbar::DirectedAction>>>,
) {
    let actions = Rc::new(RefCell::new(Vec::new()));
    let actions_w = actions.clone();
    let mut harness = Harness::builder()
        .with_size(egui::vec2(500.0, 500.0))
        .with_accessibility_check(false)
        .build_ui(move |ui| {
            let _ = scrollbar::show(ui, "test", &model);
            if let Some(action) = scrollbar::take_action(ui.ctx()) {
                actions_w.borrow_mut().push(action);
            }
        });
    harness.run();
    (harness, actions)
}

fn press(harness: &mut Harness<'static>, pos: egui::Pos2) {
    let mut input = egui::RawInput::default();
    input.events.push(egui::Event::PointerMoved(pos));
    input.events.push(egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed: true,
        modifiers: egui::Modifiers::default(),
    });
    *harness.input_mut() = input;
    harness.run();
}

fn move_to(harness: &mut Harness<'static>, pos: egui::Pos2) {
    let mut input = egui::RawInput::default();
    input.events.push(egui::Event::PointerMoved(pos));
    *harness.input_mut() = input;
    harness.run();
}

fn release(harness: &mut Harness<'static>, pos: egui::Pos2) {
    let mut input = egui::RawInput::default();
    input.events.push(egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: egui::Modifiers::default(),
    });
    *harness.input_mut() = input;
    harness.run();
}

fn last_scroll(actions: &Rc<RefCell<Vec<scrollbar::DirectedAction>>>) -> Option<(bool, f32)> {
    actions.borrow().iter().rev().find_map(|a| match a.action {
        ScrollbarAction::Scroll(x) => Some((a.vertical, x)),
        _ => None,
    })
}

/// 拖动滑块：滚动量按「轨道剩余长度」比例映射到最大可滚动范围。
#[test]
fn drag_thumb_scrolls_proportionally() {
    let (mut h, actions) = harness(model(false));
    // 轨道 396px；滑块 = 396 * 400/2000 ≈ 79.2，滑块中心 x ≈ 41.6。
    press(&mut h, egui::pos2(41.6, 390.0));
    move_to(&mut h, egui::pos2(141.6, 390.0));
    let (vertical, x) = last_scroll(&actions).expect("拖拽应产生 Scroll");
    assert!(!vertical, "水平滚动条动作不能标成垂直");
    // delta=100 → 100/(396-79.2) * (2000-396) ≈ 506。
    assert!(
        (x - 506.0).abs() < 12.0,
        "拖动 100px 应滚动约 506px，实际 {x}"
    );
    release(&mut h, egui::pos2(141.6, 390.0));
}

/// 点击轨道：直接跳到对应比例。
#[test]
fn click_track_jumps_to_ratio() {
    let (mut h, actions) = harness(model(false));
    press(&mut h, egui::pos2(300.0, 390.0));
    release(&mut h, egui::pos2(300.0, 390.0));
    let (_, x) = last_scroll(&actions).expect("轨道点击应产生 Scroll");
    assert!(
        (x - 1508.0).abs() < 20.0,
        "点击轨道 300px 应跳到约 1508px，实际 {x}"
    );
}

/// 边缘拖拽：产生 Zoom（起始边向右拖 → 滑块变短、内容放大）。
#[test]
fn edge_drag_zooms() {
    let (mut h, actions) = harness(model(false));
    // 起始边缘：thumb.left = 2，取 4。
    press(&mut h, egui::pos2(4.0, 390.0));
    move_to(&mut h, egui::pos2(34.0, 390.0));
    let zoom = actions.borrow().iter().rev().find_map(|a| match a.action {
        ScrollbarAction::Zoom { zoom, fixed_ratio } => Some((zoom, fixed_ratio)),
        _ => None,
    });
    let (zoom, fixed_ratio) =
        zoom.unwrap_or_else(|| panic!("起始边拖拽应产生 Zoom，实际动作：{:?}", actions.borrow()));
    assert!(zoom > 1.0, "向右拖起始边应放大，实际 zoom={zoom}");
    assert!(
        (fixed_ratio - 1.0).abs() < f32::EPSILON,
        "起始边固定比例应为 1.0，实际 {fixed_ratio}"
    );
    release(&mut h, egui::pos2(34.0, 390.0));
}

/// 浮层（下拉菜单 / 弹层）盖住滚动条时，按压必须属于浮层，不得穿透去拖轨道。
///
/// 滚动条用原始指针状态驱动（跨帧拖拽），不走 `ui.interact` 的命中集合；
/// 若不做图层归属判定，`Foreground` 弹层上的点击会同时驱动下层的滚动条——
/// 力度面板的 CC 下拉弹层被约束上移后正好压在卷帘水平滚动条上，即此回归。
#[test]
fn overlay_above_scrollbar_blocks_track_press() {
    let actions = Rc::new(RefCell::new(Vec::new()));
    let actions_w = actions.clone();
    let model = model(false);
    let mut harness = Harness::builder()
        .with_size(egui::vec2(500.0, 500.0))
        .with_accessibility_check(false)
        .build_ui(move |ui| {
            let _ = scrollbar::show(ui, "test", &model);
            // 覆盖滚动条右半段的 Foreground 弹层（与 CC 下拉同图层）。
            let panel =
                egui::Rect::from_min_max(egui::pos2(250.0, 360.0), egui::pos2(450.0, 420.0));
            egui::Area::new(egui::Id::unique("test-overlay"))
                .order(egui::Order::Foreground)
                .fixed_pos(panel.min)
                .show(ui.ctx(), |ui| {
                    ui.set_min_size(panel.size());
                    // 弹层背景必须可交互：整块矩形独占命中。
                    let _ = ui.interact(
                        panel,
                        egui::Id::unique("test-overlay-bg"),
                        egui::Sense::click(),
                    );
                });
            if let Some(action) = scrollbar::take_action(ui.ctx()) {
                actions_w.borrow_mut().push(action);
            }
        });
    // 首帧是 Area 的 sizing pass（图层命中不到），再跑一帧让弹层进入命中集合。
    harness.run();
    harness.run();

    press(&mut harness, egui::pos2(300.0, 390.0));

    assert!(
        actions.borrow().is_empty(),
        "弹层上的按压不得穿透到滚动条，实际动作：{:?}",
        actions.borrow()
    );
}

/// 可写回缩放结果的滚动条夹具：模拟生产侧收到 `Zoom` 后钳制并更新模型。
struct LiveHarness {
    ui: Harness<'static>,
    model: Rc<RefCell<ScrollbarModel>>,
}

fn live_harness(
    model: ScrollbarModel,
    apply: impl Fn(&mut ScrollbarModel, ScrollbarAction) + 'static,
) -> LiveHarness {
    let current = Rc::new(RefCell::new(model));
    let current_w = current.clone();
    let mut harness = Harness::builder()
        .with_size(egui::vec2(900.0, 600.0))
        .with_accessibility_check(false)
        .build_ui(move |ui| {
            let model = *current_w.borrow();
            if let Some(action) = scrollbar::show_raw(ui, "test", &model) {
                apply(&mut current_w.borrow_mut(), action);
            }
        });
    harness.run();
    LiveHarness {
        ui: harness,
        model: current,
    }
}

/// 水平边缘缩放：从默认微小缩放开始应能连续拖到上限，且到顶后反向立即响应。
///
/// 回归背景：旧实现用固定 `start_thumb` 与 `.max(0.05)` 比例下限，拖到约 20 倍
/// 就进入“假最大”（之后继续拖 zoom 不再变化）；到顶后还按起点累计，反向有死区。
#[test]
fn horizontal_edge_drag_reaches_max_and_does_not_stick() {
    const TICKS: f32 = 768_000.0;
    const MAX_ZOOM: f32 = 10.0;
    let model = ScrollbarModel {
        rect: egui::Rect::from_min_size(egui::pos2(100.0, 380.0), egui::vec2(500.0, 20.0)),
        scroll: 0.0,
        max_scroll: TICKS * 0.026,
        zoom: 0.026,
        viewport: Some(500.0),
        thumb_ratio: None,
        vertical: false,
    };
    let mut live = live_harness(model, move |m, action| {
        if let ScrollbarAction::Zoom { zoom, .. } = action {
            let z = zoom.min(MAX_ZOOM);
            m.zoom = z;
            m.max_scroll = TICKS * z;
        }
    });
    // 初始内容极宽，滑块已钳到最小 20px：x∈[102,122]。按住右缘向左拖。
    press(&mut live.ui, egui::pos2(120.0, 390.0));
    move_to(&mut live.ui, egui::pos2(80.0, 390.0));
    let first = live.model.borrow().zoom;
    move_to(&mut live.ui, egui::pos2(20.0, 390.0));
    let second = live.model.borrow().zoom;
    move_to(&mut live.ui, egui::pos2(0.0, 390.0));
    let reached = live.model.borrow().zoom;

    assert!(
        second > first * 2.0,
        "持续向内拖应继续放大，不能停在假最大：first={first}, second={second}"
    );
    assert!(
        (reached - MAX_ZOOM).abs() < 1e-3,
        "一次连续拖拽应能到横向最大缩放 {MAX_ZOOM}，实际 {reached}（中间 {first} → {second}）"
    );

    // 到顶后反向拖动应立即变小（旧累计基线会卡在最大直到拖回起点）。
    move_to(&mut live.ui, egui::pos2(10.0, 390.0));
    let backed = live.model.borrow().zoom;
    assert!(
        backed < reached * 0.95,
        "到顶后反向拖 10px 应立即缩小，不能卡住：{reached} → {backed}"
    );
    release(&mut live.ui, egui::pos2(10.0, 390.0));
}

/// 垂直边缘缩放：从起点 0.2 一次上拖应能到最大 5，反向也能立即缩小。
///
/// 旧实现同时踩两个坑：比例下限 `.max(0.05)` 把放大封在 20 倍（0.2 → 2.0 假最大），
/// 且 `content_fits` 直接吞掉缩小方向，回拖完全卡死。
#[test]
fn vertical_edge_drag_reaches_max_and_can_back_off() {
    const TRACKS: f32 = 1.0;
    const TRACK_HEIGHT: f32 = 48.0;
    const START_ZOOM: f32 = 0.2;
    const MAX_ZOOM: f32 = 5.0;
    let model = ScrollbarModel {
        rect: egui::Rect::from_min_size(egui::pos2(380.0, 0.0), egui::vec2(20.0, 500.0)),
        scroll: 0.0,
        max_scroll: TRACKS * TRACK_HEIGHT * START_ZOOM,
        zoom: START_ZOOM,
        viewport: Some(500.0),
        thumb_ratio: None,
        vertical: true,
    };
    let mut live = live_harness(model, move |m, action| {
        if let ScrollbarAction::Zoom { zoom, .. } = action {
            let z = zoom.min(MAX_ZOOM);
            m.zoom = z;
            m.max_scroll = TRACKS * TRACK_HEIGHT * z;
        }
    });
    // 单轨在起点缩放下内容高 9.6px < 视口 500px：滑块占满轨道 y∈[2,498]。
    // 按住下缘向上拖到顶端（496px 行程）。
    press(&mut live.ui, egui::pos2(390.0, 496.0));
    move_to(&mut live.ui, egui::pos2(390.0, 0.0));
    let reached = live.model.borrow().zoom;
    assert!(
        (reached - MAX_ZOOM).abs() < 1e-3,
        "竖向从 {START_ZOOM} 一次上拖应到最大 {MAX_ZOOM}，实际 {reached}"
    );

    // 反向拖动立即缩小；旧实现 content_fits=true 时直接忽略缩小方向，彻底卡死。
    move_to(&mut live.ui, egui::pos2(390.0, 60.0));
    let backed = live.model.borrow().zoom;
    assert!(
        backed < reached * 0.95,
        "到顶后反向拖动应立即缩小，不能被 content_fits 锁死：{reached} → {backed}"
    );
    release(&mut live.ui, egui::pos2(390.0, 60.0));
}

/// 缩小方向不设下限：低于旧最小缩放 0.2 的目标值也必须原样接受。
#[test]
fn vertical_edge_drag_allows_shrink_below_old_min() {
    const START_ZOOM: f32 = 0.2;
    const MAX_ZOOM: f32 = 5.0;
    let model = ScrollbarModel {
        rect: egui::Rect::from_min_size(egui::pos2(380.0, 0.0), egui::vec2(20.0, 500.0)),
        scroll: 0.0,
        max_scroll: 48.0 * START_ZOOM,
        zoom: START_ZOOM,
        viewport: Some(500.0),
        thumb_ratio: None,
        vertical: true,
    };
    let mut live = live_harness(model, move |m, action| {
        if let ScrollbarAction::Zoom { zoom, .. } = action {
            let z = zoom.min(MAX_ZOOM);
            m.zoom = z;
            m.max_scroll = 48.0 * z;
        }
    });
    // 滑块占满轨道 y∈[2,498]；按住下缘向下拖 100px 走缩小方向。
    press(&mut live.ui, egui::pos2(390.0, 496.0));
    move_to(&mut live.ui, egui::pos2(390.0, 596.0));
    let reached = live.model.borrow().zoom;
    assert!(
        reached > 0.0 && reached < START_ZOOM && reached.is_finite(),
        "缩小应能低于旧最小值 {START_ZOOM}，实际 {reached}"
    );
    release(&mut live.ui, egui::pos2(390.0, 596.0));
}

/// 垂直滚动条：拖拽产生带 `vertical = true` 的 Scroll。
#[test]
fn vertical_drag_is_marked_vertical() {
    let (mut h, actions) = harness(model(true));
    // 轨道 396px；滑块 = 396 * 380/2000 ≈ 75.2，中心 y ≈ 39.6。
    press(&mut h, egui::pos2(390.0, 39.6));
    move_to(&mut h, egui::pos2(390.0, 139.6));
    let (vertical, y) = last_scroll(&actions).expect("垂直拖拽应产生 Scroll");
    assert!(vertical, "垂直滚动条动作必须标成垂直");
    assert!(y > 400.0, "向下拖 100px 应滚动数百像素，实际 {y}");
    release(&mut h, egui::pos2(390.0, 139.6));
}
