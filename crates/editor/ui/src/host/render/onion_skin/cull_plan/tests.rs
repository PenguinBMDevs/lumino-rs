//! 洋葱皮 cull 裁剪计划纯逻辑测试（相机反解 / 可见轨 / 长音符回看 / 退化保护）。

use super::*;
use lumino_midi_model::MidiDocument;

/// 横向相机：screen_min_x = tick*zoom_x - scroll.x + keyboard_width + canvas_offset.x
fn horizontal_camera(scroll_x: f32) -> OnionCullCamera {
    OnionCullCamera {
        scroll: (scroll_x, 0.0),
        zoom: (2.0, 10.0),
        viewport_size: (1920.0, 1080.0),
        canvas_offset: (0.0, 0.0),
        canvas_size: (1920.0, 1080.0),
        keyboard_width: 60.0,
        vertical: false,
    }
}

fn visibility(current_track: usize) -> OnionCullVisibility<'static> {
    OnionCullVisibility {
        current_track,
        muted_tracks: &[],
        onion_visible: false,
        onion_range: (1, 0),
    }
}

/// 构造测试文档：notes 为 `(track, start, end)`。
fn document(track_count: u16, notes: &[(usize, u32, u32)]) -> MidiDocument {
    let mut doc = MidiDocument::empty_with_tracks(track_count, 480);
    for &(track, start, end) in notes {
        doc.insert_note(track, NoteEvent::new(start, end, 60, 100, 0));
    }
    doc
}

#[test]
fn horizontal_bounds_match_shader_formula() {
    // scroll=0 → cull_x = -60；tick_lo = -30，tick_hi = (1920-60)/2 = 930
    let (lo, hi) = visible_tick_bounds(&horizontal_camera(0.0)).expect("有效相机应得边界");
    assert!((lo - (-30.0)).abs() < 1e-9, "lo 实际 {lo}");
    assert!((hi - 930.0).abs() < 1e-9, "hi 实际 {hi}");
}

#[test]
fn vertical_bounds_match_shader_formula() {
    let mut camera = horizontal_camera(0.0);
    camera.vertical = true;
    camera.scroll = (0.0, 0.0);
    camera.canvas_offset = (10.0, 20.0);
    camera.canvas_size = (800.0, 600.0);
    camera.keyboard_width = 100.0;
    camera.viewport_size = (500.0, 400.0);
    // grid_bottom = 20 + 600 - 100 = 520；axis = 520
    // tick_hi = 520/2 = 260；tick_lo = (520-400)/2 = 60
    let (lo, hi) = visible_tick_bounds(&camera).expect("纵向有效相机应得边界");
    assert!((lo - 60.0).abs() < 1e-9, "lo 实际 {lo}");
    assert!((hi - 260.0).abs() < 1e-9, "hi 实际 {hi}");
}

#[test]
fn degenerate_camera_disables_plan() {
    let doc = document(1, &[(0, 0, 100)]);
    let mut state = OnionSkinState::default();
    for mutate in [
        |c: &mut OnionCullCamera| c.zoom.0 = 0.0,
        |c: &mut OnionCullCamera| c.zoom.0 = -1.0,
        |c: &mut OnionCullCamera| c.viewport_size = (0.0, 100.0),
        |c: &mut OnionCullCamera| c.scroll.0 = f32::NAN,
    ] {
        let mut camera = horizontal_camera(0.0);
        mutate(&mut camera);
        let plan = build_onion_cull_plan(&mut state, Some(&doc), &camera, &visibility(0), 1);
        assert!(!plan.enabled, "退化相机必须禁用裁剪计划");
    }
}

#[test]
fn plan_keeps_only_main_track_when_onion_disabled() {
    let doc = document(3, &[(0, 100, 200), (1, 100, 200), (2, 100, 200)]);
    let mut state = OnionSkinState::default();
    let camera = horizontal_camera(0.0);
    let plan = build_onion_cull_plan(&mut state, Some(&doc), &camera, &visibility(1), 42);
    assert!(plan.enabled);
    assert_eq!(plan.data_seq, 42);
    assert_eq!(
        plan.tracks,
        vec![OnionTrackCullRange {
            track_id: 1,
            lo: 0,
            hi: 1
        }],
        "洋葱皮关闭时只应保留当前主轨（其余轨整轨跳过）"
    );
}

#[test]
fn plan_includes_visible_onion_tracks_and_excludes_muted() {
    let doc = document(
        4,
        &[(0, 100, 200), (1, 100, 200), (2, 100, 200), (3, 100, 200)],
    );
    let mut state = OnionSkinState::default();
    let camera = horizontal_camera(0.0);
    let view = OnionCullVisibility {
        current_track: 0,
        muted_tracks: &[1],
        onion_visible: true,
        onion_range: (1, 4),
    };
    let plan = build_onion_cull_plan(&mut state, Some(&doc), &camera, &view, 3);
    let ids: Vec<u32> = plan.tracks.iter().map(|r| r.track_id).collect();
    assert_eq!(ids, vec![0, 2, 3], "主轨 + 非静音洋葱皮轨；静音轨 1 排除");
    // 主轨静音仍显示
    let view_main_muted = OnionCullVisibility {
        muted_tracks: &[0, 1],
        ..view
    };
    let plan = build_onion_cull_plan(&mut state, Some(&doc), &camera, &view_main_muted, 3);
    let ids: Vec<u32> = plan.tracks.iter().map(|r| r.track_id).collect();
    assert_eq!(ids, vec![0, 2, 3], "静音的主音轨仍必须绘制");
}

