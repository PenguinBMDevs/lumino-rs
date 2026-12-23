//! CPU 瀑布流渲染器测试：几何/颜色、增量一致性、LOD 档位与键盘活跃键。

use lumino_midi_model::{MidiDocument, NoteEvent};

use super::{
    geometry::{KeyLayout, fill_start},
    keys::{NO_TRACK, compute_active_tracks},
    lod::{WaterfallLod, WaterfallLodMode},
    renderer::{CpuWaterfallRenderer, WaterfallParams},
    style::{MAIN_TRACK_RGB, WaterfallStyle, blend_active, opaque_argb},
};
use crate::TrackIndex;

fn doc(notes: &[(usize, NoteEvent)], division: u16) -> MidiDocument {
    let tracks = notes.iter().map(|(track, _)| *track).max().unwrap_or(0) + 1;
    let mut document = MidiDocument::empty_with_tracks(tracks.max(2) as u16, division);
    let mut total = 0u32;
    for (track, note) in notes {
        document.insert_note(*track, *note);
        total = total.max(note.end_tick);
    }
    document.total_ticks = total.max(1);
    document
}

fn params(
    width: u32,
    height: u32,
    key_count: u16,
    zoom_x: f32,
    scroll_x: f32,
    current_track: usize,
) -> WaterfallParams {
    WaterfallParams::new(width, height, key_count, zoom_x, scroll_x, current_track)
}

#[test]
fn exact_render_draws_palette_bytes_and_main_track_blue() {
    let document = doc(
        &[
            (0, NoteEvent::new(0, 400, 60, 100, 0)),
            (1, NoteEvent::new(0, 400, 64, 100, 0)),
        ],
        480,
    );
    let index = TrackIndex::build(&document);
    let mut renderer = CpuWaterfallRenderer::new(true);
    let p = params(400, 300, 128, 1.0, 0.0, 1);
    assert!(renderer.update(&document, &index, None, &p));
    let frame = renderer.frame();

    // 键列 64（当前轨 1）的像素中心取一列；音符 y 区间由几何公式决定。
    let layout = KeyLayout::new(p.width, p.height, p.key_count);
    let col = layout.column(64).expect("key 64");
    let x = ((col.px0 + col.px1) / 2) as u32;
    let (_, _, y0, y1) = layout.note_rect(64, 0, 400, 1.0, 0.0).expect("note rect");
    let y = ((y0.max(0) + y1.min(layout.note_rows() as i32)) / 2) as u32;
    let pixel = frame.pixel(x, y).expect("pixel");
    assert_eq!(&pixel[..3], &MAIN_TRACK_RGB, "当前轨必须染主轨蓝");
    assert_eq!(pixel[3], 255, "音符不透明");

    // 非当前轨（track 0，key 60）取调色板原始字节（与 GPU key_color 同口径）。
    let style = WaterfallStyle::new(document.track_count(), 9);
    let expected = style.overlay_rgb(0);
    let col60 = layout.column(60).expect("key 60");
    let x60 = ((col60.px0 + col60.px1) / 2) as u32;
    let pixel60 = frame.pixel(x60, y).expect("pixel");
    assert_eq!(&pixel60[..3], &expected);
    assert_eq!(pixel60[3], 255);
}

#[test]
fn exact_render_background_transparent_and_keyboard_opaque() {
    let document = doc(&[(0, NoteEvent::new(0, 400, 60, 100, 0))], 480);
    let index = TrackIndex::build(&document);
    let mut renderer = CpuWaterfallRenderer::new(true);
    let p = params(400, 300, 128, 1.0, 0.0, 0);
    renderer.update(&document, &index, None, &p);
    let frame = renderer.frame();
    let layout = KeyLayout::new(p.width, p.height, p.key_count);

    // 空白 note 区（远高于音符）透明。
    assert_eq!(frame.pixel(10, 1), Some([0, 0, 0, 0]));
    // 键盘白键行全不透明；黑键列也为不透明。
    let kb_y = layout.note_rows() + 2;
    let white = frame.pixel(2, kb_y).expect("white key");
    assert_eq!(white, [255, 255, 255, 255], "白键底色 255");
    let black_col = layout.column(1).expect("C#");
    let bx = ((black_col.px0 + black_col.px1) / 2) as u32;
    let black = frame.pixel(bx, kb_y).expect("black key");
    assert_eq!(black, [0, 0, 0, 255], "黑键底色 0");
}

