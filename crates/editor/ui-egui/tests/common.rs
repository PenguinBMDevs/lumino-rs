//! ui-egui 测试共用的助手：像素断言、设置页/侧栏/右键菜单的 harness 与交互事件。

// 本文件会被 Cargo 当作独立集成测试 target 编译一次；共享支撑项在该
// target 中没有调用方，允许 dead_code，避免 `-D warnings` 误报。
#![allow(dead_code)]

#[path = "common/toolbar_harness.rs"]
pub mod toolbar_harness;

use image::RgbaImage;

/// 构造对话框 band 测试 harness：统一尺寸、关闭可访问性检查、注入 ChromeModel。
/// `after` 在 `show_bands` 之后执行，用于收集本帧动作（不需要时传 `|_| {}`）。
pub fn dialog_harness<M, W, A>(
    size: [f32; 2],
    model: M,
    wrap: W,
    mut after: A,
) -> egui_kittest::Harness<'static>
where
    M: Clone + 'static,
    W: Fn(M) -> lumino_ui_egui::chrome::DialogModel + 'static,
    A: FnMut(&mut egui::Ui) + 'static,
{
    let mut icons = lumino_ui_egui::icons::IconCache::default();
    let mut harness = egui_kittest::Harness::builder()
        .with_size(egui::vec2(size[0], size[1]))
        .with_accessibility_check(false)
        .build_ui(move |ui| {
            let model = lumino_ui_egui::chrome::ChromeModel {
                dialog: Some(wrap(model.clone())),
                ..lumino_ui_egui::chrome::ChromeModel::default()
            };
            lumino_ui_egui::chrome::show_bands(ui, &model, &mut icons);
            after(ui);
        });
    harness.run();
    harness
}

/// 墨迹区间的允许偏差（像素）。
pub const TOLERANCE: i64 = 4;

/// 某一行带内与背景差异超过阈值的列区间 `(start, end)`（含端点）。
pub fn ink_runs(
    image: &RgbaImage,
    y0: u32,
    y1: u32,
    x0: u32,
    x1: u32,
    bg: [u8; 3],
) -> Vec<(u32, u32)> {
    let mut runs = Vec::new();
    let mut start: Option<u32> = None;
    for x in x0..=x1 {
        let mut ink = false;
        for y in y0..=y1 {
            let pixel = image.get_pixel(x, y).0;
            let delta = (0..3)
                .map(|channel| i32::from(pixel[channel]) - i32::from(bg[channel]))
                .map(i32::abs)
                .sum::<i32>();
            if delta > 40 {
                ink = true;
                break;
            }
        }
        match (ink, start) {
            (true, None) => start = Some(x),
            (false, Some(from)) => {
                runs.push((from, x - 1));
                start = None;
            }
            _ => {}
        }
    }
    if let Some(from) = start {
        runs.push((from, x1));
    }
    runs
}

/// 把相邻墨迹段合并成「文本块」：组内字距 ≤ max_gap，组间更大。
///
/// CJK 字体（内置 Noto / 各平台系统字体）的字间 1px AA 亮度可能低于墨点阈值，
/// 单个中文标签会裂成多段；合并后按「文本块」比较，组间距离远大于 max_gap，
/// 不会跨标签桥接。与 `bands_pixels` 的同名工具一致。
pub fn merge_runs(runs: &[(u32, u32)], max_gap: u32) -> Vec<(u32, u32)> {
    let mut merged: Vec<(u32, u32)> = Vec::new();
    for &(start, end) in runs {
        match merged.last_mut() {
            Some(last) if start <= last.1 + max_gap => last.1 = end,
            _ => merged.push((start, end)),
        }
    }
    merged
}

