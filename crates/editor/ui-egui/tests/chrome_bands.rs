//! 外壳 band 的无头渲染测试：真实状态模型 → 可访问节点（菜单 / 状态栏文本）。
//!
//! 只验证「状态进来、文本出去」的接线与可见性规则；像素级对齐由
//! `bridge_parity`（四场景）与真实窗口截图负责。

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use lumino_core::SnapSpec;
use lumino_ui_egui::chrome::{
    self, ChromeModel, MenuBarModel, MenuEntry, MenuModel, OnionMenuModel, SnapMenuItem,
    SnapMenuModel, StatusbarModel, TitlebarModel, ToolbarAction, ToolbarModel,
};
use lumino_ui_egui::icons::IconCache;

fn statusbar(fps: Option<f32>) -> StatusbarModel {
    StatusbarModel {
        left: "就绪".to_owned(),
        left_accent: fps.is_some(),
        cpu_percent: fps.map(|_| 12.5),
        memory_mb: 256.0,
        fps,
        right: String::new(),
        gpu: None,
        memory_tip: Default::default(),
    }
}

fn harness(model: ChromeModel) -> Harness<'static> {
    let mut icons = IconCache::default();
    Harness::builder()
        .with_size(egui::vec2(960.0, 620.0))
        .build_ui(move |ui| chrome::show_bands(ui, &model, &mut icons))
}

#[test]
fn bands_expose_menu_labels_and_status_metrics() {
    let mut harness = harness(ChromeModel {
        dialog: None,
        dialog_titlebar: None,
        titlebar: Some(TitlebarModel {
            focused: true,
            menus: vec![
                "文件".to_owned(),
                "编辑".to_owned(),
                "视图".to_owned(),
                "帮助".to_owned(),
            ],
            menu: None,
            menu_only: false,
        }),
        sidebar: None,
        right_sidebar: None,
        piano_roll: None,
        toolbar: None,
        tool_panel: None,
        statusbar: statusbar(Some(58.5)),
    });
    harness.run();

    for label in ["文件", "编辑", "视图", "帮助"] {
        assert!(
            harness.query_by_label(label).is_some(),
            "标题栏菜单 {label} 未出现在可访问树中"
        );
    }
    for text in ["就绪", "CPU", "12.5%", "MEM", "256.0 MB", "FPS", "58.5"] {
        assert!(
            harness.query_by_label(text).is_some(),
            "状态栏文本 {text} 未出现在可访问树中"
        );
    }
}

#[test]
fn native_titlebar_skips_top_band_but_keeps_statusbar() {
    let mut harness = harness(ChromeModel {
        dialog: None,
        dialog_titlebar: None,
        titlebar: None,
        sidebar: None,
        right_sidebar: None,
        piano_roll: None,
        toolbar: None,
        tool_panel: None,
        statusbar: statusbar(Some(60.0)),
    });
    harness.run();

    assert!(
        harness.query_by_label("文件").is_none(),
        "系统原生标题栏模式下不该绘制 egui 菜单"
    );
    assert!(
        harness.query_by_label("就绪").is_some(),
        "标题栏关闭时状态栏仍必须渲染"
    );
}

#[test]
fn missing_fps_hides_metric_group() {
    let mut harness = harness(ChromeModel {
        dialog: None,
        dialog_titlebar: None,
        titlebar: None,
        sidebar: None,
        right_sidebar: None,
        piano_roll: None,
        toolbar: None,
        tool_panel: None,
        statusbar: statusbar(None),
    });
    harness.run();

    assert!(harness.query_by_label("就绪").is_some());
    assert!(
        harness.query_by_label("CPU").is_none(),
        "FPS 未采样时生产逻辑隐藏整组指标"
    );
    assert!(harness.query_by_label("FPS").is_none());
}

/// 文件菜单树：新建/打开（禁用）/分隔线/导出子菜单，动作序号 0/1/2。
fn file_menu() -> MenuBarModel {
    MenuBarModel {
        menus: vec![MenuModel {
            label: "文件".to_owned(),
            entries: vec![
                MenuEntry::Action {
                    label: "新建".to_owned(),
                    enabled: true,
                    action: 0,
                },
                MenuEntry::Action {
                    label: "打开".to_owned(),
                    enabled: false,
                    action: 1,
                },
                MenuEntry::Separator,
                MenuEntry::Submenu {
                    label: "导出".to_owned(),
                    entries: vec![MenuEntry::Action {
                        label: "导出工程".to_owned(),
                        enabled: true,
                        action: 2,
                    }],
                },
            ],
        }],
    }
}

/// 菜单交互夹具：960×620 无头 harness，闭包里读 egui 内存的展开索引与点击动作。
struct MenuFixture {
    observed: std::rc::Rc<std::cell::RefCell<(Option<usize>, Option<usize>)>>,
    harness: Harness<'static>,
}

