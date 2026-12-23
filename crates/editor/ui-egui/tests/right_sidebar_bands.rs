//! 右侧栏面板的无头交互测试（图片转 MIDI / 钢琴瀑布流 / 事件列表）。
//!
//! 验证 band 几何（面板宽 + 48 图标列、内容区扣掉 6px 手柄）与各类动作：
//! 选择图片 / 配置文本 / 调色板下拉 / 转换按钮，以及事件列表的行点击、翻页、筛选、
//! 作用范围与第 4 个图标。

mod common;
#[path = "right_sidebar_bands/event_list_menu_reopen.rs"]
mod event_list_menu_reopen;

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use common::{click, move_to, press, release};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use lumino_ui_egui::chrome::right_panel::RightSidebarAction;
use lumino_ui_egui::chrome::{
    self, ChromeModel, EventListContextMenuModel, EventListFilterItemModel, EventListFilterKind,
    EventListMenuItemKind, EventListMenuItemModel, EventListNoteRef, EventListPanelModel,
    EventListRowModel, EventListScopeChoiceModel, EventListScopeModel, EventListSelectionNote,
    I2mControlModel, I2mConvertModel, I2mField, I2mPanelModel, I2mRowModel, RightSidebarModel,
    RightSidebarPanelKind, RightSidebarPanelModel, StatusbarModel, WaterfallPanelModel,
};

fn statusbar() -> StatusbarModel {
    StatusbarModel {
        left: "就绪".to_owned(),
        left_accent: true,
        cpu_percent: None,
        memory_mb: 0.0,
        fps: None,
        right: String::new(),
        gpu: None,
        memory_tip: Default::default(),
    }
}

fn panel_model(convert: bool) -> I2mPanelModel {
    I2mPanelModel {
        title: "图片转 MIDI".to_owned(),
        select_image: "选择图片文件".to_owned(),
        selected_hint: convert.then(|| "选择了一个图片文件".to_owned()),
        config_title: "转换参数".to_owned(),
        rows: vec![
            I2mRowModel {
                label: "Key 范围".to_owned(),
                control: I2mControlModel::KeyRange {
                    start_field: I2mField::StartKey,
                    start_text: "21".to_owned(),
                    end_field: I2mField::EndKey,
                    end_text: "108".to_owned(),
                },
            },
            I2mRowModel {
                label: "目标高度".to_owned(),
                control: I2mControlModel::Input {
                    field: I2mField::TargetHeight,
                    text: String::new(),
                },
            },
            I2mRowModel {
                label: "每像素 tick".to_owned(),
                control: I2mControlModel::Input {
                    field: I2mField::TicksPerPixel,
                    text: "1".to_owned(),
                },
            },
            I2mRowModel {
                label: "颜色数".to_owned(),
                control: I2mControlModel::Input {
                    field: I2mField::ColorCount,
                    text: "16".to_owned(),
                },
            },
            I2mRowModel {
                label: "调色板".to_owned(),
                control: I2mControlModel::Palette {
                    options: vec![
                        "K-Means++".to_owned(),
                        "K-Means".to_owned(),
                        "Octree".to_owned(),
                    ],
                    selected: 0,
                },
            },
        ],
        convert: convert.then(|| I2mConvertModel {
            label: "转换为 MIDI".to_owned(),
            enabled: true,
        }),
    }
}

fn chrome(convert: bool) -> ChromeModel {
    ChromeModel {
        right_sidebar: Some(RightSidebarModel {
            panel_visible: true,
            panel_width: 200.0,
            active: Some(RightSidebarPanelKind::ImageToMidi),
            top_inset: 102.0,
            resizing: false,
            content: Some(RightSidebarPanelModel::ImageToMidi(panel_model(convert))),
            rail: Vec::new(),
        }),
        statusbar: statusbar(),
        ..ChromeModel::default()
    }
}

fn harness(model: ChromeModel) -> (Harness<'static>, Rc<RefCell<Vec<RightSidebarAction>>>) {
    let actions = Rc::new(RefCell::new(Vec::new()));
    let actions_w = actions.clone();
    let mut icons = lumino_ui_egui::icons::IconCache::default();
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1600.0, 900.0))
        .with_accessibility_check(false)
        .build_ui(move |ui| {
            chrome::show_bands(ui, &model, &mut icons);
            if let Some(action) = chrome::right_panel::take_action(ui.ctx()) {
                actions_w.borrow_mut().push(action);
            }
        });
    harness.run();
    (harness, actions)
}

