//! 侧边栏单测 —— 编排模式 / 面板互斥 / 右键菜单 / 颜色选择
//!
//! 与 `roll_bar_tests` 拆分，避免单测模块超 600 行。

use crate::sidebar::*;
use lumino_message::TrackContextMenuItem;

/// 音轨总览模式下：选中音轨不应强制打开侧边栏面板
#[test]
fn test_arrangement_mode_set_selected_track_does_not_open_panel() {
    let mut sidebar = Sidebar::new();
    sidebar.route = Route::Arrangement;
    sidebar.panel_visible = false;

    sidebar.set_selected_track(1);

    assert_eq!(sidebar.selected_track, 1);
    assert!(
        !sidebar.panel_visible,
        "Arrangement 模式下 set_selected_track 不应打开面板"
    );
}

/// 非音轨总览模式下：选中音轨应打开侧边栏面板
#[test]
fn test_non_arrangement_mode_set_selected_track_opens_panel() {
    let mut sidebar = Sidebar::new();
    sidebar.route = Route::File;
    sidebar.panel_visible = false;

    sidebar.set_selected_track(1);

    assert_eq!(sidebar.selected_track, 1);
    assert!(
        sidebar.panel_visible,
        "非 Arrangement 模式下 set_selected_track 应打开面板"
    );
}

/// 音轨总览模式下：PanelToggled 事件不应打开面板
#[test]
fn test_arrangement_mode_panel_toggled_keeps_panel_closed() {
    let mut sidebar = Sidebar::new();
    sidebar.route = Route::Arrangement;
    sidebar.panel_visible = false;

    sidebar.update(Event::PanelToggled(Route::Arrangement));

    assert!(
        !sidebar.panel_visible,
        "Arrangement 模式下 PanelToggled 不应打开面板"
    );
}

/// 音轨总览模式下：RouteUpdated 事件不应打开面板
#[test]
fn test_arrangement_mode_route_updated_keeps_panel_closed() {
    let mut sidebar = Sidebar::new();
    sidebar.route = Route::File;
    sidebar.panel_visible = true;

    sidebar.update(Event::RouteUpdated(Route::Arrangement));

    assert!(
        !sidebar.panel_visible,
        "切换到 Arrangement 路由时应关闭面板"
    );
}

/// 音轨总览模式下：TrackSelected 事件不应打开面板
#[test]
fn test_arrangement_mode_track_selected_keeps_panel_closed() {
    let mut sidebar = Sidebar::new();
    sidebar.route = Route::Arrangement;
    sidebar.panel_visible = false;

    sidebar.update(Event::TrackSelected(1));

    assert_eq!(sidebar.selected_track, 1);
    assert!(
        !sidebar.panel_visible,
        "Arrangement 模式下 TrackSelected 不应打开面板"
    );
}

/// 工程走带组按钮与音轨列表、自动化面板互斥：打开走带时关闭后两者
#[test]
fn test_arrangement_button_closes_file_and_automation_panels() {
    let mut sidebar = Sidebar::new();
    // 初始钢琴卷帘状态：音轨列表面板与自动化面板均打开
    sidebar.panel_visible = true;
    sidebar.panel_route = Route::File;
    sidebar.automation_panel_visible = true;
    sidebar.piano_roll_visible = true;

    // 工程走带现在通过工程组按钮进入
    sidebar.update(Event::GroupToggled(GroupId::Project));

    assert_eq!(sidebar.route, Route::Arrangement);
    assert!(!sidebar.panel_visible, "进入工程走带后音轨列表面板应关闭");
    assert!(
        !sidebar.automation_panel_visible,
        "进入工程走带后自动化面板应关闭"
    );
    assert!(!sidebar.piano_roll_visible, "进入工程走带后钢琴卷帘应隐藏");
}