#[test]
fn active_key_blend_reaches_keyboard_pixels() {
    let document = doc(&[(1, NoteEvent::new(100, 200, 60, 100, 0))], 480);
    let index = TrackIndex::build(&document);
    let mut renderer = CpuWaterfallRenderer::new(true);
    // scroll = 100 × 1.0 → 落点 tick = 100（起点闭区间）。
    let p = params(400, 300, 128, 1.0, 100.0, 9);
    renderer.update(&document, &index, None, &p);
    let layout = KeyLayout::new(p.width, p.height, p.key_count);
    let style = WaterfallStyle::new(document.track_count(), 9);
    let expected = blend_active(255, style.overlay_rgb(1));
    let col = layout.column(60).expect("key 60");
    let x = ((col.px0 + col.px1) / 2) as u32;
    let kb_y = layout.note_rows() + 3;
    let pixel = renderer.frame().pixel(x, kb_y).expect("pixel");
    assert_eq!(&pixel[..3], &expected, "白键活跃混合必须命中公式");
    assert_eq!(pixel[3], 255);
}

#[test]
fn exact_advance_matches_full_render_pixels() {
    let mut notes = Vec::new();
    for track in 0..4usize {
        for i in 0..60u32 {
            notes.push((
                track,
                NoteEvent::new(
                    i * 23 + track as u32 * 3,
                    i * 23 + track as u32 * 3 + 180,
                    48 + ((i + track as u32) % 24) as u8,
                    100,
                    0,
                ),
            ));
        }
    }
    let document = doc(&notes, 480);
    let index = TrackIndex::build(&document);
    let zoom = 0.8f32;
    let mut renderer = CpuWaterfallRenderer::new(true);
    let base = params(320, 260, 128, zoom, 0.0, 2);
    renderer.update(&document, &index, None, &base);
    let mut scroll = 0i64;
    for step in [7i64, 13, 5, 19, 3, 11, 2, 17] {
        scroll += step;
        let p = params(320, 260, 128, zoom, scroll as f32, 2);
        assert!(renderer.update(&document, &index, None, &p));
        let incremental = renderer.frame().pixels.as_ref().clone();

        let mut fresh = CpuWaterfallRenderer::new(true);
        fresh.update(&document, &index, None, &p);
        assert_eq!(
            incremental,
            *fresh.frame().pixels,
            "平移+顶条必须与同 scroll 整帧逐像素一致（scroll={scroll}）"
        );
    }
    let _ = fill_start(0.0);
}

#[test]
fn exact_jump_back_full_redraws_to_same_pixels() {
    let document = doc(
        &[
            (0, NoteEvent::new(0, 1000, 60, 100, 0)),
            (1, NoteEvent::new(500, 900, 64, 100, 0)),
        ],
        480,
    );
    let index = TrackIndex::build(&document);
    let mut renderer = CpuWaterfallRenderer::new(true);
    let p_hi = params(320, 260, 128, 1.0, 700.0, 0);
    renderer.update(&document, &index, None, &p_hi);
    let p_lo = params(320, 260, 128, 1.0, 100.0, 0);
    renderer.update(&document, &index, None, &p_lo);
    let mut fresh = CpuWaterfallRenderer::new(true);
    fresh.update(&document, &index, None, &p_lo);
    assert_eq!(
        renderer.frame().pixels.as_ref(),
        fresh.frame().pixels.as_ref(),
        "回退跳变必须整帧重建"
    );
}

