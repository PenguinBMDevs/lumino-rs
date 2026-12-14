//! 云管理页交互：添加 / 连接 / 断开 / 管理 / 删除（含禁用态）。

mod common;

use egui_kittest::Harness;
use lumino_ui_egui::chrome::{
    ChromeModel, CloudConnModel, CloudPageModel, DialogModel, SettingsPageModel, SettingsPalette,
    SettingsSnapshot,
};
use lumino_ui_egui::settings::SettingsAction;

fn conn(id: &str, online: bool) -> CloudConnModel {
    CloudConnModel {
        id: id.to_owned(),
        title: format!("{id} [SFTP]"),
        address: format!("sftp://{id}"),
        status: if online { "在线" } else { "离线" }.to_owned(),
        online,
        connect_label: if online { "断开" } else { "连接" }.to_owned(),
        manage_label: "管理文件".to_owned(),
        delete_label: "删除".to_owned(),
    }
}

fn button(harness: &Harness<'static>, key: &str) -> egui::Pos2 {
    lumino_ui_egui::settings::hits(&harness.ctx)
        .cloud_buttons
        .iter()
        .find(|(name, _)| name == key)
        .map(|(_, rect)| rect.center())
        .unwrap_or_else(|| panic!("缺少云管理按钮 {key}"))
}

#[test]
fn cloud_page_dispatches_connection_actions() {
    let page = CloudPageModel {
        title: "云存储管理".to_owned(),
        alert: Some("连接失败".to_owned()),
        add_label: "添加连接".to_owned(),
        empty_text: "尚未添加".to_owned(),
        rows: vec![conn("a", true), conn("b", false)],
    };
    let model = ChromeModel {
        dialog: Some(DialogModel::Settings(Box::new(SettingsSnapshot {
            titlebar: true,
            palette: SettingsPalette::DARK,
            labels: common::settings_labels(),
            selected: 7,
            eraser: "Default".to_owned(),
            track_add: "Auto".to_owned(),
            log_retention: "10".to_owned(),
            page: SettingsPageModel::Cloud(page),
        }))),
        ..ChromeModel::default()
    };
    let (mut harness, actions) = common::settings_harness(model);

    let pos = button(&harness, "add");
    common::click(&mut harness, pos);
    assert_eq!(actions.borrow().last(), Some(&SettingsAction::CloudAdd));

    let pos = button(&harness, "connect:a");
    common::click(&mut harness, pos);
    assert_eq!(
        actions.borrow().last(),
        Some(&SettingsAction::CloudDisconnect("a".to_owned()))
    );

    let pos = button(&harness, "connect:b");
    common::click(&mut harness, pos);
    assert_eq!(
        actions.borrow().last(),
        Some(&SettingsAction::CloudConnect("b".to_owned()))
    );

    let pos = button(&harness, "delete:a");
    common::click(&mut harness, pos);
    assert_eq!(
        actions.borrow().last(),
        Some(&SettingsAction::CloudDelete("a".to_owned()))
    );

    let pos = button(&harness, "manage:a");
    common::click(&mut harness, pos);
    assert_eq!(actions.borrow().last(), Some(&SettingsAction::CloudManage));

    // 离线连接的「管理文件」不可用：点击不得产生动作。
    let before = actions.borrow().len();
    let pos = button(&harness, "manage:b");
    common::click(&mut harness, pos);
    assert_eq!(actions.borrow().len(), before, "离线连接的管理按钮必须禁用");
}