/// 某一列带内与背景差异超过阈值的行区间。
pub fn ink_row_runs(
    image: &RgbaImage,
    x0: u32,
    x1: u32,
    y0: u32,
    y1: u32,
    bg: [u8; 3],
) -> Vec<(u32, u32)> {
    let mut runs = Vec::new();
    let mut start: Option<u32> = None;
    for y in y0..=y1 {
        let mut ink = false;
        for x in x0..=x1 {
            let pixel = image.get_pixel(x, y).0;
            let delta = (0..3)
                .map(|channel| i32::from(pixel[channel]) - i32::from(bg[channel]))
                .map(i32::abs)
                .sum::<i32>();
            if delta > 40 {
                ink = true;
                break;
            }
        }
        match (ink, start) {
            (true, None) => start = Some(y),
            (false, Some(from)) => {
                runs.push((from, y - 1));
                start = None;
            }
            _ => {}
        }
    }
    if let Some(from) = start {
        runs.push((from, y1));
    }
    runs
}

pub fn assert_runs_close(actual: &[(u32, u32)], expected: &[(u32, u32)], label: &str) {
    assert_runs_close_with(actual, expected, TOLERANCE, label);
}

pub fn assert_runs_close_with(
    actual: &[(u32, u32)],
    expected: &[(u32, u32)],
    tol: i64,
    label: &str,
) {
    assert_eq!(
        actual.len(),
        expected.len(),
        "{label} 墨迹区间数量不一致：\n实际 {actual:?}\n期望 {expected:?}"
    );
    for (index, (got, want)) in actual.iter().zip(expected).enumerate() {
        let start_delta = i64::from(got.0) - i64::from(want.0);
        let end_delta = i64::from(got.1) - i64::from(want.1);
        assert!(
            start_delta.abs() <= tol && end_delta.abs() <= tol,
            "{label} 第 {index} 段偏移超限：实际 {got:?}，期望 {want:?}（容差 {tol}px）"
        );
    }
}

/// 设置页交互测试共用的占位文案：与原 cloud / extra / pages 三份 `labels()` 逐字段一致。
///
/// 刻意使用短占位文案而非生产翻译，渲染出的文字只作为命中/几何锚点；
/// `settings_bands` 的像素基线另用带 `Language` 参数的生产文案 helper（仅该文件使用）。
pub fn settings_labels() -> lumino_ui_egui::chrome::SettingsLabels {
    lumino_ui_egui::chrome::SettingsLabels {
        menu: (0..10).map(|index| format!("M{index}")).collect(),
        title: "General".to_owned(),
        eraser_label: "Eraser".to_owned(),
        eraser_options: vec!["Default".to_owned(), "Direct".to_owned()],
        track_add_label: "Track".to_owned(),
        track_add_options: vec!["Auto".to_owned(), "Stay".to_owned()],
        log_section: "Log".to_owned(),
        log_label: "Keep".to_owned(),
        log_placeholder: "10".to_owned(),
        confirm: "OK".to_owned(),
    }
}

/// 设置页交互快照：深色 / 首项选中 / 默认橡皮擦与音轨行为 / 保留 10 份日志，
/// 仅替换传入的 `page`（与 extra / pages 两处原 `snapshot()` 逐字段一致）。
pub fn settings_snapshot(
    page: lumino_ui_egui::chrome::SettingsPageModel,
) -> lumino_ui_egui::chrome::ChromeModel {
    lumino_ui_egui::chrome::ChromeModel {
        dialog: Some(lumino_ui_egui::chrome::DialogModel::Settings(Box::new(
            lumino_ui_egui::chrome::SettingsSnapshot {
                titlebar: true,
                palette: lumino_ui_egui::chrome::SettingsPalette::DARK,
                labels: settings_labels(),
                selected: 0,
                eraser: "Default".to_owned(),
                track_add: "Auto".to_owned(),
                log_retention: "10".to_owned(),
                page,
            },
        ))),
        ..lumino_ui_egui::chrome::ChromeModel::default()
    }
}