#[test]
fn exact_long_note_advance_matches_full_render() {
    // 长度 2000 tick（> LOOKBACK_TICKS 512，进入 long_notes 路径）跨多个顶部条。
    let notes = vec![
        (0, NoteEvent::new(0, 300, 60, 100, 0)),
        (1, NoteEvent::new(0, 2200, 48, 100, 0)),
        (2, NoteEvent::new(400, 2400, 72, 100, 0)),
    ];
    let document = doc(&notes, 480);
    let index = TrackIndex::build(&document);
    let mut renderer = CpuWaterfallRenderer::new(true);
    let zoom = 1.0;
    let p0 = params(300, 260, 128, zoom, 0.0, 9);
    renderer.update(&document, &index, None, &p0);
    let mut scroll = 0i64;
    for step in [15i64, 27, 9, 31, 12, 40] {
        scroll += step;
        let p = params(300, 260, 128, zoom, scroll as f32, 9);
        assert!(renderer.update(&document, &index, None, &p));
        let mut fresh = CpuWaterfallRenderer::new(true);
        fresh.update(&document, &index, None, &p);
        assert_eq!(
            renderer.frame().pixels.as_ref(),
            fresh.frame().pixels.as_ref(),
            "长音符跨条增量必须与整帧一致（scroll={scroll}）"
        );
    }
}

#[test]
fn exact_latest_start_wins_over_track_order() {
    let document = doc(
        &[
            (3, NoteEvent::new(0, 400, 60, 100, 0)),
            (0, NoteEvent::new(100, 400, 60, 100, 0)),
        ],
        480,
    );
    let index = TrackIndex::build(&document);
    let mut renderer = CpuWaterfallRenderer::new(true);
    let p = params(400, 300, 128, 1.0, 0.0, 9);
    renderer.update(&document, &index, None, &p);
    let layout = KeyLayout::new(p.width, p.height, p.key_count);
    let col = layout.column(60).expect("key 60");
    let x = ((col.px0 + col.px1) / 2) as u32;
    let (_, _, y0, y1) = layout.note_rect(60, 100, 400, 1.0, 0.0).expect("rect");
    let y = ((y0.max(0) + y1.min(layout.note_rows() as i32)) / 2) as u32;
    let pixel = renderer.frame().pixel(x, y).expect("pixel");
    let style = WaterfallStyle::new(document.track_count(), 9);
    assert_eq!(
        &pixel[..3],
        &style.overlay_rgb(0),
        "后起音符必须覆盖先起音符，与轨下标大小无关（PFA 画家序）"
    );
}

#[test]
fn exact_same_start_higher_track_wins() {
    let document = doc(
        &[
            (0, NoteEvent::new(0, 400, 60, 100, 0)),
            (3, NoteEvent::new(0, 400, 60, 100, 0)),
        ],
        480,
    );
    let index = TrackIndex::build(&document);
    let mut renderer = CpuWaterfallRenderer::new(true);
    let p = params(400, 300, 128, 1.0, 0.0, 9);
    renderer.update(&document, &index, None, &p);
    let layout = KeyLayout::new(p.width, p.height, p.key_count);
    let col = layout.column(60).expect("key 60");
    let x = ((col.px0 + col.px1) / 2) as u32;
    let (_, _, y0, y1) = layout.note_rect(60, 0, 400, 1.0, 0.0).expect("rect");
    let y = ((y0.max(0) + y1.min(layout.note_rows() as i32)) / 2) as u32;
    let pixel = renderer.frame().pixel(x, y).expect("pixel");
    let style = WaterfallStyle::new(document.track_count(), 9);
    assert_eq!(
        &pixel[..3],
        &style.overlay_rgb(3),
        "同起点音符由更高轨下标胜出（与 PFA OrderKey 一致）"
    );
}

