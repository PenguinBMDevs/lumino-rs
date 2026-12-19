//! 走带 cull 裁剪计划纯逻辑测试（可见泳道 / 走带语义 / 回看 / 退化保护）。

use super::*;
use lumino_gfx::OnionTrackCullRange;
use lumino_midi_model::{MidiDocument, NoteEvent};

const TRACK_HEIGHT: f32 = 48.0;
const NOTE_HEIGHT: f32 = 4.0;

fn camera(scroll_x: f32, zoom_x: f32, viewport_w: f32) -> OnionCullCamera {
    OnionCullCamera {
        scroll: (scroll_x, 0.0),
        zoom: (zoom_x, 1.0),
        viewport_size: (viewport_w, 100.0),
        canvas_offset: (0.0, 0.0),
        canvas_size: (viewport_w, 100.0),
        keyboard_width: 0.0,
        vertical: false,
    }
}

fn horizontal_camera() -> OnionCullCamera {
    camera(0.0, 2.0, 1000.0)
}

fn view<'a>(
    track_order: &'a [usize],
    track_visible: &'a [bool],
    viewport_height: f32,
) -> ArrangementCullView<'a> {
    ArrangementCullView {
        track_order,
        track_visible,
        scroll_y: 0.0,
        zoom_y: 1.0,
        track_height: TRACK_HEIGHT,
        canvas_offset_y: 0.0,
        canvas_width: 1000.0,
        viewport_height,
        note_height: NOTE_HEIGHT,
    }
}

/// 构造测试文档：notes 为 `(track, start, end)`（按插入顺序给出）。
fn document(track_count: u16, notes: &[(usize, u32, u32)]) -> MidiDocument {
    let mut doc = MidiDocument::empty_with_tracks(track_count, 480);
    for &(track, start, end) in notes {
        doc.insert_note(track, NoteEvent::new(start, end, 60, 100, 0));
    }
    doc
}

fn track_ids(plan: &OnionCullPlan) -> Vec<u32> {
    plan.tracks.iter().map(|r| r.track_id).collect()
}

/// 每轨一个 tick=100..150 的音符，简化多轨场景构造。
fn one_note_per_track(tracks: usize) -> MidiDocument {
    let notes: Vec<(usize, u32, u32)> = (0..tracks).map(|track| (track, 100, 150)).collect();
    document(tracks as u16, &notes)
}

#[test]
fn plan_selects_unmuted_tracks_in_visible_lanes_and_preserves_seq() {
    // 5 轨各 1 个音符；泳道顺序 [4,2,0,1,3]；视口高 100 / lane 48 ⇒ 可见泳道 0/1/2。
    let doc = one_note_per_track(5);
    let order = [4usize, 2, 0, 1, 3];
    let visible = [true, true, true, true, true];
    let v = view(&order, &visible, 100.0);
    let mut state = OnionSkinState::default();
    let plan = build_arrangement_cull_plan(&mut state, Some(&doc), &horizontal_camera(), &v, 77);
    assert!(plan.enabled, "有效相机 + 有效泳道应启用裁剪");
    assert_eq!(plan.data_seq, 77, "data_seq 必须原样透传（版本栅栏）");
    assert_eq!(
        track_ids(&plan),
        vec![0, 2, 4],
        "可见泳道 0/1/2（文档轨 4/2/0）按文档轨升序输出"
    );
    assert_eq!(
        plan.tracks,
        vec![
            OnionTrackCullRange {
                track_id: 0,
                lo: 0,
                hi: 1
            },
            OnionTrackCullRange {
                track_id: 2,
                lo: 0,
                hi: 1
            },
            OnionTrackCullRange {
                track_id: 4,
                lo: 0,
                hi: 1
            },
        ],
        "候选区间应覆盖各自轨道内落在视口 tick 窗口的音符"
    );
}

#[test]
fn muted_lane_excludes_whole_track() {
    // 泳道 1（文档轨 2）静音 → 只余文档轨 0/4。
    let doc = one_note_per_track(5);
    let order = [4usize, 2, 0, 1, 3];
    let visible_muted = [true, false, true, true, true];
    let v = view(&order, &visible_muted, 100.0);
    let mut state = OnionSkinState::default();
    let plan = build_arrangement_cull_plan(&mut state, Some(&doc), &horizontal_camera(), &v, 78);
    assert_eq!(track_ids(&plan), vec![0, 4], "静音泳道必须整轨排除");
}

#[test]
fn vertical_scroll_shifts_visible_lane_window() {
    // 7 轨、每轨 1 音符；泳道顺序 = 文档轨顺序。
    let doc = one_note_per_track(7);
    let order = [0usize, 1, 2, 3, 4, 5, 6];
    let visible = [true; 7];
    let mut v = view(&order, &visible, 100.0);
    // 下滚 2 条泳道 (2*48=96px)：lane 1 的低音区音符向下溢出 2px 仍探入视口
    // （lane_top=-48 → key=0 中心 -0.19，底边 +1.81px），保守判为可见；
    // lane 0 底边约 -46px 不可见；lane 5 顶部 144 不可见。
    v.scroll_y = 2.0 * TRACK_HEIGHT;
    let doc_visible =
        arrangement_visible_doc_tracks(&v, doc.track_count()).expect("有效输入应返回可见集合");
    assert_eq!(
        doc_visible,
        vec![false, true, true, true, true, false, false],
        "可见泳道应为 1/2/3/4（含跨越边界的低音音符泳道）"
    );
}