/// 再次点击工程组按钮：关闭工程走带并回到空白主区域，**不**跳到钢琴卷帘。
/// 卷帘子按钮状态在进入走带前已保存，重新点开卷帘组时才恢复。
#[test]
fn test_arrangement_button_closes_to_blank_and_preserves_piano_roll_state() {
    let mut sidebar = Sidebar::new();
    sidebar.panel_visible = true;
    sidebar.panel_route = Route::File;
    sidebar.automation_panel_visible = true;
    sidebar.piano_roll_visible = true;

    // 进入工程走带
    sidebar.update(Event::GroupToggled(GroupId::Project));
    // 再次点击 = 关闭走带（不是切到钢琴卷帘）
    sidebar.update(Event::GroupToggled(GroupId::Project));

    assert_eq!(sidebar.route, Route::File, "关闭走带后不应残留走带路由");
    assert_eq!(sidebar.active_group, None, "关闭走带后不应残留激活分组");
    assert!(
        !sidebar.piano_roll_visible,
        "关闭走带应回到空白主区域，不得跳转到钢琴卷帘"
    );
    assert!(!sidebar.panel_visible, "关闭走带后不应残留音轨列表面板");
    assert!(!sidebar.automation_panel_visible);

    // 主动点开卷帘组时，才恢复进入走带前保存的子按钮状态
    sidebar.update(Event::GroupToggled(GroupId::PianoRoll));
    assert!(sidebar.piano_roll_visible, "点开卷帘组后应显示钢琴卷帘");
    assert!(sidebar.panel_visible, "应恢复音轨列表面板打开状态");
    assert_eq!(sidebar.panel_route, Route::File);
    assert!(sidebar.automation_panel_visible, "应恢复自动化面板打开状态");
}

/// 再次点击钢琴卷帘组父按钮：直接关闭钢琴卷帘并进入空白主区域；
/// 再点一次恢复之前的子按钮状态（默认音轨列表打开）。
#[test]
fn test_piano_roll_group_button_toggles_panel_closed() {
    let mut sidebar = Sidebar::new();
    assert!(sidebar.piano_roll_visible, "默认应处于钢琴卷帘");
    assert_eq!(sidebar.active_group, Some(GroupId::PianoRoll));

    sidebar.update(Event::GroupToggled(GroupId::PianoRoll));

    assert!(!sidebar.piano_roll_visible, "再次点击父按钮应关闭钢琴卷帘");
    assert!(!sidebar.panel_visible, "关闭分组后不应残留音轨面板");
    assert_eq!(sidebar.active_group, None, "关闭后不应残留激活分组");

    sidebar.update(Event::GroupToggled(GroupId::PianoRoll));

    assert!(sidebar.piano_roll_visible, "再次点击应重新打开钢琴卷帘");
    assert!(sidebar.panel_visible, "应恢复关闭前的音轨列表面板");
    assert_eq!(sidebar.active_group, Some(GroupId::PianoRoll));
}

/// 主窗口启动默认态：所有分组关闭，主区域留给「无面板」第一屏；
/// 第一次点开钢琴卷帘组时，主视图 + 音轨列表一起回来。
#[test]
fn test_startup_first_screen_state_and_restore() {
    let mut sidebar = Sidebar::new();
    sidebar.enter_first_screen();

    assert_eq!(sidebar.active_group, None, "启动态不应激活任何分组");
    assert!(!sidebar.piano_roll_visible, "启动态不应打开钢琴卷帘");
    assert!(!sidebar.panel_visible, "启动态不应打开左侧面板");
    assert!(!sidebar.automation_panel_visible);
    assert_eq!(sidebar.route, Route::File);

    sidebar.update(Event::GroupToggled(GroupId::PianoRoll));

    assert!(sidebar.piano_roll_visible, "点开卷帘组后主视图应出现");
    assert!(sidebar.panel_visible, "首次点开应直接带回音轨列表");
    assert_eq!(sidebar.active_group, Some(GroupId::PianoRoll));
}

/// 在工程走带界面点击音轨列表按钮：退出走带并恢复钢琴卷帘状态，同时打开音轨列表
#[test]
fn test_file_button_exits_arrangement_and_restores_state() {
    let mut sidebar = Sidebar::new();
    sidebar.panel_visible = true;
    sidebar.panel_route = Route::File;
    sidebar.automation_panel_visible = true;

    sidebar.update(Event::GroupToggled(GroupId::Project));
    // 在工程组中点击音轨列表按钮：跨组点击，应切回钢琴卷帘组并打开音轨列表
    sidebar.update(Event::PanelToggled(Route::File));

    assert_eq!(sidebar.route, Route::File);
    assert!(sidebar.panel_visible, "音轨列表面板应被打开");
    assert_eq!(sidebar.panel_route, Route::File);
    assert!(sidebar.automation_panel_visible, "自动化面板状态应被保留");
}