#[test]
fn exact_current_track_color_does_not_override_order() {
    let document = doc(
        &[
            (3, NoteEvent::new(0, 400, 60, 100, 0)),
            (0, NoteEvent::new(100, 400, 60, 100, 0)),
        ],
        480,
    );
    let index = TrackIndex::build(&document);
    let layout = KeyLayout::new(400, 300, 128);
    let col = layout.column(60).expect("key 60");
    let x = ((col.px0 + col.px1) / 2) as u32;
    let (_, _, y0, y1) = layout.note_rect(60, 100, 400, 1.0, 0.0).expect("rect");
    let y = ((y0.max(0) + y1.min(layout.note_rows() as i32)) / 2) as u32;
    // 当前轨 3 起步更早：不得置顶，后起的轨 0 胜出。
    let mut renderer = CpuWaterfallRenderer::new(true);
    let p = params(400, 300, 128, 1.0, 0.0, 3);
    renderer.update(&document, &index, None, &p);
    let style = WaterfallStyle::new(document.track_count(), 3);
    assert_eq!(
        &renderer.frame().pixel(x, y).expect("pixel")[..3],
        &style.overlay_rgb(0),
        "当前轨仅改颜色，不改变 PFA 画家顺序"
    );
    // 当前轨 0 恰好是胜者：颜色才显示为主轨蓝。
    let mut renderer = CpuWaterfallRenderer::new(true);
    let p = params(400, 300, 128, 1.0, 0.0, 0);
    renderer.update(&document, &index, None, &p);
    assert_eq!(
        &renderer.frame().pixel(x, y).expect("pixel")[..3],
        &MAIN_TRACK_RGB,
        "胜者为当前轨时仍染主轨蓝"
    );
}

#[test]
fn exact_black_key_layer_covers_white_overlap() {
    let layout = KeyLayout::new(400, 300, 128);
    let span = layout
        .black_overlays(61)
        .iter()
        .find(|span| span.white_key == 60)
        .copied()
        .expect("C# 左半段应覆盖白键 C");
    let x = ((span.x0 + span.x1) / 2) as u32;
    let (_, _, y0, y1) = layout.note_rect(60, 100, 400, 1.0, 0.0).expect("rect");
    let y = ((y0.max(0) + y1.min(layout.note_rows() as i32)) / 2) as u32;
    let document = doc(
        &[
            (3, NoteEvent::new(100, 400, 60, 100, 0)),
            (0, NoteEvent::new(0, 400, 61, 100, 0)),
        ],
        480,
    );
    let index = TrackIndex::build(&document);
    let mut renderer = CpuWaterfallRenderer::new(true);
    let p = params(400, 300, 128, 1.0, 0.0, 9);
    renderer.update(&document, &index, None, &p);
    let style = WaterfallStyle::new(document.track_count(), 9);
    assert_eq!(
        &renderer.frame().pixel(x, y).expect("overlap pixel")[..3],
        &style.overlay_rgb(0),
        "黑键层后画，重叠像素必须由黑键音符覆盖（即使白键起点更晚）"
    );
}

#[test]
fn active_key_long_note_uses_long_notes_path() {
    let document = doc(&[(2, NoteEvent::new(0, 2000, 60, 100, 0))], 480);
    let index = TrackIndex::build(&document);
    let mut out = [NO_TRACK; 256];
    let mut scratch = Vec::new();
    compute_active_tracks(&document, &index, 1500.5, 128, &mut scratch, &mut out);
    assert_eq!(out[60], 2, "长音符跨越远处落点线也必须点亮");
}