#[test]
fn long_note_left_of_viewport_is_kept_by_track_max_len_lookback() {
    // scroll=1000, zoom=2, viewport=1000 → 可见 tick [500,1000]。
    // 轨道 0：tick0 长音 700（跨入左界）、tick600、tick1200。
    let doc = document(1, &[(0, 0, 700), (0, 600, 620), (0, 1200, 1220)]);
    let order = [0usize];
    let visible = [true];
    let v = view(&order, &visible, 100.0);
    let mut state = OnionSkinState::default();
    let plan =
        build_arrangement_cull_plan(&mut state, Some(&doc), &camera(1000.0, 2.0, 1000.0), &v, 1);
    assert_eq!(
        plan.tracks,
        vec![OnionTrackCullRange {
            track_id: 0,
            lo: 0,
            hi: 2
        }],
        "tick0 长音必须因回看被包含；tick1200 在视口右侧必须排除"
    );
}

#[test]
fn one_pixel_min_width_lookback_keeps_note_just_left_of_viewport() {
    // zoom_x=0.01 ⇒ 1px = 100 tick；scroll=10, viewport=20 → 可见 tick [1000,3000]。
    // 音符 tick900 的屏幕左界 = 900*0.01 - 10 = -1px，靠最小宽度 1px 仍可见。
    let doc = document(1, &[(0, 900, 901), (0, 1500, 1501), (0, 4000, 4001)]);
    let order = [0usize];
    let visible = [true];
    let v = view(&order, &visible, 100.0);
    let mut state = OnionSkinState::default();
    let plan =
        build_arrangement_cull_plan(&mut state, Some(&doc), &camera(10.0, 0.01, 20.0), &v, 2);
    assert_eq!(
        plan.tracks,
        vec![OnionTrackCullRange {
            track_id: 0,
            lo: 0,
            hi: 2
        }],
        "tick900 必须因 1px 最小宽度回看被包含；tick4000 排除"
    );
}

#[test]
fn missing_track_in_order_defaults_to_lane_zero_like_renderer() {
    // 渲染侧 lane_index 以 0.0 初始化：未列出的文档轨默认泳道 0（可见）。
    let doc = document(3, &[(0, 100, 150), (1, 100, 150), (2, 100, 150)]);
    let order = [0usize];
    let visible = [true];
    let mut state = OnionSkinState::default();
    let plan = build_arrangement_cull_plan(
        &mut state,
        Some(&doc),
        &horizontal_camera(),
        &view(&order, &visible, 100.0),
        3,
    );
    assert_eq!(
        track_ids(&plan),
        vec![0, 1, 2],
        "未在 track_order 的文档轨按渲染侧默认泳道 0 保守包含，不得误裁"
    );
}

