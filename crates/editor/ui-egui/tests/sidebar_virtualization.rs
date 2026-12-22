//! 左侧栏音轨列表虚拟化回归：只渲染视口内可见行，滚动后可命中远端行。
//!
//! 真机 224M 音符 MIDI（25,384 轨）实测：无虚拟化时 `egui.sidebar.track_rows`
//! 占 511 ms/帧（≈97% 帧时间）。这里钉死两条契约：
//! 1. 1000 轨模型下，视口外的行不进入占用区（没有逐行构建）；
//! 2. 滚轮滚到底后，远端行可正常点击并回传其音轨 ID。

mod common;

use std::sync::Arc;

use egui::{Event, MouseWheelSource, MouseWheelUnit, Pos2};
use lumino_ui_egui::chrome::sidebar::SidebarPanelAction;
use lumino_ui_egui::chrome::{SidebarModel, SidebarPanel, menu};
use lumino_ui_egui::layout;

fn model(count: usize) -> SidebarModel {
    let tracks = (0..count)
        .map(|index| {
            common::sidebar_track(
                100 + index,
                &format!("A{:02}", index % 16 + 1),
                &format!("Track {index}"),
                index == 0,
            )
        })
        .collect();
    SidebarModel {
        panel_visible: true,
        panel_width: 200.0,
        panel: SidebarPanel::Tracks,
        tracks: Arc::new(tracks),
        track_list_title: "音轨列表".to_owned(),
        add_track_label: "添加音轨".to_owned(),
        ..SidebarModel::default()
    }
}

fn row_center(index: usize) -> Pos2 {
    let top = layout::TRACK_LIST_HEADER_H + layout::TRACK_ROW_H * index as f32;
    Pos2::new(
        layout::ROUTE_BAR_W + 8.0 + 80.0,
        top + layout::TRACK_ROW_H / 2.0,
    )
}

#[test]
fn large_track_list_only_builds_visible_rows() {
    let (h, _actions) = common::sidebar_harness(model(1000));
    let blocked = menu::take_blocked(&h.ctx);
    assert!(
        blocked.iter().any(|rect| rect.contains(row_center(0))),
        "首行可见，必须进入占用区"
    );
    assert!(
        !blocked.iter().any(|rect| rect.contains(row_center(500))),
        "第 500 行在视口外，不应被布局/占用（虚拟化回归）"
    );
    // 占用区按帧累积（harness 不走 `show_first_screen` 的逐帧清空），
    // 按几何去重后只应剩「可见行 + 少量面板矩形」，远小于 1000 行。
    let unique: std::collections::HashSet<(u32, u32, u32, u32)> = blocked
        .iter()
        .map(|rect| {
            (
                rect.min.x.to_bits(),
                rect.min.y.to_bits(),
                rect.max.x.to_bits(),
                rect.max.y.to_bits(),
            )
        })
        .collect();
    assert!(
        unique.len() < 60,
        "去重后占用区应只与可见行相关（1000 轨模型实际 {} 个）",
        unique.len()
    );
}

#[test]
fn scrolling_reaches_far_rows_and_clicks_report_track_id() {
    let (mut h, actions) = common::sidebar_harness(model(1000));
    // 指针悬停在列表内再滚轮向下：ScrollArea 只处理指针所在的滚动区。
    h.input_mut().events.push(Event::PointerMoved(Pos2::new(
        layout::ROUTE_BAR_W + 80.0,
        300.0,
    )));
    for _ in 0..4 {
        h.input_mut().events.push(Event::MouseWheel {
            unit: MouseWheelUnit::Line,
            delta: egui::vec2(0.0, -300.0),
            phase: egui::TouchPhase::Move,
            source: MouseWheelSource::Wheel,
            modifiers: egui::Modifiers::default(),
        });
        h.run_steps(30);
    }

    // 滚到底后点击列表下部（避开最底部 40px 的「添加音轨」行）：应命中远端音轨。
    common::raw_input_click(&mut h, Pos2::new(layout::ROUTE_BAR_W + 80.0, 500.0));
    match actions.borrow().last() {
        Some(SidebarPanelAction::SelectTrack(id)) => {
            assert!(
                *id >= 600,
                "滚动到底后点击下部应选中远端音轨（期望 ≥600，实际 {id}）"
            );
        }
        other => panic!("应回传远端音轨 SelectTrack，实际：{other:?}"),
    }
}
