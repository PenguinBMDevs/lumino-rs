//! 内嵌弹窗像素测试：确认 egui::Modal 面板真的画进主帧，而不是只在
//! layer 栈里注册。用 SaveConfirm 做最小模型，避免依赖真实 Host。

use egui_kittest::Harness;
use lumino_ui_egui::chrome::{
    self, ChromeModel, DialogModel, DialogPalette, PopupTitlebarModel, SaveConfirmModel,
};
use lumino_ui_egui::icons::IconCache;

fn click(harness: &mut Harness<'static>, pos: egui::Pos2) {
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

#[test]
fn embedded_dialog_content_receives_clicks_above_backdrop() {
    let rect = egui::Rect::from_min_size(egui::pos2(80.0, 60.0), egui::vec2(380.0, 180.0));
    let model = ChromeModel {
        dialog: Some(DialogModel::SaveConfirm(SaveConfirmModel {
            titlebar: true,
            palette: DialogPalette::DARK,
            message: "是否保存未保存的更改?".to_owned(),
            save: "保存".to_owned(),
            close: "关闭".to_owned(),
            cancel: "取消".to_owned(),
        })),
        dialog_titlebar: Some(PopupTitlebarModel { focused: true }),
        ..ChromeModel::default()
    };
    let mut icons = IconCache::default();
    let mut harness = Harness::builder()
        .with_size(egui::vec2(800.0, 600.0))
        .with_pixels_per_point(1.0)
        .with_accessibility_check(false)
        .build_ui(move |ui| {
            chrome::embedded_dialog::show(
                ui.ctx(),
                &model,
                &mut icons,
                rect,
                0,
                egui::Color32::BLACK,
            );
        });
    harness.run();
    harness.run_steps(2);

    // SaveConfirm 三个按钮：90x35，间隔 10，垂直位置约 rect.top + 121。
    let cancel = egui::pos2(rect.center().x + 100.0, rect.top() + 138.0);
    click(&mut harness, cancel);
    harness.run_steps(2);

    let action = lumino_ui_egui::dialog::take_action(&harness.ctx);
    assert_eq!(
        action,
        Some(lumino_ui_egui::dialog::SaveConfirmAction::Cancel),
        "内嵌弹窗内容没有收到点击（可能被 Modal backdrop 抢走）"
    );
}

#[test]
fn embedded_dialog_panel_is_visible_inside_rect() {
    let rect = egui::Rect::from_min_size(egui::pos2(80.0, 60.0), egui::vec2(380.0, 180.0));
    let model = ChromeModel {
        dialog: Some(DialogModel::SaveConfirm(SaveConfirmModel {
            titlebar: true,
            palette: DialogPalette::DARK,
            message: "是否保存未保存的更改?".to_owned(),
            save: "保存".to_owned(),
            close: "关闭".to_owned(),
            cancel: "取消".to_owned(),
        })),
        dialog_titlebar: Some(PopupTitlebarModel { focused: true }),
        ..ChromeModel::default()
    };
    let mut icons = IconCache::default();
    let mut harness = Harness::builder()
        .with_size(egui::vec2(800.0, 600.0))
        .with_pixels_per_point(1.0)
        .with_accessibility_check(false)
        .build_ui(move |ui| {
            ui.painter().rect_filled(
                egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(16.0, 16.0)),
                0,
                egui::Color32::RED,
            );
            egui::Area::new(egui::Id::unique("blue-area"))
                .order(egui::Order::Foreground)
                .fixed_pos(egui::pos2(700.0, 500.0))
                .show(ui.ctx(), |ui| {
                    ui.painter().rect_filled(
                        egui::Rect::from_min_size(egui::pos2(700.0, 500.0), egui::vec2(16.0, 16.0)),
                        0,
                        egui::Color32::BLUE,
                    );
                });
            chrome::embedded_dialog::show(
                ui.ctx(),
                &model,
                &mut icons,
                rect,
                0,
                egui::Color32::BLACK,
            );
        });
    harness.run();
    harness.run_steps(2);
    let image = harness.render().expect("内嵌弹窗像素测试需要可用渲染器");
    image
        .save("C:\\Users\\Administrator\\AppData\\Local\\Temp\\embedded_test.png")
        .expect("保存测试截图失败");

    let red = image.get_pixel(8, 8).0;
    assert_eq!(
        &red[..3],
        &[255, 0, 0],
        "根 Ui 的红色哨兵没有画出来: {red:?}"
    );
    let blue = image.get_pixel(708, 508).0;
    assert_eq!(
        &blue[..3],
        &[0, 0, 255],
        "Foreground Area 蓝色哨兵没有画出来: {blue:?}"
    );

    let inside = image
        .get_pixel(rect.center().x as u32, rect.center().y as u32)
        .0;
    let outside = image
        .get_pixel(rect.left() as u32 - 10, rect.top() as u32 - 10)
        .0;
    assert_ne!(
        inside, outside,
        "内嵌弹窗面板中心与面板外像素相同，说明 Modal 没有真正绘制: inside={inside:?} outside={outside:?}"
    );
}