#[test]
fn tick_window_narrows_range_and_keeps_crossing_long_notes() {
    // 轨道 0：普通短音 + 长音；轨道 1：只有短音，验证 per-track lookback 独立。
    let doc = document(
        2,
        &[
            (0, 0, 20_000),    // 长音跨入视口（起点早于视口 10000）
            (0, 9_500, 9_600), // 视口左缘附近短音
            (0, 10_100, 10_200),
            (0, 30_000, 30_100), // 视口右外
            (1, 5_000, 5_100),   // 轨 1 视口左外短音
            (1, 10_000, 10_100), // 轨 1 视口内
            (1, 11_500, 11_600), // 视口右缘外（视口 tick_hi ≈ 10960 + margin）
        ],
    );
    let mut state = OnionSkinState::default();
    // scroll=20060 → tick_lo ≈ 10000，tick_hi ≈ 10960
    let camera = horizontal_camera(20_060.0);
    let view = OnionCullVisibility {
        current_track: 0,
        muted_tracks: &[],
        onion_visible: true,
        onion_range: (1, 2),
    };
    let plan = build_onion_cull_plan(&mut state, Some(&doc), &camera, &view, 9);
    assert!(plan.enabled);
    let by_track: std::collections::HashMap<u32, (u32, u32)> = plan
        .tracks
        .iter()
        .map(|r| (r.track_id, (r.lo, r.hi)))
        .collect();

    // 轨 0 max_len=20000 → 回看覆盖起点 0：候选 [0, 3)（0..20000 长音 + 9500 + 10100）
    assert_eq!(
        by_track.get(&0),
        Some(&(0, 3)),
        "长音回看必须保留起点 0 的跨入长音"
    );
    // 轨 1 max_len=100 → 回看仅 ~100 tick：候选只含 10000 音符 [1, 2)
    assert_eq!(
        by_track.get(&1),
        Some(&(1, 2)),
        "短音轨不应因别轨长音放大回看窗口"
    );
}

#[test]
fn upper_bound_respects_tick_hi_and_drops_far_right_notes() {
    let doc = document(1, &[(0, 0, 100), (0, 500, 600), (0, 2000, 2100)]);
    let mut state = OnionSkinState::default();
    // 视口 tick_hi ≈ 930；2000 起点必须排除，500 起点保留
    let plan = build_onion_cull_plan(
        &mut state,
        Some(&doc),
        &horizontal_camera(0.0),
        &visibility(0),
        1,
    );
    assert_eq!(
        plan.tracks,
        vec![OnionTrackCullRange {
            track_id: 0,
            lo: 0,
            hi: 2
        }]
    );
}

#[test]
fn viewport_beyond_document_right_yields_empty_ranges() {
    let doc = document(1, &[(0, 0, 100), (0, 500, 600)]);
    let mut state = OnionSkinState::default();
    // scroll 使 tick_lo ≈ 100000：视口在全部音符之后
    let plan = build_onion_cull_plan(
        &mut state,
        Some(&doc),
        &horizontal_camera(200_060.0),
        &visibility(0),
        1,
    );
    // 仍启用计划但零区间（本帧跳过全部 cull；不是退回全量）
    assert!(plan.enabled);
    assert!(
        plan.tracks.is_empty(),
        "视口在文档右侧时应无候选区间，实际 {:?}",
        plan.tracks
    );
}

#[test]
fn missing_document_disables_plan() {
    let mut state = OnionSkinState::default();
    let plan = build_onion_cull_plan(&mut state, None, &horizontal_camera(0.0), &visibility(0), 1);
    assert!(!plan.enabled);
}

#[test]
fn max_len_cache_is_monotonic_upper_bound_and_invalidatable() {
    let doc = document(1, &[(0, 0, 100), (0, 200, 700)]);
    let mut state = OnionSkinState::default();
    let notes = doc.track_notes(0);
    assert_eq!(state.track_max_len(0, notes), 500);
    // 观察到更长音符：上界抬高
    state.observe_track_max_len(0, 900);
    assert_eq!(state.track_max_len(0, notes), 900);
    // 观察到更短音符：不降低上界（保守安全）
    state.observe_track_max_len(0, 10);
    assert_eq!(state.track_max_len(0, notes), 900);
    // invalidate 后重新按文档扫描
    state.invalidate_track_max_len(0);
    assert_eq!(state.track_max_len(0, notes), 500);
    // reset 清空全部
    state.reset_track_max_lens();
    assert_eq!(state.track_max_len(0, notes), 500);
}

#[test]
fn note_length_upper_handles_invalid_values() {
    assert_eq!(note_length_upper(f32::NAN), 2);
    assert_eq!(note_length_upper(-5.0), 2);
    assert_eq!(note_length_upper(0.0), 2);
    assert!(note_length_upper(120.0) >= 122);
    assert!(note_length_upper(120.5) >= 123);
    // 大数相对余量：超过 f32 精度舍入幅度
    assert!(note_length_upper(1.0e8) > 100_000_000);
    assert_eq!(note_length_upper(f32::INFINITY), 2);
}
