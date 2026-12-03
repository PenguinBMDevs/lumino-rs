//! 设置页文本行的「草稿」语义：聚焦期间输入框归控件，模型只做合法性收口。
//!
//! 真机回归点：设置 → 编辑 → 「操作日志总条数上限」输入 777，再全选删除。
//! 删除本身生效了（空串也回传了动作），但生产侧 `parse_setting` 丢弃非法/空值，
//! 下一次绘制又用 `editing.history_total_limit.to_string()` 把旧值写回输入框，
//! 真机表现就是「全选删除无效、文字还在」。
//!
//! 契约：**聚焦期间输入框显示的是用户输入**，删除必须立刻可见；模型是否接受
//! 这个中间态是另一回事（收口在失焦 / 落盘）。

use std::cell::RefCell;
use std::rc::Rc;

use egui::Key;
use egui_kittest::Harness;
use lumino_ui_egui::chrome::{
    self, ChromeModel, DialogModel, SettingsLabels, SettingsPageModel, SettingsPalette,
    SettingsSnapshot, UiField, UiPageModel, UiRow,
};
use lumino_ui_egui::settings::{SettingsAction, take_action};

/// 模型里的旧值（故意与占位符 "100" 区分，便于按内容断言）。
const OLD: &str = "777";

fn labels() -> SettingsLabels {
    SettingsLabels {
        menu: (0..10).map(|index| format!("M{index}")).collect(),
        title: "General".to_owned(),
        eraser_label: "Eraser".to_owned(),
        eraser_options: vec!["Default".to_owned()],
        track_add_label: "Track".to_owned(),
        track_add_options: vec!["Auto".to_owned()],
        log_section: "Log".to_owned(),
        log_label: "Keep".to_owned(),
        log_placeholder: "10".to_owned(),
        confirm: "OK".to_owned(),
    }
}

struct Env {
    harness: Harness<'static>,
    model: Rc<RefCell<String>>,
    actions: Rc<RefCell<Vec<SettingsAction>>>,
}

/// 模拟生产：动作回传后只有「能解析成数字」的值才写回模型，
/// 空串与中间态被丢弃（`ui-settings` 的 `parse_setting`）。
fn harness() -> Env {
    let model = Rc::new(RefCell::new(OLD.to_owned()));
    let model_ui = model.clone();
    let actions = Rc::new(RefCell::new(Vec::new()));
    let actions_ui = actions.clone();
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1200.0, 800.0))
        .with_accessibility_check(false)
        .build_ui(move |ui| {
            let mut icons = lumino_ui_egui::icons::IconCache::default();
            let page = UiPageModel {
                title: "编辑".to_owned(),
                rows: vec![UiRow::Text {
                    field: UiField::HistoryTotalLimit,
                    label: "总数".to_owned(),
                    hint: String::new(),
                    value: model_ui.borrow().clone(),
                    placeholder: "100".to_owned(),
                    width: 80.0,
                    suffix: String::new(),
                }],
            };
            let chrome_model = ChromeModel {
                dialog: Some(DialogModel::Settings(Box::new(SettingsSnapshot {
                    titlebar: true,
                    palette: SettingsPalette::DARK,
                    labels: labels(),
                    selected: 0,
                    eraser: "Default".to_owned(),
                    track_add: "Auto".to_owned(),
                    log_retention: "10".to_owned(),
                    page: SettingsPageModel::Ui(Box::new(page)),
                }))),
                ..ChromeModel::default()
            };
            chrome::show_bands(ui, &chrome_model, &mut icons);
            if let Some(action) = take_action(ui.ctx()) {
                if let SettingsAction::UiText { value, .. } = &action
                    && value.parse::<usize>().is_ok()
                {
                    *model_ui.borrow_mut() = value.clone();
                }
                actions_ui.borrow_mut().push(action);
            }
        });
    harness.run();
    Env {
        harness,
        model,
        actions,
    }
}

fn click(env: &mut Env, pos: egui::Pos2) {
    env.harness
        .input_mut()
        .events
        .push(egui::Event::PointerMoved(pos));
    env.harness
        .input_mut()
        .events
        .push(egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::default(),
        });
    env.harness
        .input_mut()
        .events
        .push(egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::default(),
        });
    env.harness.run();
}

fn press(env: &mut Env, key: Key, modifiers: egui::Modifiers) {
    env.harness.input_mut().events.push(egui::Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers,
    });
    env.harness.run();
}

/// 本帧是否把某段文字画出来了（输入框内的文本也是一段 galley）。
fn paints(env: &Env, text: &str) -> bool {
    env.harness.output().shapes.iter().any(
        |clipped| matches!(&clipped.shape, egui::Shape::Text(shape) if shape.galley.text() == text),
    )
}

fn field_rect(env: &Env) -> egui::Rect {
    lumino_ui_egui::settings::hits(&env.harness.ctx)
        .ui_rows
        .iter()
        .find(|(field, _)| *field == UiField::HistoryTotalLimit)
        .map(|(_, rect)| *rect)
        .expect("日志总数输入框应已登记命中区")
}

/// 全选 + Delete：输入框必须立刻变空，而不是被模型旧值盖回去。
#[test]
fn select_all_then_delete_clears_the_field() {
    let mut env = harness();
    let rect = field_rect(&env);
    click(&mut env, rect.center());
    assert!(paints(&env, OLD), "聚焦后应先显示模型旧值");

    let ctrl = egui::Modifiers {
        ctrl: true,
        command: true,
        ..Default::default()
    };
    press(&mut env, Key::A, ctrl);
    press(&mut env, Key::Delete, egui::Modifiers::default());

    assert!(
        !paints(&env, OLD),
        "全选删除后输入框不应再显示旧值 {OLD:?}（生产会丢弃空串，控件必须自己留着草稿）"
    );
    assert_eq!(
        env.actions.borrow().last(),
        Some(&SettingsAction::UiText {
            field: UiField::HistoryTotalLimit,
            value: String::new(),
        }),
        "删除后的空串仍然要回传给生产（是否采纳由生产判断）"
    );
    assert_eq!(
        env.model.borrow().as_str(),
        OLD,
        "生产按 parse 收口：空串不写回模型，这一层语义不变"
    );
}

/// 对照组：删到只剩一位数字时，输入框与模型都应该是新值。
#[test]
fn partial_edit_reaches_both_widget_and_model() {
    let mut env = harness();
    let rect = field_rect(&env);
    click(&mut env, rect.center());

    let ctrl = egui::Modifiers {
        ctrl: true,
        command: true,
        ..Default::default()
    };
    press(&mut env, Key::A, ctrl);
    env.harness
        .input_mut()
        .events
        .push(egui::Event::Text("42".to_owned()));
    env.harness.run();

    assert!(paints(&env, "42"), "输入框应显示用户输入");
    assert_eq!(env.model.borrow().as_str(), "42", "合法值应写回模型");
}