#[test]
fn lod_switches_same_as_piano_roll_and_coverage_uses_pfa_priority() {
    // 128 键 / 480 PPQ；密集覆盖让默认缩放走覆盖 LOD。
    let mut notes = Vec::new();
    for i in 0..200u32 {
        notes.push((0, NoteEvent::new(i * 4, i * 4 + 60, 60, 100, 0)));
        notes.push((3, NoteEvent::new(i * 4 + 1, i * 4 + 50, 60, 100, 0)));
    }
    let document = doc(&notes, 480);
    let index = TrackIndex::build(&document);
    let lod = WaterfallLod::build_with_index(&document, &index, 2, 128);
    let mut renderer = CpuWaterfallRenderer::new(true);
    let zoom = 0.1; // 基础覆盖 bin 8 tick × 0.1 ≤ 2px → Coverage
    let p = params(200, 220, 128, zoom, 0.0, 9);
    renderer.update(&document, &index, Some(&lod), &p);
    assert!(
        matches!(
            renderer.last_lod_mode(),
            Some(WaterfallLodMode::Coverage { .. })
        ),
        "应与钢琴卷帘同阈值切覆盖 LOD，实际 {:?}",
        renderer.last_lod_mode()
    );
    // 同 bin 内轨 3 起点更晚（+1 tick）：PFA 优先级下轨 3 胜出。
    let layout = KeyLayout::new(p.width, p.height, p.key_count);
    let col = layout.column(60).expect("key 60");
    let x = ((col.px0 + col.px1) / 2) as u32;
    let style = WaterfallStyle::new(document.track_count(), 9);
    let expected = style.overlay_rgb(3);
    let mut found = false;
    for y in 0..layout.note_rows() {
        if let Some(pixel) = renderer.frame().pixel(x, y)
            && pixel[3] == 255
            && pixel[..3] == expected
        {
            found = true;
            break;
        }
    }
    assert!(found, "覆盖 LOD 必须出现后起轨（轨 3）的颜色");

    // 放大到覆盖不可用：Exact。
    let p_exact = params(200, 220, 128, 10.0, 0.0, 9);
    renderer.update(&document, &index, Some(&lod), &p_exact);
    assert_eq!(renderer.last_lod_mode(), Some(WaterfallLodMode::Exact));
}

#[test]
fn overview_reached_when_coverage_unavailable_and_many_measures() {
    // division=4 → 1 小节 16 tick；文档 60 小节。
    let mut notes = Vec::new();
    for i in 0..60u32 {
        notes.push((0, NoteEvent::new(i * 16, i * 16 + 8, 60, 100, 0)));
    }
    let document = doc(&notes, 4);
    let index = TrackIndex::build(&document);
    let lod = WaterfallLod::build_with_index(&document, &index, 2, 128);
    let mut renderer = CpuWaterfallRenderer::new(true);
    // zoom=0.5：基础覆盖 bin 8 × 0.5 = 4px > 2px → 覆盖不可用；
    // 高度 300 → note 区约 264px ↔ 528 tick ≈ 33 小节 ≥ 30。
    let p = params(120, 300, 128, 0.5, 0.0, 9);
    renderer.update(&document, &index, Some(&lod), &p);
    assert!(
        matches!(
            renderer.last_lod_mode(),
            Some(WaterfallLodMode::Overview { .. })
        ),
        "覆盖不可用且 ≥30 小节必须切热力图，实际 {:?}",
        renderer.last_lod_mode()
    );
}

#[test]
fn active_keys_on_full_render_match_direct_query() {
    let document = doc(&[(0, NoteEvent::new(0, 100, 60, 100, 0))], 480);
    let index = TrackIndex::build(&document);
    let mut out = [NO_TRACK; 256];
    let mut scratch = Vec::new();
    compute_active_tracks(&document, &index, 0.0, 128, &mut scratch, &mut out);
    assert_eq!(out[60], 0);
    let _ = opaque_argb(MAIN_TRACK_RGB);
    let layout = KeyLayout::new(100, 100, 128);
    assert!(
        !layout.black_overlays(1).is_empty(),
        "黑键 C# 必须有预计算覆盖段"
    );
}

#[test]
fn coverage_lod_advance_matches_full_render_pixels() {
    let mut notes = Vec::new();
    for track in 0..4usize {
        for i in 0..200u32 {
            notes.push((
                track,
                NoteEvent::new(
                    i * 4 + track as u32,
                    i * 4 + 60,
                    48 + ((i * 3 + track as u32) % 24) as u8,
                    100,
                    0,
                ),
            ));
        }
    }
    let document = doc(&notes, 480);
    let index = TrackIndex::build(&document);
    let lod = WaterfallLod::build_with_index(&document, &index, 2, 128);
    let zoom = 0.1f32;
    let mut renderer = CpuWaterfallRenderer::new(true);
    renderer.update(
        &document,
        &index,
        Some(&lod),
        &params(180, 220, 128, zoom, 0.0, 2),
    );
    let mut scroll = 0i64;
    for step in [3i64, 7, 11, 2, 9] {
        scroll += step;
        let p = params(180, 220, 128, zoom, scroll as f32, 2);
        assert!(renderer.update(&document, &index, Some(&lod), &p));
        assert!(matches!(
            renderer.last_lod_mode(),
            Some(WaterfallLodMode::Coverage { .. })
        ));
        let mut fresh = CpuWaterfallRenderer::new(true);
        fresh.update(&document, &index, Some(&lod), &p);
        assert_eq!(
            renderer.frame().pixels.as_ref(),
            fresh.frame().pixels.as_ref(),
            "覆盖 LOD 平移必须与同 scroll 整帧逐像素一致（scroll={scroll}）"
        );
    }
}