#[test]
fn degenerate_camera_or_view_disables_plan() {
    let doc = document(1, &[(0, 100, 150)]);
    let order = [0usize];
    let visible = [true];
    let mut state = OnionSkinState::default();

    let bad_views: [&dyn Fn(&mut ArrangementCullView<'_>); 4] = [
        &|v| v.zoom_y = 0.0,
        &|v| v.zoom_y = f32::NAN,
        &|v| v.viewport_height = 0.0,
        &|v| v.scroll_y = f32::INFINITY,
    ];
    for mutate in bad_views {
        let mut v = view(&order, &visible, 100.0);
        mutate(&mut v);
        let plan = build_arrangement_cull_plan(&mut state, Some(&doc), &horizontal_camera(), &v, 1);
        assert!(!plan.enabled, "退化视图必须禁用裁剪计划（回退全量）");
    }

    for bad_camera in [camera(0.0, 0.0, 1000.0), camera(0.0, 2.0, 0.0)] {
        let v = view(&order, &visible, 100.0);
        let plan = build_arrangement_cull_plan(&mut state, Some(&doc), &bad_camera, &v, 1);
        assert!(!plan.enabled, "退化相机必须禁用裁剪计划（回退全量）");
    }

    let v = view(&order, &visible, 100.0);
    let plan = build_arrangement_cull_plan(&mut state, None, &horizontal_camera(), &v, 1);
    assert!(!plan.enabled, "无文档时禁用裁剪计划");
}

#[test]
fn lod_gate_thresholds_and_degenerate_inputs() {
    assert_eq!(
        lod_gate_conditions(0, 100, true),
        (false, false),
        "零候选不得启用"
    );
    assert_eq!(
        lod_gate_conditions(10_000_000, 0, true),
        (false, false),
        "零 cell 不得启用"
    );
    assert_eq!(
        lod_gate_conditions(LOD_STAY_CANDIDATES, 100, true),
        (false, true),
        "仅达保持阈值：不进入但满足保持条件"
    );
    assert_eq!(
        lod_gate_conditions(LOD_ENTER_CANDIDATES, 100, true),
        (true, true),
        "恰好达到进入阈值（候选数 + 覆盖倍数）应进入"
    );
    assert_eq!(
        lod_gate_conditions(600_000, LOD_ENTER_OVER_CELLS * 100, true),
        (true, true),
        "候选恰为 cells×8 时应进入"
    );
    assert_eq!(
        lod_gate_conditions(700_000, 100_000, true),
        (false, true),
        "覆盖倍数跌入保持窗口：不进入但满足保持"
    );
    assert_eq!(
        lod_gate_conditions(10_000_000, 3_000_000, true),
        (false, false),
        "候选不足以覆盖 cell 网格应退出（避免 LOD 固定成本倒挂）"
    );
    assert_eq!(
        lod_gate_conditions(10_000_000, 100, false),
        (false, false),
        "计划不合格/版本禁止时不得启用"
    );
}

#[test]
fn lod_state_gate_is_hysteretic() {
    let mut state = OnionSkinState::default();
    assert!(!state.update_arrangement_lod_gate(false, false));
    assert!(
        !state.update_arrangement_lod_gate(false, true),
        "未激活时仅满足 stay 不会进入"
    );
    assert!(
        state.update_arrangement_lod_gate(true, true),
        "满足进入条件即激活"
    );
    assert!(
        state.update_arrangement_lod_gate(false, true),
        "enter 跌落但 stay 仍满足：保持"
    );
    assert!(
        !state.update_arrangement_lod_gate(false, false),
        "stay 失败：退出"
    );
}

#[test]
fn visible_lane_span_tracks_vertical_scroll() {
    let order = [0usize, 1, 2, 3, 4];
    let visible = [true; 5];
    let v = view(&order, &visible, 100.0);
    assert_eq!(arrangement_visible_lane_span(&v, 5), Some((0, 3)));
    let mut scrolled = view(&order, &visible, 100.0);
    scrolled.scroll_y = 2.0 * TRACK_HEIGHT;
    assert_eq!(
        arrangement_visible_lane_span(&scrolled, 5),
        Some((1, 4)),
        "下滚 96px 后可见泳道段为 1..=4（含低音溢出边界）"
    );
    assert_eq!(
        arrangement_visible_lane_span(&view(&order, &visible, 100.0), 0),
        Some((0, 0)),
        "零泳道返回空段"
    );
}

fn low_lod_gate() -> LodGateThresholds {
    LodGateThresholds {
        enter_candidates: 1,
        stay_candidates: 1,
        enter_over_cells: 0,
        stay_over_cells: 0,
    }
}

#[test]
fn lod_plan_carries_lane_colors_and_columns_with_custom_gate() {
    // 小文档 + 放宽阈值：验证计划字段/泳道色映射（生产阈值由默认门控守住）
    let doc = document(3, &[(0, 100, 150), (1, 100, 150), (2, 100, 150)]);
    let order = [2usize, 0, 1];
    let visible = [true, true, true];
    let mut v = view(&order, &visible, 100.0);
    v.canvas_width = 320.0;
    let mut state = OnionSkinState::default();
    let plan = build_arrangement_note_plan_with_gate(
        &mut state,
        Some(&doc),
        &camera(0.0, 0.01, 1000.0),
        &v,
        55,
        &low_lod_gate(),
    );
    assert!(plan.cull.enabled);
    let lod = plan.lod.expect("自定义低阈值应启用 LOD");
    assert_eq!((lod.first_lane, lod.lane_count), (0, 3));
    assert_eq!(lod.columns, 320, "列数 = ceil(canvas_width / 1px)");
    assert_eq!(lod.cell_px, 1.0);
    assert_eq!(
        lod.lane_colors,
        vec![
            pack_track_color_rgb(2),
            pack_track_color_rgb(0),
            pack_track_color_rgb(1)
        ],
        "泳道色必须按 track_order 映射文档轨调色板色"
    );
}

#[test]
fn lod_disabled_when_track_missing_from_order_or_gate_default() {
    // 文档 2 轨但 track_order 只列 0：缺失轨颜色不可按泳道取 → 禁用 LOD（cull 仍工作）
    let doc = document(2, &[(0, 100, 150), (1, 100, 150)]);
    let order = [0usize];
    let visible = [true];
    let v = view(&order, &visible, 100.0);
    let mut state = OnionSkinState::default();
    let plan = build_arrangement_note_plan_with_gate(
        &mut state,
        Some(&doc),
        &horizontal_camera(),
        &v,
        1,
        &low_lod_gate(),
    );
    assert!(plan.cull.enabled, "cull 计划仍应启用");
    assert!(plan.lod.is_none(), "缺失轨颜色映射时不得启用 LOD");

    // 默认阈值（候选数 < 50 万）：小文档绝不启用 LOD
    let plan = build_arrangement_note_plan(
        &mut state,
        Some(&doc),
        &horizontal_camera(),
        &view(&[0usize, 1], &[true, true], 100.0),
        2,
    );
    assert!(plan.lod.is_none(), "候选数未达生产阈值不得启用 LOD");
}