/// 面板几何：内容区 = 面板宽 200 − 6 手柄，右边缘贴住 48px 图标列。
#[test]
fn panel_band_geometry_matches_production() {
    let (harness, _) = harness(chrome(true));
    let rect =
        lumino_ui_egui::chrome::right_panel::panel_rect(&harness.ctx).expect("应记录面板内容矩形");
    // 视口 1600：图标列 48 → 内容右边缘 1552；内容宽 194。
    assert!((rect.right() - 1552.0).abs() < 0.5, "内容右边缘 {rect:?}");
    assert!((rect.width() - 194.0).abs() < 0.5, "内容宽度 {rect:?}");
    assert!((rect.top() - 102.0).abs() < 0.5, "顶边 {rect:?}");
    assert!((rect.bottom() - 880.0).abs() < 0.5, "底边 {rect:?}");

    // 内容区整块占用；左侧 6px 拖拽手柄同样由 egui 独占
    // （`show_handle` 发出 ResizeStarted/ResizeEnded，宽度跟随由宿主处理）。
    let blocked = chrome::menu::take_blocked(&harness.ctx);
    assert!(blocked.contains(&rect), "内容区必须进入占用列表");
    let handle = egui::pos2(rect.left() - 3.0, rect.center().y);
    assert!(
        blocked.iter().any(|block| block.contains(handle)),
        "6px 拖拽手柄必须由 egui 占用（否则同一次按下会被画布再处理一遍）"
    );
}

/// 选择图片按钮 → `SelectImageFile`。
#[test]
fn select_image_button_dispatches() {
    let (mut harness, actions) = harness(chrome(false));
    let button = lumino_ui_egui::chrome::right_panel::button_rect(&harness.ctx, "选择图片文件")
        .expect("选择图片按钮");
    click(&mut harness, button.center());
    assert_eq!(
        actions.borrow().last(),
        Some(&RightSidebarAction::SelectImageFile)
    );
}

/// 配置输入框：键入后回传字段 + 文本。
#[test]
fn config_input_dispatches_field_and_text() {
    let (mut harness, actions) = harness(chrome(false));
    let field =
        lumino_ui_egui::chrome::right_panel::field_rect(&harness.ctx, I2mField::TargetHeight)
            .expect("目标高度输入框");
    click(&mut harness, field.center());
    harness
        .input_mut()
        .events
        .push(egui::Event::Text("24".to_owned()));
    harness.run();
    assert_eq!(
        actions.borrow().last(),
        Some(&RightSidebarAction::I2mConfigTextChanged {
            field: I2mField::TargetHeight,
            text: "24".to_owned(),
        })
    );
}

/// 调色板下拉：选第三项 → `I2mSelectionChanged { Palette, 2 }`。
#[test]
fn palette_combo_dispatches_index() {
    let (mut harness, actions) = harness(chrome(false));
    let fields =
        lumino_ui_egui::chrome::right_panel::field_rect(&harness.ctx, I2mField::ColorCount);
    assert!(fields.is_some(), "前置：字段矩形已记录");
    // 下拉框矩形没有单独暴露：用面板右侧 118 宽、调色板行（第 12 行）中心推算。
    let panel = lumino_ui_egui::chrome::right_panel::panel_rect(&harness.ctx).expect("面板");
    let y = panel.top() + 8.0 + 20.0 + 8.0 + 28.0 + 8.0 + 18.0 + 4.0 + 4.0 * 26.0 + 11.0;
    click(&mut harness, egui::pos2(panel.right() - 8.0 - 59.0, y));
    harness.get_by_label("Octree").click();
    harness.run();
    assert_eq!(
        actions.borrow().last(),
        Some(&RightSidebarAction::I2mSelectionChanged {
            field: lumino_ui_egui::chrome::I2mSelectField::Palette,
            index: 2,
        })
    );
}