#[test]
fn overview_lod_advance_matches_full_render_pixels() {
    let mut notes = Vec::new();
    for i in 0..120u32 {
        notes.push((
            0,
            NoteEvent::new(i * 16, i * 16 + 8, 60 + (i % 12) as u8, 100, 0),
        ));
        notes.push((5, NoteEvent::new(i * 16 + 4, i * 16 + 12, 72, 100, 0)));
    }
    // division=4 → 1 小节 16 tick；120 小节足够触发热力图。
    let document = doc(&notes, 4);
    let index = TrackIndex::build(&document);
    let lod = WaterfallLod::build_with_index(&document, &index, 2, 128);
    let zoom = 0.5f32;
    let mut renderer = CpuWaterfallRenderer::new(true);
    renderer.update(
        &document,
        &index,
        Some(&lod),
        &params(120, 300, 128, zoom, 0.0, 9),
    );
    assert!(matches!(
        renderer.last_lod_mode(),
        Some(WaterfallLodMode::Overview { .. })
    ));
    let mut scroll = 0i64;
    for step in [2i64, 5, 3, 7, 4] {
        scroll += step;
        let p = params(120, 300, 128, zoom, scroll as f32, 9);
        assert!(renderer.update(&document, &index, Some(&lod), &p));
        assert!(matches!(
            renderer.last_lod_mode(),
            Some(WaterfallLodMode::Overview { .. })
        ));
        let mut fresh = CpuWaterfallRenderer::new(true);
        fresh.update(&document, &index, Some(&lod), &p);
        assert_eq!(
            renderer.frame().pixels.as_ref(),
            fresh.frame().pixels.as_ref(),
            "热力图平移必须与同 scroll 整帧逐像素一致（scroll={scroll}）"
        );
    }
}

#[test]
fn coverage_lod_paints_current_track_blue() {
    let mut notes = Vec::new();
    for i in 0..80u32 {
        notes.push((3, NoteEvent::new(i * 4, i * 4 + 60, 60, 100, 0)));
    }
    let document = doc(&notes, 480);
    let index = TrackIndex::build(&document);
    let lod = WaterfallLod::build_with_index(&document, &index, 2, 128);
    let mut renderer = CpuWaterfallRenderer::new(true);
    let p = params(160, 220, 128, 0.1, 0.0, 3);
    renderer.update(&document, &index, Some(&lod), &p);
    assert!(matches!(
        renderer.last_lod_mode(),
        Some(WaterfallLodMode::Coverage { .. })
    ));
    let layout = KeyLayout::new(p.width, p.height, p.key_count);
    let col = layout.column(60).expect("key 60");
    let x = ((col.px0 + col.px1) / 2) as u32;
    let found = (0..layout.note_rows()).any(|y| {
        renderer
            .frame()
            .pixel(x, y)
            .is_some_and(|pixel| pixel[3] == 255 && pixel[..3] == MAIN_TRACK_RGB)
    });
    assert!(found, "覆盖 LOD 必须对当前轨使用主轨蓝");
}

