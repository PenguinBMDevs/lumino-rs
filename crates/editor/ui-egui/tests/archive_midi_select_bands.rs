//! 压缩包多文件选择对话框的无头测试：点击 / 双击 / 键盘 / 按钮 / 空态。
//!
//! 双击判定窗口为 300ms，kittest 默认 250ms 步长会错过，因此自建 harness
//! 并使用 5ms 步长（同 `titlebar_bands` 的双击手势测试）。

use std::cell::RefCell;
use std::rc::Rc;

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use lumino_ui_egui::archive_midi_select::{self, ArchiveMidiSelectAction};
use lumino_ui_egui::chrome::{
    self, ArchiveMidiSelectModel, ArchiveMidiSelectRowModel, ArchiveMidiSelectSelection,
    ChromeModel, DialogModel,
};

fn row(index: usize, name: &str, selected: bool) -> ArchiveMidiSelectRowModel {
    ArchiveMidiSelectRowModel {
        index,
        name: name.to_owned(),
        selected,
    }
}

fn model(selected: Option<&str>, can_confirm: bool) -> ArchiveMidiSelectModel {
    let entries = vec![
        row(1, "song_a.mid", selected == Some("song_a.mid")),
        row(2, "song_b.mid", selected == Some("song_b.mid")),
    ];
    ArchiveMidiSelectModel {
        titlebar: false,
        title: "选择要加载的文件".to_owned(),
        hint: "该压缩包中包含多个可加载的文件，请选择要加载的一个：".to_owned(),
        entries,
        empty: "无可加载的文件".to_owned(),
        selected: selected.map(|name| ArchiveMidiSelectSelection {
            name: name.to_owned(),
        }),
        can_confirm,
        confirm: "加载".to_owned(),
        cancel: "取消".to_owned(),
    }
}

fn make_harness(
    model: ArchiveMidiSelectModel,
) -> (Harness<'static>, Rc<RefCell<Vec<ArchiveMidiSelectAction>>>) {
    let actions = Rc::new(RefCell::new(Vec::new()));
    let actions_w = actions.clone();
    let mut icons = lumino_ui_egui::icons::IconCache::default();
    let mut harness = Harness::builder()
        .with_size(egui::vec2(820.0, 640.0))
        .with_step_dt(0.005)
        .with_accessibility_check(false)
        .build_ui(move |ui| {
            let chrome_model = ChromeModel {
                dialog: Some(DialogModel::ArchiveMidiSelect(Box::new(model.clone()))),
                ..ChromeModel::default()
            };
            chrome::show_bands(ui, &chrome_model, &mut icons);
            if let Some(action) = archive_midi_select::take_action(ui.ctx()) {
                actions_w.borrow_mut().push(action);
            }
        });
    harness.run();
    (harness, actions)
}

#[test]
fn labels_and_rows_are_visible() {
    let (harness, _) = make_harness(model(None, false));
    for label in [
        "选择要加载的文件",
        "该压缩包中包含多个可加载的文件，请选择要加载的一个：",
        "取消",
        "加载",
    ] {
        assert!(
            harness.query_by_label(label).is_some(),
            "缺少可访问标签：{label}"
        );
    }
    for name in ["song_a.mid", "song_b.mid"] {
        assert!(
            harness.query_all_by_label(name).count() >= 1,
            "缺少条目文本：{name}"
        );
    }
}

#[test]
fn single_click_dispatches_selection() {
    let (mut harness, actions) = make_harness(model(None, false));
    harness
        .get_all_by_label("song_b.mid")
        .next()
        .expect("第 2 行应可定位")
        .click();
    harness.run();
    assert_eq!(
        actions.borrow().last(),
        Some(&ArchiveMidiSelectAction::SelectionChanged(1))
    );
}

#[test]
fn double_click_confirms_clicked_row() {
    let (mut harness, actions) = make_harness(model(None, false));
    {
        let node = harness
            .get_all_by_label("song_b.mid")
            .next()
            .expect("第 2 行应可定位");
        node.click();
        node.click();
    }
    harness.run();
    assert_eq!(
        actions.borrow().last(),
        Some(&ArchiveMidiSelectAction::Confirm {
            name: "song_b.mid".to_owned(),
        }),
        "双击应直接确认被双击的行（即使此前未选中）：{:?}",
        actions.borrow()
    );
}

#[test]
fn arrow_keys_from_no_selection_select_first() {
    for key in [egui::Key::ArrowDown, egui::Key::ArrowUp] {
        let (mut harness, actions) = make_harness(model(None, false));
        harness.key_press(key);
        harness.run();
        assert_eq!(
            actions.borrow().last(),
            Some(&ArchiveMidiSelectAction::SelectionChanged(0)),
            "无选中时按 {key:?} 应落到第 0 项"
        );
    }
}