impl MenuFixture {
    fn new() -> Self {
        let model = ChromeModel {
            dialog: None,
            dialog_titlebar: None,
            titlebar: Some(TitlebarModel {
                focused: true,
                menus: vec!["文件".to_owned()],
                menu: Some(file_menu()),
                menu_only: false,
            }),
            sidebar: None,
            right_sidebar: None,
            piano_roll: None,
            toolbar: None,
            tool_panel: None,
            statusbar: statusbar(None),
        };
        let observed = std::rc::Rc::new(std::cell::RefCell::new((None, None)));
        let observed_w = observed.clone();
        let mut icons = IconCache::default();
        let harness = Harness::builder()
            .with_size(egui::vec2(960.0, 620.0))
            .build_ui(move |ui| {
                chrome::show_bands(ui, &model, &mut icons);
                let open = chrome::menu::open_index(ui.ctx());
                let action = chrome::menu::take_action(ui.ctx()).or(observed_w.borrow().1);
                *observed_w.borrow_mut() = (open, action);
            });
        Self { observed, harness }
    }

    fn run(&mut self) {
        self.harness.run();
    }

    fn open_index(&self) -> Option<usize> {
        self.observed.borrow().0
    }

    fn action(&self) -> Option<usize> {
        self.observed.borrow().1
    }
}

/// 点「文件」标签：菜单展开，且下拉面板画在标题栏下方。
fn open_file_menu(fx: &mut MenuFixture) {
    // 第 1 个标签中心：logo 区 48 宽（15 + 18 + 15），标签宽约 45。
    click(&mut fx.harness, egui::pos2(70.0, 15.0));
    assert_eq!(fx.open_index(), Some(0), "点击文件应展开菜单");

    let image = fx.harness.render().expect("菜单测试需要可用的渲染器");
    let panel = image.get_pixel(60, 40).0;
    assert_eq!(
        &panel[..3],
        &lumino_ui_egui::theme::card_bg().to_array()[..3],
        "下拉面板应画在标题栏下方（面板底色 background.base）"
    );
}

/// 点禁用行：不产生动作，菜单保持展开。
fn click_disabled_row(fx: &mut MenuFixture) {
    click(&mut fx.harness, egui::pos2(75.0, 78.0));
    assert_eq!(fx.action(), None, "禁用项不得产生动作");
    assert_eq!(fx.open_index(), Some(0), "点禁用项不应关闭菜单");
}

/// 悬停子菜单行后点其唯一项：回传动作序号 2，菜单关闭。
fn click_submenu_item(fx: &mut MenuFixture) {
    fx.harness
        .input_mut()
        .events
        .push(egui::Event::PointerMoved(egui::pos2(75.0, 115.0)));
    fx.harness.run();
    click(&mut fx.harness, egui::pos2(300.0, 119.0));
    assert_eq!(fx.action(), Some(2), "子菜单项应回传动作序号 2");
    assert_eq!(fx.open_index(), None, "点击动作后菜单关闭");
}

/// 菜单交互：点标签展开 → 点禁用项无动作 → 悬停子菜单 → 点动作项产生序号。
#[test]
fn menu_opens_and_dispatches_actions() {
    let mut fx = MenuFixture::new();
    fx.run();
    assert_eq!(fx.open_index(), None, "初始不应有展开菜单");

    open_file_menu(&mut fx);
    click_disabled_row(&mut fx);
    click_submenu_item(&mut fx);
}