/// 设置对话框交互 harness：1200×800、关闭可访问性检查、`show_bands` 后收集 `SettingsAction`。
pub fn settings_harness(
    model: lumino_ui_egui::chrome::ChromeModel,
) -> (
    egui_kittest::Harness<'static>,
    std::rc::Rc<std::cell::RefCell<Vec<lumino_ui_egui::settings::SettingsAction>>>,
) {
    let actions = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let actions_w = actions.clone();
    let mut harness = egui_kittest::Harness::builder()
        .with_size(egui::vec2(1200.0, 800.0))
        .with_accessibility_check(false)
        .build_ui(move |ui| {
            let mut icons = lumino_ui_egui::icons::IconCache::default();
            lumino_ui_egui::chrome::show_bands(ui, &model, &mut icons);
            if let Some(action) = lumino_ui_egui::settings::take_action(ui.ctx()) {
                actions_w.borrow_mut().push(action);
            }
        });
    harness.run();
    (harness, actions)
}

/// 设置页单击：指针移动 + 主键按下 + 抬起 + 运行，事件按原顺序追加到当前输入。
pub fn click(harness: &mut egui_kittest::Harness<'static>, pos: egui::Pos2) {
    harness
        .input_mut()
        .events
        .push(egui::Event::PointerMoved(pos));
    harness.input_mut().events.push(egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed: true,
        modifiers: egui::Modifiers::default(),
    });
    harness.input_mut().events.push(egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: egui::Modifiers::default(),
    });
    harness.run();
}

/// 重建整份 `RawInput` 的单击（侧栏 / 右键菜单用）：指针移动 + 按下 + 抬起 + 运行。
///
/// 与 [`click`] 的区别是这里替换整份输入而非追加事件；两条路径语义不同，不可混用。
pub fn raw_input_click(harness: &mut egui_kittest::Harness<'static>, pos: egui::Pos2) {
    let mut input = egui::RawInput::default();
    input.events.push(egui::Event::PointerMoved(pos));
    input.events.push(egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed: true,
        modifiers: egui::Modifiers::default(),
    });
    input.events.push(egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: egui::Modifiers::default(),
    });
    *harness.input_mut() = input;
    harness.run();
}

/// 先单独一帧移动指针，再在下一帧内「移动 + 按下 + 抬起」（形状画布 / 精度下拉用）。
///
/// 与 [`raw_input_click`] 的区别：先让 egui 看到悬停帧，命中/悬浮态稳定后再点击。
pub fn move_then_click(harness: &mut egui_kittest::Harness<'static>, pos: egui::Pos2) {
    let mut move_only = egui::RawInput::default();
    move_only.events.push(egui::Event::PointerMoved(pos));
    *harness.input_mut() = move_only;
    harness.run();

    let mut click = egui::RawInput::default();
    click.events.push(egui::Event::PointerMoved(pos));
    click.events.push(egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed: true,
        modifiers: egui::Modifiers::default(),
    });
    click.events.push(egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: egui::Modifiers::default(),
    });
    *harness.input_mut() = click;
    harness.run();
}