#[test]
fn coverage_lod_latest_start_then_higher_track_wins() {
    // 同 bin 内：轨 5 先起，轨 2 后起 → 轨 2 胜出；同起点的另两轨由更高轨胜出。
    let document = doc(
        &[
            (5, NoteEvent::new(1000, 3000, 60, 100, 0)),
            (2, NoteEvent::new(1004, 3000, 60, 100, 0)),
            (1, NoteEvent::new(1000, 3000, 64, 100, 0)),
            (4, NoteEvent::new(1000, 3000, 64, 100, 0)),
        ],
        480,
    );
    let index = TrackIndex::build(&document);
    let lod = WaterfallLod::build_with_index(&document, &index, 1, 128);
    let layout = KeyLayout::new(240, 220, 128);
    let y = row_with_tick(&layout, 0.1, 0.0, 1002.0, 1007.0);
    let style = WaterfallStyle::new(document.track_count(), 9);
    let mut renderer = CpuWaterfallRenderer::new(true);
    let p = params(240, 220, 128, 0.1, 0.0, 9);
    renderer.update(&document, &index, Some(&lod), &p);
    assert!(matches!(
        renderer.last_lod_mode(),
        Some(WaterfallLodMode::Coverage { .. })
    ));
    for (key, expected_track) in [(60u8, 2usize), (64, 4)] {
        let col = layout.column(usize::from(key)).expect("key column");
        let x = ((col.px0 + col.px1) / 2) as u32;
        let pixel = renderer.frame().pixel(x, y).expect("pixel");
        assert_eq!(
            &pixel[..3],
            &style.overlay_rgb(expected_track),
            "key {key} 覆盖单元必须由 PFA 最高优先级轨 {expected_track} 胜出"
        );
        assert_eq!(pixel[3], 255);
    }
}

#[test]
fn coverage_lod_current_track_color_is_not_priority() {
    // 当前轨 5 起步更早：不得因主轨身份置顶；后起的轨 2 胜出。
    let document = doc(
        &[
            (5, NoteEvent::new(1000, 3000, 60, 100, 0)),
            (2, NoteEvent::new(1004, 3000, 60, 100, 0)),
        ],
        480,
    );
    let index = TrackIndex::build(&document);
    let lod = WaterfallLod::build_with_index(&document, &index, 1, 128);
    let layout = KeyLayout::new(240, 220, 128);
    let col = layout.column(60).expect("key 60");
    let x = ((col.px0 + col.px1) / 2) as u32;
    let y = row_with_tick(&layout, 0.1, 0.0, 1002.0, 1007.0);
    let mut renderer = CpuWaterfallRenderer::new(true);
    let p = params(240, 220, 128, 0.1, 0.0, 5);
    renderer.update(&document, &index, Some(&lod), &p);
    let style = WaterfallStyle::new(document.track_count(), 5);
    assert_eq!(
        &renderer.frame().pixel(x, y).expect("pixel")[..3],
        &style.overlay_rgb(2),
        "当前轨仅改颜色；PFA 优先级由起点决定"
    );
}

/// 找一行像素中心落入 `[tick_lo, tick_hi)` 的行（与 `lod_render::row_tick` 同式）。
fn row_with_tick(layout: &KeyLayout, zoom: f32, scroll: f32, tick_lo: f32, tick_hi: f32) -> u32 {
    (0..layout.note_rows())
        .find(|&y| {
            let tick = (f64::from(scroll) - y as f64 - 0.5 + f64::from(layout.keyboard_y()))
                / f64::from(zoom);
            tick >= f64::from(tick_lo) && tick < f64::from(tick_hi)
        })
        .expect("必须有落入该 tick 区间的行")
}

#[test]
fn keyboard_256_renders_top_octave_white_key() {
    let document = doc(&[(0, NoteEvent::new(0, 400, 127, 100, 0))], 480);
    let index = TrackIndex::build(&document);
    let mut renderer = CpuWaterfallRenderer::new(true);
    let p = params(400, 300, 256, 1.0, 0.0, 9);
    assert!(renderer.update(&document, &index, None, &p));
    let layout = KeyLayout::new(400, 300, 256);
    let col = layout.column(127).expect("key 127");
    assert!(!col.is_black, "127 在 256 键布局中为白键");
    let x = ((col.px0 + col.px1) / 2) as u32;
    let (_, _, y0, y1) = layout.note_rect(127, 0, 400, 1.0, 0.0).expect("rect");
    let y = ((y0.max(0) + y1.min(layout.note_rows() as i32)) / 2) as u32;
    let style = WaterfallStyle::new(document.track_count(), 9);
    let pixel = renderer.frame().pixel(x, y).expect("pixel");
    assert_eq!(&pixel[..3], &style.overlay_rgb(0));
    assert_eq!(pixel[3], 255);
}