/// 转换按钮只在已选择文件时出现；点击回传 `ConvertClicked`。
#[test]
fn convert_button_only_when_file_selected() {
    let (first, _) = harness(chrome(false));
    assert!(
        lumino_ui_egui::chrome::right_panel::button_rect(&first.ctx, "转换为 MIDI").is_none(),
        "未选择文件时不应有转换按钮"
    );
    let (mut harness, actions) = harness(chrome(true));
    let button = lumino_ui_egui::chrome::right_panel::button_rect(&harness.ctx, "转换为 MIDI")
        .expect("转换按钮");
    click(&mut harness, button.center());
    assert_eq!(
        actions.borrow().last(),
        Some(&RightSidebarAction::ConvertClicked)
    );
}

// ── 钢琴瀑布流面板（外部离屏纹理）─────────────────────────────────────

fn waterfall_chrome(texture: Option<egui::TextureId>) -> ChromeModel {
    ChromeModel {
        right_sidebar: Some(RightSidebarModel {
            panel_visible: true,
            panel_width: 200.0,
            active: Some(RightSidebarPanelKind::PianoWaterfall),
            top_inset: 102.0,
            resizing: false,
            content: Some(RightSidebarPanelModel::PianoWaterfall(
                WaterfallPanelModel {
                    title: "钢琴瀑布流预览".to_owned(),
                    empty_hint: "（键盘渲染中或面板不可见）".to_owned(),
                    texture,
                },
            )),
            rail: Vec::new(),
        }),
        statusbar: statusbar(),
        ..ChromeModel::default()
    }
}

/// 面板几何与 I2M / 素材库一致：内容区与 6px 手柄都由 egui 占用。
#[test]
fn waterfall_panel_band_blocks_content_and_keeps_handle() {
    let (harness, actions) = harness(waterfall_chrome(None));
    let rect =
        lumino_ui_egui::chrome::right_panel::panel_rect(&harness.ctx).expect("应记录面板内容矩形");
    assert!((rect.width() - 194.0).abs() < 0.5, "内容宽度 {rect:?}");
    assert!((rect.top() - 102.0).abs() < 0.5, "顶边 {rect:?}");

    let blocked = chrome::menu::take_blocked(&harness.ctx);
    assert!(blocked.contains(&rect), "内容区必须进入占用列表");
    let handle = egui::pos2(rect.left() - 3.0, rect.center().y);
    assert!(
        blocked.iter().any(|block| block.contains(handle)),
        "6px 拖拽手柄必须由 egui 占用"
    );
    assert!(actions.borrow().is_empty(), "面板本身不应产生动作");
}

/// 带外部纹理 ID 时同样只占内容区，且不会触发任何回传动作。
#[test]
fn waterfall_panel_accepts_external_texture() {
    let (mut harness, actions) = harness(waterfall_chrome(Some(egui::TextureId::User(0x4C55))));
    let rect =
        lumino_ui_egui::chrome::right_panel::panel_rect(&harness.ctx).expect("应记录面板内容矩形");
    // 点内容区中心：只被 egui 吃掉，没有动作。
    click(&mut harness, rect.center());
    assert!(actions.borrow().is_empty(), "瀑布流面板没有可回传动作");
    let blocked = chrome::menu::take_blocked(&harness.ctx);
    assert!(blocked.contains(&rect));
}

// ── 事件列表面板 ───────────────────────────────────────────────────────

fn event_list_filter_items() -> Vec<EventListFilterItemModel> {
    vec![
        EventListFilterItemModel {
            kind: EventListFilterKind::Notes,
            label: "音符".to_owned(),
            checked: false,
            separator_before: false,
        },
        EventListFilterItemModel {
            kind: EventListFilterKind::Automation,
            label: "自动化".to_owned(),
            checked: false,
            separator_before: false,
        },
        EventListFilterItemModel {
            kind: EventListFilterKind::ProgramChange,
            label: "音色切换".to_owned(),
            checked: false,
            separator_before: true,
        },
        EventListFilterItemModel {
            kind: EventListFilterKind::Text,
            label: "文本".to_owned(),
            checked: false,
            separator_before: false,
        },
        EventListFilterItemModel {
            kind: EventListFilterKind::Tempo,
            label: "速度".to_owned(),
            checked: false,
            separator_before: true,
        },
        EventListFilterItemModel {
            kind: EventListFilterKind::TimeSignature,
            label: "拍号".to_owned(),
            checked: false,
            separator_before: false,
        },
        EventListFilterItemModel {
            kind: EventListFilterKind::KeySignature,
            label: "调号".to_owned(),
            checked: false,
            separator_before: false,
        },
        EventListFilterItemModel {
            kind: EventListFilterKind::Markers,
            label: "标记".to_owned(),
            checked: false,
            separator_before: true,
        },
    ]
}