/// 跨两帧完成一次点击：第一帧「移动 + 按下」，第二帧「抬起」（内嵌弹窗 / 走带用）。
pub fn press_then_release_click(harness: &mut egui_kittest::Harness<'static>, pos: egui::Pos2) {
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

/// 指针按下并保持（拖拽起手）：重建整份 `RawInput` 注入 `PointerMoved` + 主键按下。
pub fn press(harness: &mut egui_kittest::Harness<'static>, pos: egui::Pos2) {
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

/// 拖拽过程中移动指针：重建整份 `RawInput` 注入 `PointerMoved`。
pub fn move_to(harness: &mut egui_kittest::Harness<'static>, pos: egui::Pos2) {
    let mut input = egui::RawInput::default();
    input.events.push(egui::Event::PointerMoved(pos));
    *harness.input_mut() = input;
    harness.run();
}

/// 释放主键：重建整份 `RawInput` 注入主键抬起。
pub fn release(harness: &mut egui_kittest::Harness<'static>, pos: egui::Pos2) {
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

/// 侧栏音轨行模型：字段取值一致，只由调用方决定 `selected`（两处原 `track()` 的差异点）。
pub fn sidebar_track(
    id: usize,
    label: &str,
    name: &str,
    selected: bool,
) -> lumino_ui_egui::chrome::SidebarTrack {
    lumino_ui_egui::chrome::SidebarTrack {
        id,
        label: label.to_owned(),
        name: name.to_owned(),
        color: None,
        selected,
        conductor: false,
        soloed: false,
        renaming: false,
        rename_buffer: String::new(),
    }
}

/// 侧栏面板交互 harness：`SIDEBAR_W`×600、关闭可访问性检查、收集 `SidebarPanelAction`。
pub fn sidebar_harness(
    model: lumino_ui_egui::chrome::SidebarModel,
) -> (
    egui_kittest::Harness<'static>,
    std::rc::Rc<std::cell::RefCell<Vec<lumino_ui_egui::chrome::sidebar::SidebarPanelAction>>>,
) {
    let actions = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let actions_w = actions.clone();
    let mut icons = lumino_ui_egui::icons::IconCache::default();
    let mut harness = egui_kittest::Harness::builder()
        .with_size(egui::vec2(lumino_ui_egui::layout::SIDEBAR_W, 600.0))
        .with_accessibility_check(false)
        .build_ui(move |ui| {
            lumino_ui_egui::fonts::install(ui.ctx());
            lumino_ui_egui::chrome::sidebar::show_model(ui, &model, &mut icons);
            if let Some(action) = lumino_ui_egui::chrome::sidebar::take_action(ui.ctx()) {
                actions_w.borrow_mut().push(action);
            }
        });
    harness.run();
    (harness, actions)
}

/// 右键菜单 harness：1600×1000、关闭可访问性检查、收集 `PianoRollContextMenuAction`。
pub fn piano_menu_harness(
    menu: lumino_ui_egui::piano_roll_context_menu::PianoRollMenuModel,
) -> (
    egui_kittest::Harness<'static>,
    std::rc::Rc<std::cell::RefCell<Vec<lumino_message::PianoRollContextMenuAction>>>,
) {
    let actions = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let actions_w = actions.clone();
    let mut icons = lumino_ui_egui::icons::IconCache::default();
    let mut harness = egui_kittest::Harness::builder()
        .with_size(egui::vec2(1600.0, 1000.0))
        .with_accessibility_check(false)
        .build_ui(move |ui| {
            lumino_ui_egui::chrome::set_piano_roll_menu(ui.ctx(), Some(menu));
            lumino_ui_egui::chrome::show_bands(
                ui,
                &lumino_ui_egui::chrome::ChromeModel::default(),
                &mut icons,
            );
            if let Some(action) = lumino_ui_egui::piano_roll_context_menu::take_action(ui.ctx()) {
                actions_w.borrow_mut().push(action);
            }
        });
    harness.run();
    (harness, actions)
}

/// 取当前帧缓存的右键菜单布局。
pub fn menu_layout_of(
    harness: &egui_kittest::Harness<'static>,
) -> lumino_ui_egui::piano_roll_context_menu::MenuLayout {
    lumino_ui_egui::piano_roll_context_menu::cached_layout(&harness.ctx).expect("菜单应已布局")
}

/// 右键菜单某一行的中心点击坐标。
pub fn menu_row_center(
    layout: &lumino_ui_egui::piano_roll_context_menu::MenuLayout,
    row: usize,
) -> egui::Pos2 {
    lumino_ui_egui::piano_roll_context_menu::item_rect(layout, row).center()
}

/// 向 harness 注入一次按键按下事件（右键菜单键盘导航）。
pub fn press_key(harness: &mut egui_kittest::Harness<'static>, key: egui::Key) {
    let mut input = egui::RawInput::default();
    input.events.push(egui::Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::default(),
    });
    *harness.input_mut() = input;
    harness.run();
}