fn click(harness: &mut Harness<'static>, pos: egui::Pos2) {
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

/// 工具栏弹层测试夹具：1600×900 无头 harness + 动作收集器。
///
/// 工具栏分组是固定宽度，960px 的默认画布会把精度框排到视口外，因此取真实窗口量级；
/// 图标按钮没有可访问名称（生产版也没有），本夹具只验证点击路由，关闭无障碍检查。
struct ToolbarPopup {
    model: std::rc::Rc<std::cell::RefCell<ChromeModel>>,
    actions: std::rc::Rc<std::cell::RefCell<Vec<ToolbarAction>>>,
    harness: Harness<'static>,
}

impl ToolbarPopup {
    fn new() -> Self {
        let model = std::rc::Rc::new(std::cell::RefCell::new(ChromeModel {
            dialog: None,
            dialog_titlebar: None,
            titlebar: None,
            sidebar: None,
            right_sidebar: None,
            piano_roll: None,
            toolbar: Some(ToolbarModel::default()),
            tool_panel: None,
            statusbar: statusbar(None),
        }));
        let actions = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let mut icons = IconCache::default();
        let model_w = model.clone();
        let actions_w = actions.clone();
        let harness = Harness::builder()
            .with_size(egui::vec2(1600.0, 900.0))
            .with_accessibility_check(false)
            .build_ui(move |ui| {
                chrome::show_bands(ui, &model_w.borrow(), &mut icons);
                if let Some(action) = chrome::toolbar_popup::take_action(ui.ctx()) {
                    actions_w.borrow_mut().push(action);
                }
            });
        Self {
            model,
            actions,
            harness,
        }
    }

    fn run(&mut self) {
        self.harness.run();
    }

    fn click_at(&mut self, pos: egui::Pos2) {
        click(&mut self.harness, pos);
    }

    /// 断言最近一次回传的动作。
    fn assert_last(&self, expected: &ToolbarAction, message: &str) {
        assert_eq!(self.actions.borrow().last(), Some(expected), "{message}");
    }

    /// 由生产状态驱动下一帧的下拉内容（点击只回传动作，不自己改状态）。
    fn set_snap_menu(&mut self, menu: SnapMenuModel) {
        self.model
            .borrow_mut()
            .toolbar
            .as_mut()
            .expect("工具栏")
            .snap_menu = Some(menu);
        self.harness.run();
    }

    fn set_onion_menu(&mut self, menu: OnionMenuModel) {
        self.model
            .borrow_mut()
            .toolbar
            .as_mut()
            .expect("工具栏")
            .onion_menu = Some(menu);
        self.harness.run();
    }
}

/// 点精度框并断言回传开合动作，返回其矩形（下拉面板定位依赖它）。
fn click_snap_trigger(fx: &mut ToolbarPopup) -> egui::Rect {
    let trigger =
        chrome::toolbar_popup::snap_trigger(&fx.harness.ctx).expect("工具栏应记录精度框矩形");
    fx.click_at(trigger.center());
    fx.assert_last(&ToolbarAction::ToggleSnapPicker, "点精度框应请求开合下拉");
    trigger
}

/// 打开吸附下拉后点第一行预设，断言回传具体吸附规格。
fn click_snap_preset(fx: &mut ToolbarPopup, trigger: egui::Rect) {
    let quarter = SnapSpec::Note {
        notes: 4,
        dots: 0,
        div: 1,
    };
    fx.set_snap_menu(SnapMenuModel {
        items: vec![SnapMenuItem {
            spec: quarter,
            label: "1/4".to_owned(),
            selected: true,
        }],
        custom_label: "Custom…".to_owned(),
    });
    let panel = chrome::toolbar_popup::snap_panel_rect(trigger, 1, true);
    let row = egui::pos2(panel.center().x, panel.top() + 6.0 + 12.0);
    fx.click_at(row);
    fx.assert_last(
        &ToolbarAction::SnapSpec(quarter),
        "点预设行应回传具体吸附规格",
    );
}

/// 点自定义行，断言请求打开自定义精度对话框。
fn click_snap_custom(fx: &mut ToolbarPopup, trigger: egui::Rect) {
    let panel = chrome::toolbar_popup::snap_panel_rect(trigger, 1, true);
    let custom_row = egui::pos2(panel.center().x, panel.top() + 6.0 + 24.0 + 2.0 + 12.0);
    fx.click_at(custom_row);
    fx.assert_last(
        &ToolbarAction::SnapCustom,
        "点 Custom… 应请求打开自定义精度对话框",
    );
}

/// 点洋葱皮下三角并断言开合动作，返回其矩形（范围面板定位依赖它）。
fn click_onion_caret(fx: &mut ToolbarPopup) -> egui::Rect {
    let (_, caret) =
        chrome::toolbar_popup::onion_triggers(&fx.harness.ctx).expect("工具栏应记录洋葱皮触发器");
    fx.click_at(caret.center());
    fx.assert_last(
        &ToolbarAction::ToggleOnionMenu,
        "点下三角应请求开合洋葱皮范围菜单",
    );
    caret
}

/// 打开洋葱皮范围菜单后点第二个，断言回传下标 1。
fn click_onion_second(fx: &mut ToolbarPopup, caret: egui::Rect) {
    let items = (0..4)
        .map(|index| lumino_ui_egui::chrome::OnionMenuItem {
            label: format!("模式 {index}"),
            selected: index == 0,
        })
        .collect();
    fx.set_onion_menu(OnionMenuModel { items });
    let panel = chrome::toolbar_popup::onion_panel_rect(caret, 4);
    let second = egui::pos2(panel.center().x, panel.top() + 6.0 + 22.0 + 2.0 + 11.0);
    fx.click_at(second);
    fx.assert_last(&ToolbarAction::OnionMode(1), "点第二个范围应回传下标 1");
}

/// 工具栏弹层：精度框点击 → 开合动作；预设行 → 具体 `SnapSpec`；
/// 自定义行 → 打开对话框；洋葱皮下三角 → 开合动作；范围行 → `OnionMode(index)`。
#[test]
fn toolbar_popups_dispatch_snap_and_onion_actions() {
    let mut fx = ToolbarPopup::new();
    fx.run();

    let trigger = click_snap_trigger(&mut fx);
    click_snap_preset(&mut fx, trigger);
    click_snap_custom(&mut fx, trigger);
    let caret = click_onion_caret(&mut fx);
    click_onion_second(&mut fx, caret);
}