#[test]
fn active_black_key_uses_black_base_blend() {
    let document = doc(&[(1, NoteEvent::new(100, 300, 61, 100, 0))], 480);
    let index = TrackIndex::build(&document);
    let mut renderer = CpuWaterfallRenderer::new(true);
    let p = params(400, 300, 128, 1.0, 100.0, 9);
    renderer.update(&document, &index, None, &p);
    let layout = KeyLayout::new(400, 300, 128);
    let col = layout.column(61).expect("C#");
    assert!(col.is_black);
    let x = ((col.px0 + col.px1) / 2) as u32;
    let y = ((col.kb_y0 + col.kb_y1) / 2) as u32;
    let style = WaterfallStyle::new(document.track_count(), 9);
    let expected = blend_active(0, style.overlay_rgb(1));
    let pixel = renderer.frame().pixel(x, y).expect("pixel");
    assert_eq!(&pixel[..3], &expected, "黑键活跃混合必须以黑底 0 计算");
    assert_eq!(pixel[3], 255);
}

#[test]
fn coverage_black_key_layer_covers_white_overlap() {
    // 黑键 61 列左半段覆盖在白色 60 上：PFA 键层顺序黑键层恒后画，与轨/起点无关。
    let layout = KeyLayout::new(400, 300, 128);
    let span = layout
        .black_overlays(61)
        .iter()
        .find(|span| span.white_key == 60)
        .copied()
        .expect("C# 左半段应覆盖白键 C");
    let x = ((span.x0 + span.x1) / 2) as u32;
    let y = layout.note_rows().saturating_sub(10);
    for (black_track, white_track) in [(0usize, 1usize), (1, 0)] {
        let document = doc(
            &[
                (black_track, NoteEvent::new(0, 2000, 61, 100, 0)),
                (white_track, NoteEvent::new(0, 2000, 60, 100, 0)),
            ],
            480,
        );
        let index = TrackIndex::build(&document);
        let lod = WaterfallLod::build_with_index(&document, &index, 1, 128);
        let mut renderer = CpuWaterfallRenderer::new(true);
        let p = params(400, 300, 128, 0.1, 0.0, 9);
        renderer.update(&document, &index, Some(&lod), &p);
        let style = WaterfallStyle::new(document.track_count(), 9);
        let expected = style.overlay_rgb(black_track);
        let pixel = renderer.frame().pixel(x, y).expect("overlap pixel");
        assert_eq!(
            &pixel[..3],
            &expected,
            "黑键层重叠像素必须由黑键音符胜出（black={black_track}, white={white_track}）"
        );
        assert_eq!(pixel[3], 255);
    }
}

#[test]
fn simd_and_scalar_renderers_match_in_coverage_and_exact() {
    let mut notes = Vec::new();
    for track in 0..3usize {
        for i in 0..120u32 {
            notes.push((
                track,
                NoteEvent::new(
                    i * 4,
                    i * 4 + 40,
                    48 + ((i + track as u32) % 24) as u8,
                    100,
                    0,
                ),
            ));
        }
    }
    let document = doc(&notes, 480);
    let index = TrackIndex::build(&document);
    let lod = WaterfallLod::build_with_index(&document, &index, 2, 128);
    for (zoom, scroll, mode) in [(0.1f32, 3.0f32, "覆盖"), (10.0, 50.0, "Exact")] {
        let p = params(160, 220, 128, zoom, scroll, 2);
        let mut scalar = CpuWaterfallRenderer::new(true);
        let mut simd = CpuWaterfallRenderer::new(false);
        scalar.update(&document, &index, Some(&lod), &p);
        simd.update(&document, &index, Some(&lod), &p);
        assert_eq!(
            scalar.frame().pixels.as_ref(),
            simd.frame().pixels.as_ref(),
            "SIMD 与标量输出必须逐像素一致（{mode}）"
        );
    }
}
