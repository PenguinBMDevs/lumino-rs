//! 关于窗口的无头渲染测试：品牌行与版本号进入可访问树。

mod common;

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use lumino_ui_egui::chrome::{AboutModel, DialogModel};

fn make_harness(model: AboutModel) -> Harness<'static> {
    common::dialog_harness(
        [520.0, 220.0],
        model,
        |model| DialogModel::About(Box::new(model)),
        |_| {},
    )
}

#[test]
fn brand_and_version_are_visible() {
    let harness = make_harness(AboutModel {
        titlebar: false,
        title: "Lumino - 新一代MIDI编辑器".to_owned(),
        version: "版本 0.2.1".to_owned(),
    });

    for label in ["Lumino - 新一代MIDI编辑器", "版本 0.2.1"] {
        assert!(
            harness.query_by_label(label).is_some(),
            "缺少可访问标签：{label}"
        );
    }
}