fn event_list_model() -> EventListPanelModel {
    EventListPanelModel {
        scope: EventListScopeModel::Global,
        scope_choices: std::sync::Arc::new(vec![
            EventListScopeChoiceModel {
                scope: EventListScopeModel::Global,
                label: "全局".to_owned(),
            },
            EventListScopeChoiceModel {
                scope: EventListScopeModel::Conductor,
                label: "Conductor".to_owned(),
            },
            EventListScopeChoiceModel {
                scope: EventListScopeModel::Track(1),
                label: "音轨 1".to_owned(),
            },
        ]),
        filter_items: event_list_filter_items(),
        filter_active: false,
        filter_title: "筛选".to_owned(),
        column_position: "位置".to_owned(),
        column_kind: "类型".to_owned(),
        column_detail: "详情".to_owned(),
        rows: vec![
            EventListRowModel {
                position: "1:1:1".to_owned(),
                kind: "音符".to_owned(),
                detail: "C4 力度 100".to_owned(),
                tick: 384,
                track: Some(1),
                note: Some(EventListNoteRef {
                    start_tick: 384,
                    end_tick: 768,
                    key: 60,
                    velocity: 100,
                    release_velocity: 64,
                    channel: 0,
                }),
                selected: false,
            },
            EventListRowModel {
                position: "2:1:1".to_owned(),
                kind: "速度".to_owned(),
                detail: "120 BPM".to_owned(),
                tick: 1536,
                track: None,
                note: None,
                selected: false,
            },
            EventListRowModel {
                position: "3:1:1".to_owned(),
                kind: "音符".to_owned(),
                detail: "E4 力度 90".to_owned(),
                tick: 1920,
                track: Some(1),
                note: Some(EventListNoteRef {
                    start_tick: 1920,
                    end_tick: 2040,
                    key: 64,
                    velocity: 90,
                    release_velocity: 64,
                    channel: 0,
                }),
                selected: false,
            },
            EventListRowModel {
                position: "4:1:1".to_owned(),
                kind: "音符".to_owned(),
                detail: "G4 力度 80".to_owned(),
                tick: 2304,
                track: Some(1),
                note: Some(EventListNoteRef {
                    start_tick: 2304,
                    end_tick: 2400,
                    key: 67,
                    velocity: 80,
                    release_velocity: 64,
                    channel: 0,
                }),
                selected: false,
            },
        ],
        empty_hint: Some("没有符合筛选条件的事件".to_owned()),
        page: 1,
        total_pages: 3,
        total_rows: 120,
        page_label: "第 1 / 3 页".to_owned(),
        count_label: "共 120 条".to_owned(),
        prev_label: "上一页".to_owned(),
        next_label: "下一页".to_owned(),
        has_prev: false,
        has_next: true,
        view_key: 1,
        selection_epoch: 0,
        reveal_row: None,
        context_menu: None,
    }
}

fn event_list_row_rect(harness: &Harness<'static>, index: usize) -> egui::Rect {
    let key = format!("event-list:row:{index}");
    lumino_ui_egui::chrome::right_panel::rect(&harness.ctx, &key).expect("应记录事件行矩形")
}

fn selected_event_list_rows(harness: &Harness<'static>) -> Vec<usize> {
    lumino_ui_egui::chrome::right_panel::event_list_selected_rows(&harness.ctx)
}

fn event_list_chrome(model: EventListPanelModel) -> ChromeModel {
    ChromeModel {
        right_sidebar: Some(RightSidebarModel {
            panel_visible: true,
            panel_width: 200.0,
            active: Some(RightSidebarPanelKind::EventList),
            top_inset: 102.0,
            resizing: false,
            content: Some(RightSidebarPanelModel::EventList(Arc::new(model))),
            rail: Vec::new(),
        }),
        statusbar: statusbar(),
        ..ChromeModel::default()
    }
}

