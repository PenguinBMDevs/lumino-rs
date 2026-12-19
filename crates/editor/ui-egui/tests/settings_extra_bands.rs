//! 编辑 / 调色板 / 关于行交互（从 `settings_pages_bands.rs` 拆出）。

mod common;

use common::{click, settings_harness as harness, settings_snapshot as snapshot};
use lumino_ui_egui::chrome::{SettingsPageModel, UiField, UiPageModel, UiRow};
use lumino_ui_egui::settings::SettingsAction;

fn editing_palette_page() -> UiPageModel {
    UiPageModel {
        title: "编辑".to_owned(),
        rows: vec![
            UiRow::Text {
                field: UiField::HistoryTotalLimit,
                label: "总数".to_owned(),
                hint: String::new(),
                value: "100".to_owned(),
                placeholder: "100".to_owned(),
                width: 80.0,
                suffix: String::new(),
            },
            UiRow::Checkbox {
                field: UiField::AutosaveEnabled,
                label: "自动保存".to_owned(),
                hint: String::new(),
                checked: false,
            },
            UiRow::Swatches {
                colors: vec![
                    egui::Color32::RED,
                    egui::Color32::GREEN,
                    egui::Color32::BLUE,
                ],
            },
            UiRow::AboutLogo {
                dx: 0.0,
                size: 64.0,
                visible: true,
            },
            UiRow::EchoCave {
                text: "回声".to_owned(),
                opacity: 1.0,
            },
        ],
    }
}

#[test]
fn editing_palette_about_rows_dispatch() {
    let page = editing_palette_page();
    let (mut harness, actions) = harness(snapshot(SettingsPageModel::Ui(Box::new(page))));

    let hits = lumino_ui_egui::settings::hits(&harness.ctx);
    let field = hits
        .ui_rows
        .iter()
        .find(|(field, _)| *field == UiField::HistoryTotalLimit)
        .map(|(_, rect)| *rect)
        .expect("日志总数输入框");
    click(&mut harness, field.center());
    // 输入框点击只聚焦；键入一个字符才会产生变更。
    harness
        .input_mut()
        .events
        .push(egui::Event::Text("0".to_owned()));
    harness.run();
    assert!(
        matches!(
            actions.borrow().last(),
            Some(SettingsAction::UiText {
                field: UiField::HistoryTotalLimit,
                ..
            })
        ),
        "输入框应回传 UiText"
    );

    let hits = lumino_ui_egui::settings::hits(&harness.ctx);
    let check = hits
        .ui_rows
        .iter()
        .find(|(field, _)| *field == UiField::AutosaveEnabled)
        .map(|(_, rect)| *rect)
        .expect("自动保存开关");
    click(&mut harness, check.center());
    assert_eq!(
        actions.borrow().last(),
        Some(&SettingsAction::UiToggle {
            field: UiField::AutosaveEnabled,
            checked: true,
        })
    );

    let hits = lumino_ui_egui::settings::hits(&harness.ctx);
    let logo = hits
        .ui_rows
        .iter()
        .find(|(field, _)| *field == UiField::AboutLogoClicked)
        .map(|(_, rect)| *rect)
        .expect("关于 logo");
    click(&mut harness, logo.center());
    assert_eq!(
        actions.borrow().last(),
        Some(&SettingsAction::UiButton {
            field: UiField::AboutLogoClicked,
        })
    );

    let hits = lumino_ui_egui::settings::hits(&harness.ctx);
    let echo = hits
        .ui_rows
        .iter()
        .find(|(field, _)| *field == UiField::EchoCaveClicked)
        .map(|(_, rect)| *rect)
        .expect("回声洞");
    click(&mut harness, echo.center());
    assert_eq!(
        actions.borrow().last(),
        Some(&SettingsAction::UiButton {
            field: UiField::EchoCaveClicked,
        })
    );
}