/// 在工程走带界面点击自动化面板按钮：退出走带并开启自动化面板
#[test]
fn test_automation_button_exits_arrangement_and_turns_on_automation() {
    let mut sidebar = Sidebar::new();
    sidebar.panel_visible = true;
    sidebar.panel_route = Route::File;
    sidebar.automation_panel_visible = false;

    sidebar.update(Event::GroupToggled(GroupId::Project));
    sidebar.update(Event::AutomationPanelToggled);

    assert_ne!(sidebar.route, Route::Arrangement, "应退出工程走带");
    assert!(sidebar.automation_panel_visible, "自动化面板应被打开");
    assert!(sidebar.piano_roll_visible, "应恢复钢琴卷帘显示");
}

/// 从工程走带界面切换到其他分组再切回，应保留钢琴卷帘子按钮状态
#[test]
fn test_group_switch_from_arrangement_preserves_piano_roll_state() {
    let mut sidebar = Sidebar::new();
    sidebar.panel_visible = true;
    sidebar.panel_route = Route::File;
    sidebar.automation_panel_visible = true;

    sidebar.update(Event::GroupToggled(GroupId::Project));
    sidebar.update(Event::GroupToggled(GroupId::Waterfall));
    sidebar.update(Event::GroupToggled(GroupId::PianoRoll));

    assert_eq!(sidebar.route, Route::File);
    assert!(sidebar.panel_visible, "切回钢琴卷帘组后音轨列表面板应恢复");
    assert!(
        sidebar.automation_panel_visible,
        "切回钢琴卷帘组后自动化面板状态应恢复"
    );
}

/// 右键菜单打开时记录目标音轨并清除内联编辑状态
#[test]
fn test_track_context_menu_opened_sets_target() {
    let mut sidebar = Sidebar::new();
    sidebar.renaming_track = Some((1, "Old".to_string()));
    sidebar.color_picking_track = Some(1);

    sidebar.update(Event::TrackContextMenuOpened(1));

    assert_eq!(sidebar.track_context_menu.target_track_id, Some(1));
    assert!(sidebar.renaming_track.is_none());
    assert!(sidebar.color_picking_track.is_none());
}

/// 打开音轨右键菜单必须关闭面板空白菜单
///
/// 回归：右键流程若残留 `panel_context_menu.is_open`，会被音轨菜单遮住；
/// 选完端口/通道、菜单关闭后残留「找回删除音轨」浮层。
#[test]
fn test_track_context_menu_opened_closes_panel_menu() {
    let mut sidebar = Sidebar::new();
    sidebar.panel_context_menu.is_open = true;
    sidebar.panel_context_menu.mouse_pos = Some((10.0, 20.0));

    sidebar.update(Event::TrackContextMenuOpened(1));

    assert!(
        !sidebar.panel_context_menu.is_open,
        "音轨菜单与面板空白菜单必须互斥（防残留浮层）"
    );
}

/// 打开必须保留 Host 先行写入的光标快照（菜单已打开时再次右键靠它刷新落点）
#[test]
fn test_track_context_menu_opened_preserves_mouse_pos() {
    let mut sidebar = Sidebar::new();
    sidebar.set_track_context_menu_pos(120.0, 140.0);

    sidebar.update(Event::TrackContextMenuOpened(1));

    assert_eq!(sidebar.track_context_menu.target_track_id, Some(1));
    assert_eq!(
        sidebar.track_context_menu.mouse_pos,
        Some((120.0, 140.0)),
        "打开处理器不得覆盖 Host 捕获的光标位置"
    );
}

/// 关闭右键菜单后目标音轨被清空
#[test]
fn test_track_context_menu_closed_clears_target() {
    let mut sidebar = Sidebar::new();
    sidebar.update(Event::TrackContextMenuOpened(1));
    sidebar.update(Event::TrackContextMenuClosed);

    assert!(sidebar.track_context_menu.target_track_id.is_none());
}

/// 删除菜单项会移除可删除音轨并保持选中音轨有效
#[test]
fn test_track_context_menu_delete_removes_track() {
    let mut sidebar = Sidebar::new();
    sidebar.selected_track = 1;

    sidebar.update(Event::TrackContextMenuItemClicked(
        1,
        TrackContextMenuItem::Delete,
    ));

    assert!(!sidebar.tracks.iter().any(|t| t.id == 1));
    assert_eq!(sidebar.selected_track, sidebar.tracks[0].id);
}