/// 事件列表面板几何与占用：内容区宽约 194、top 102，整块与 6px 手柄均进入占用列表。
#[test]
fn event_list_panel_geometry_blocks_content() {
    let (harness, actions) = harness(event_list_chrome(event_list_model()));
    let rect = lumino_ui_egui::chrome::right_panel::panel_rect(&harness.ctx)
        .expect("应记录事件列表面板矩形");
    assert!((rect.width() - 194.0).abs() < 0.5, "内容宽度 {rect:?}");
    assert!((rect.top() - 102.0).abs() < 0.5, "顶边 {rect:?}");
    let blocked = chrome::menu::take_blocked(&harness.ctx);
    assert!(blocked.contains(&rect), "事件列表内容区必须进入占用列表");
    let handle = egui::pos2(rect.left() - 3.0, rect.center().y);
    assert!(
        blocked.iter().any(|block| block.contains(handle)),
        "6px 拖拽手柄必须由 egui 占用"
    );
    assert!(actions.borrow().is_empty(), "初始帧不应产生动作");
}

/// 点击第 0 行：回传 `EventListRowClicked`，tick / track / note 与模型一致。
#[test]
fn event_list_row_click_dispatches_note_ref() {
    let model = event_list_model();
    let expected_tick = model.rows[0].tick;
    let expected_track = model.rows[0].track;
    let expected_note = model.rows[0].note;
    let (mut harness, actions) = harness(event_list_chrome(model));
    let row = lumino_ui_egui::chrome::right_panel::rect(&harness.ctx, "event-list:row:0")
        .expect("应记录事件列表第 0 行");
    click(&mut harness, row.center());
    assert_eq!(
        actions.borrow().last(),
        Some(&RightSidebarAction::EventListRowClicked {
            tick: expected_tick,
            track: expected_track,
            note: expected_note,
        })
    );
}

/// 点击第 0 行：选中本行并保持跳转动作；再点第 1 行单选迁移。
#[test]
fn event_list_row_click_selects_single_row_and_jumps() {
    let (mut harness, actions) = harness(event_list_chrome(event_list_model()));
    let row0 = event_list_row_rect(&harness, 0);
    click(&mut harness, row0.center());
    assert_eq!(selected_event_list_rows(&harness), vec![0]);
    assert_eq!(
        actions.borrow().last(),
        Some(&RightSidebarAction::EventListRowClicked {
            tick: 384,
            track: Some(1),
            note: event_list_model().rows[0].note,
        })
    );
    let row1 = event_list_row_rect(&harness, 1);
    click(&mut harness, row1.center());
    assert_eq!(selected_event_list_rows(&harness), vec![1]);
}

/// 从第 0 行向下拖到第 2 行：连续框选 0..=2，拖拽过程只同步音符多选、不触发跳转。
#[test]
fn event_list_row_drag_selects_contiguous_range() {
    let model = event_list_model();
    let note = |index: usize| EventListSelectionNote {
        track: model.rows[index].track,
        note: model.rows[index].note.expect("测试行应为音符"),
    };
    let expected = vec![note(0), note(2)];
    let (mut harness, actions) = harness(event_list_chrome(model));
    let (row0, row2) = (
        event_list_row_rect(&harness, 0),
        event_list_row_rect(&harness, 2),
    );
    press(&mut harness, row0.center());
    move_to(&mut harness, row2.center());
    assert_eq!(
        selected_event_list_rows(&harness),
        vec![0, 1, 2],
        "拖拽中应实时框选连续行"
    );
    assert_eq!(
        actions.borrow().last(),
        Some(&RightSidebarAction::EventListSelectionChanged {
            notes: expected,
            from_drag: true,
            drag_started: true,
        }),
        "拖拽框选应同步选中行中的音符（跳过非音符行）并标记拖动开始"
    );
    release(&mut harness, row2.center());
    assert_eq!(selected_event_list_rows(&harness), vec![0, 1, 2]);
    assert!(
        actions
            .borrow()
            .iter()
            .all(|action| matches!(action, RightSidebarAction::EventListSelectionChanged { .. })),
        "拖拽过程不得触发逐行跳转"
    );
}