#[test]
fn arrow_keys_move_and_clamp_existing_selection() {
    for (selected, key, expected) in [
        ("song_a.mid", egui::Key::ArrowDown, 1),
        ("song_b.mid", egui::Key::ArrowDown, 1),
        ("song_b.mid", egui::Key::ArrowUp, 0),
        ("song_a.mid", egui::Key::ArrowUp, 0),
    ] {
        let (mut harness, actions) = make_harness(model(Some(selected), true));
        harness.key_press(key);
        harness.run();
        assert_eq!(
            actions.borrow().last(),
            Some(&ArchiveMidiSelectAction::SelectionChanged(expected)),
            "选中 {selected} 时按 {key:?} 应选中第 {expected} 项"
        );
    }
}

#[test]
fn enter_confirms_selected_entry_only() {
    let (mut harness, actions) = make_harness(model(Some("song_b.mid"), true));
    harness.key_press(egui::Key::Enter);
    harness.run();
    assert_eq!(
        actions.borrow().last(),
        Some(&ArchiveMidiSelectAction::Confirm {
            name: "song_b.mid".to_owned(),
        })
    );

    let (mut harness, actions) = make_harness(model(None, true));
    harness.key_press(egui::Key::Enter);
    harness.run();
    assert!(
        actions.borrow().is_empty(),
        "无选中时回车不应产生动作：{:?}",
        actions.borrow()
    );
}

#[test]
fn row_click_keeps_list_focus_for_enter() {
    let (mut harness, actions) = make_harness(model(Some("song_b.mid"), true));
    harness
        .get_all_by_label("song_a.mid")
        .next()
        .expect("第 1 行应可定位")
        .click();
    harness.run();
    assert_eq!(
        actions.borrow().last(),
        Some(&ArchiveMidiSelectAction::SelectionChanged(0))
    );
    actions.borrow_mut().clear();
    harness.key_press(egui::Key::Enter);
    harness.run();
    assert_eq!(
        actions.borrow().last(),
        Some(&ArchiveMidiSelectAction::Confirm {
            name: "song_b.mid".to_owned(),
        }),
        "点击行后应保持列表焦点，回车应确认当前选中条目"
    );
}

#[test]
fn escape_always_dispatches_cancel() {
    for selected in [None, Some("song_a.mid")] {
        let (mut harness, actions) = make_harness(model(selected, selected.is_some()));
        harness.key_press(egui::Key::Escape);
        harness.run();
        assert_eq!(
            actions.borrow().last(),
            Some(&ArchiveMidiSelectAction::Cancel)
        );
    }
}

#[test]
fn cancel_button_dispatches_cancel() {
    let (mut harness, actions) = make_harness(model(None, false));
    harness.get_by_label("取消").click();
    harness.run();
    assert_eq!(
        actions.borrow().last(),
        Some(&ArchiveMidiSelectAction::Cancel)
    );
}

#[test]
fn disabled_confirm_click_does_nothing() {
    for (selected, can_confirm) in [(None, false), (Some("song_a.mid"), false)] {
        let (mut harness, actions) = make_harness(model(selected, can_confirm));
        harness.get_by_label("加载").click();
        harness.run();
        assert!(
            actions.borrow().is_empty(),
            "can_confirm={can_confirm} 时点击加载不应产生动作：{:?}",
            actions.borrow()
        );
    }
}

#[test]
fn disabled_confirm_click_keeps_list_focus() {
    let (mut harness, actions) = make_harness(model(None, false));
    harness.get_by_label("加载").click();
    harness.run();
    assert!(
        actions.borrow().is_empty(),
        "未选中时点击置灰加载不应有动作：{:?}",
        actions.borrow()
    );
    harness.key_press(egui::Key::ArrowDown);
    harness.run();
    assert_eq!(
        actions.borrow().last(),
        Some(&ArchiveMidiSelectAction::SelectionChanged(0)),
        "点击置灰按钮后列表应仍持有焦点，方向键应继续生效"
    );
}

#[test]
fn enabled_confirm_click_confirms_selection() {
    let (mut harness, actions) = make_harness(model(Some("song_b.mid"), true));
    harness.get_by_label("加载").click();
    harness.run();
    assert_eq!(
        actions.borrow().last(),
        Some(&ArchiveMidiSelectAction::Confirm {
            name: "song_b.mid".to_owned(),
        })
    );
}

#[test]
fn empty_entries_show_empty_text_and_ignore_arrows() {
    let mut empty_model = model(None, false);
    empty_model.entries.clear();
    let (mut harness, actions) = make_harness(empty_model);
    assert!(harness.query_by_label("无可加载的文件").is_some());
    harness.key_press(egui::Key::ArrowDown);
    harness.run();
    assert!(
        actions.borrow().is_empty(),
        "空列表方向键不应产生动作：{:?}",
        actions.borrow()
    );
}