/// 不可删除的音轨不会被删除
#[test]
fn test_track_context_menu_delete_respects_can_delete() {
    let mut sidebar = Sidebar::new();
    let conductor_id = sidebar.tracks[0].id;
    assert!(!sidebar.tracks[0].can_delete);

    sidebar.update(Event::TrackContextMenuItemClicked(
        conductor_id,
        TrackContextMenuItem::Delete,
    ));

    assert!(sidebar.tracks.iter().any(|t| t.id == conductor_id));
}

/// 重命名流程会更新音轨名称
#[test]
fn test_track_rename_flow_updates_name() {
    let mut sidebar = Sidebar::new();
    let track_id = sidebar.tracks[1].id;

    sidebar.update(Event::TrackRenameStarted(track_id));
    assert_eq!(
        sidebar
            .renaming_track
            .as_ref()
            .expect("重命名中的音轨应存在")
            .1,
        "Setup"
    );

    sidebar.update(Event::TrackRenameChanged(track_id, "New Name".to_string()));
    assert_eq!(
        sidebar
            .renaming_track
            .as_ref()
            .expect("重命名中的音轨应存在")
            .1,
        "New Name"
    );

    sidebar.update(Event::TrackRenameConfirmed(track_id));
    assert_eq!(
        sidebar
            .tracks
            .iter()
            .find(|t| t.id == track_id)
            .expect("应找到目标音轨")
            .name,
        "New Name"
    );
    assert!(sidebar.renaming_track.is_none());
}

/// 取消重命名不会修改音轨名称
#[test]
fn test_track_rename_cancelled_leaves_name() {
    let mut sidebar = Sidebar::new();
    let track_id = sidebar.tracks[1].id;
    let original_name = sidebar.tracks[1].name.clone();

    sidebar.update(Event::TrackRenameStarted(track_id));
    sidebar.update(Event::TrackRenameChanged(track_id, "New Name".to_string()));
    sidebar.update(Event::TrackRenameCancelled(track_id));

    assert_eq!(
        sidebar
            .tracks
            .iter()
            .find(|t| t.id == track_id)
            .expect("应找到目标音轨")
            .name,
        original_name
    );
    assert!(sidebar.renaming_track.is_none());
}

/// 颜色选择会设置音轨选项卡颜色
#[test]
fn test_track_color_selected_sets_color() {
    use lumino_ui_core::geom::Color;

    let mut sidebar = Sidebar::new();
    let track_id = sidebar.tracks[1].id;
    let color = Color::from_rgb(0.5, 0.5, 0.5);

    sidebar.update(Event::TrackContextMenuItemClicked(
        track_id,
        TrackContextMenuItem::SetColor,
    ));
    assert_eq!(sidebar.color_picking_track, Some(track_id));

    sidebar.update(Event::TrackColorSelected(track_id, color));
    assert_eq!(
        sidebar
            .tracks
            .iter()
            .find(|t| t.id == track_id)
            .expect("应找到目标音轨")
            .color,
        Some(color)
    );
    assert!(sidebar.color_picking_track.is_none());
}

/// 重置颜色会清除音轨选项卡颜色并关闭选择器
#[test]
fn test_track_color_reset_clears_color() {
    use lumino_ui_core::geom::Color;

    let mut sidebar = Sidebar::new();
    let track_id = sidebar.tracks[1].id;

    sidebar.update(Event::TrackContextMenuItemClicked(
        track_id,
        TrackContextMenuItem::SetColor,
    ));
    sidebar.update(Event::TrackColorSelected(
        track_id,
        Color::from_rgb(0.5, 0.5, 0.5),
    ));
    assert!(
        sidebar
            .tracks
            .iter()
            .find(|t| t.id == track_id)
            .expect("应找到目标音轨")
            .color
            .is_some()
    );

    sidebar.update(Event::TrackContextMenuItemClicked(
        track_id,
        TrackContextMenuItem::SetColor,
    ));
    sidebar.update(Event::TrackColorReset(track_id));
    assert!(
        sidebar
            .tracks
            .iter()
            .find(|t| t.id == track_id)
            .expect("应找到目标音轨")
            .color
            .is_none()
    );
    assert!(sidebar.color_picking_track.is_none());
}