/// 卷帘选区同步显露：模型要求显露第 250 行时，列表应滚动使其进入视口
/// （无显露请求时该行在虚拟化下根本不渲染、无矩形记录）。
#[test]
fn event_list_reveal_row_scrolls_target_row_into_view() {
    let mut model = event_list_model();
    model.rows = (0..300u32)
        .map(|i| EventListRowModel {
            position: format!("{i}"),
            kind: "音符".to_owned(),
            detail: "C4".to_owned(),
            tick: i * 10,
            track: Some(1),
            note: Some(EventListNoteRef {
                start_tick: i * 10,
                end_tick: i * 10 + 5,
                key: 60,
                velocity: 100,
                release_velocity: 64,
                channel: 0,
            }),
            selected: false,
        })
        .collect();
    model.view_key = 42;
    model.selection_epoch = 1;
    model.reveal_row = Some(250);
    let (mut harness, _) = harness(event_list_chrome(model));
    harness.run();
    harness.run();
    let panel = lumino_ui_egui::chrome::right_panel::panel_rect(&harness.ctx)
        .expect("应记录事件列表面板矩形");
    let row250 = event_list_row_rect(&harness, 250);
    assert!(
        row250.center().y > panel.top() && row250.center().y < panel.bottom(),
        "显露行应滚动进入面板视口内，行矩形 {row250:?} 面板 {panel:?}"
    );
}

/// 下一页按钮回传 `EventListPageMoved(1)`；`has_next = false` 时置灰且不发。
#[test]
fn event_list_page_buttons_dispatch_and_disable() {
    let (mut enabled_harness, actions) = harness(event_list_chrome(event_list_model()));
    let next = lumino_ui_egui::chrome::right_panel::rect(&enabled_harness.ctx, "event-list:next")
        .expect("应记录下一页按钮");
    click(&mut enabled_harness, next.center());
    assert_eq!(
        actions.borrow().last(),
        Some(&RightSidebarAction::EventListPageMoved(1))
    );

    let mut disabled_model = event_list_model();
    disabled_model.has_next = false;
    let (mut disabled, disabled_actions) = harness(event_list_chrome(disabled_model));
    let next = lumino_ui_egui::chrome::right_panel::rect(&disabled.ctx, "event-list:next")
        .expect("禁用状态也应记录下一页按钮");
    click(&mut disabled, next.center());
    assert!(
        disabled_actions.borrow().is_empty(),
        "下一页禁用时不得回传动作"
    );
}

/// 筛选弹层：点击筛选按钮展开后点击 Notes 项，回传取反后的勾选状态。
#[test]
fn event_list_filter_popup_toggles_item() {
    let (mut harness, actions) = harness(event_list_chrome(event_list_model()));
    let filter = lumino_ui_egui::chrome::right_panel::rect(&harness.ctx, "event-list:filter")
        .expect("应记录筛选按钮");
    click(&mut harness, filter.center());
    harness.run();
    let item = lumino_ui_egui::chrome::right_panel::rect(&harness.ctx, "event-list:filter:Notes")
        .expect("筛选弹层应记录 Notes 选项");
    click(&mut harness, item.center());
    assert_eq!(
        actions.borrow().last(),
        Some(&RightSidebarAction::EventListFilterToggled {
            kind: EventListFilterKind::Notes,
            enabled: true,
        })
    );
}

/// 作用范围弹层：点击 scope 控件展开后选择 Conductor 项。
#[test]
fn event_list_scope_popup_selects_conductor_scope() {
    let (mut harness, actions) = harness(event_list_chrome(event_list_model()));
    let scope = lumino_ui_egui::chrome::right_panel::rect(&harness.ctx, "event-list:scope")
        .expect("应记录 scope 控件");
    click(&mut harness, scope.center());
    harness.run();
    let choice =
        lumino_ui_egui::chrome::right_panel::rect(&harness.ctx, "event-list:scope-choice:1")
            .expect("scope 弹层应记录第 2 个选项");
    click(&mut harness, choice.center());
    assert_eq!(
        actions.borrow().last(),
        Some(&RightSidebarAction::EventListScopeChanged(
            EventListScopeModel::Conductor
        ))
    );
}

/// 作用范围弹层：点击 scope 控件展开后选择第 3 项（`Track(1)`）。
#[test]
fn event_list_scope_popup_selects_track_scope() {
    let (mut harness, actions) = harness(event_list_chrome(event_list_model()));
    let scope = lumino_ui_egui::chrome::right_panel::rect(&harness.ctx, "event-list:scope")
        .expect("应记录 scope 控件");
    click(&mut harness, scope.center());
    harness.run();
    let choice =
        lumino_ui_egui::chrome::right_panel::rect(&harness.ctx, "event-list:scope-choice:2")
            .expect("scope 弹层应记录第 3 个选项");
    click(&mut harness, choice.center());
    assert_eq!(
        actions.borrow().last(),
        Some(&RightSidebarAction::EventListScopeChanged(
            EventListScopeModel::Track(1)
        ))
    );
}

/// 图标列回退为四项：最下方第 4 个图标点击回传 `RailClicked(EventList)`。
#[test]
fn event_list_rail_fallback_clicks_fourth_icon() {
    let (mut harness, actions) = harness(event_list_chrome(event_list_model()));
    let pos = egui::pos2(1600.0 - 24.0, 102.0 + 3.0 * (48.0 + 2.0) + 24.0);
    click(&mut harness, pos);
    assert_eq!(
        actions.borrow().last(),
        Some(&RightSidebarAction::RailClicked(
            RightSidebarPanelKind::EventList
        ))
    );
}

/// 副键单击：镜像 `common::click` 的追加式事件注入，仅按钮换 Secondary。
fn secondary_click(harness: &mut Harness<'static>, pos: egui::Pos2) {
    let btn = |pressed: bool| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Secondary,
        pressed,
        modifiers: egui::Modifiers::default(),
    };
    let events = &mut harness.input_mut().events;
    events.push(egui::Event::PointerMoved(pos));
    events.push(btn(true));
    events.push(btn(false));
    harness.run();
}

/// 右键第 0 行：发出开菜单动作（载荷为该行音符），行选中单行且不发跳转动作。
#[test]
fn event_list_row_secondary_click_opens_context_menu() {
    let model = event_list_model();
    let expected_note = model.rows[0].note;
    let (mut harness, actions) = harness(event_list_chrome(model));
    let row = event_list_row_rect(&harness, 0);
    secondary_click(&mut harness, row.center());
    assert_eq!(
        selected_event_list_rows(&harness),
        vec![0],
        "右键应单选该行"
    );
    let borrowed = actions.borrow().clone();
    let Some(RightSidebarAction::EventListContextMenuOpened {
        notes,
        tick,
        track,
        note,
        x,
        y,
    }) = borrowed.last()
    else {
        panic!("右键行应发出打开菜单动作，实际动作: {borrowed:?}");
    };
    assert_eq!((*tick, *track, *note), (384, Some(1), expected_note));
    assert_eq!(notes.len(), 1, "未选行右键载荷应为该行自身音符");
    assert_eq!(notes[0].note.key, 60);
    assert!(*x > 0.0 && *y > 0.0, "坐标应为面板局部正值");
    let jumped = actions
        .borrow()
        .iter()
        .any(|a| matches!(a, RightSidebarAction::EventListRowClicked { .. }));
    assert!(!jumped, "右键不得触发行跳转");
}

fn event_list_context_menu_model() -> EventListContextMenuModel {
    let item = |kind, label: &str, enabled, hint: &str| EventListMenuItemModel {
        kind,
        label: label.to_owned(),
        enabled,
        hint: hint.to_owned(),
    };
    EventListContextMenuModel {
        x: 8.0,
        y: 8.0,
        items: vec![
            item(EventListMenuItemKind::Cut, "剪切", true, ""),
            item(EventListMenuItemKind::Delete, "删除", true, ""),
            item(
                EventListMenuItemKind::BatchEdit,
                "批量编辑",
                false,
                "请先选中音符",
            ),
        ],
    }
}

/// 菜单打开态：点条目回传条目动作；点菜单外背板回传关闭动作。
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
