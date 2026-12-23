//! `TrackCursor` / `render_band` PFA 降序优先级与边界回归。
//!
//! PFA 画家序：同轨/跨轨统一按 `(start_tick, 轨下标, 轨内事件序)` 升序绘制，
//! 后画者覆盖。光栅实现为「降序优先级 + first-wins」，因此 `draw_order` 是
//! 优先级从高到低（start 大先、同起点高轨先、同轨后事件先）。

use std::sync::Arc;

use lumino_midi_model::{MidiDocument, NoteEvent};

use super::{BandJob, BandStats, TrackCursor, render_band};
use crate::{
    buffer::BandBuffer, camera::CanvasCamera, color::NoteStyle, index::TrackIndex, simd::SimdLevel,
};

/// band 宽度（1px/tick，start < 1200 的音符可见；长音可跨出右界被裁剪）。
const BAND_WIDTH: u32 = 1200;
/// band 高度：zoom_y = 2 时覆盖 128 键。
const BAND_HEIGHT: u32 = 256;
/// 纵向缩放（px/key）。
const ZOOM_Y: f32 = 2.0;
/// 键数。
const KEY_COUNT: u16 = 128;

/// 用给定插入顺序构造 1 轨文档（同 tick 的插入顺序 = 源索引顺序）。
fn document(notes: &[NoteEvent]) -> MidiDocument {
    let mut document = MidiDocument::empty_with_tracks(1, 480);
    for note in notes {
        assert!(document.insert_note(0, *note), "音符必须插入成功");
    }
    document
}

/// 构造 band 作业：`current_track = 1`（文档只有 0 轨）表示不跳过任何轨。
fn job_for(
    document: Arc<MidiDocument>,
    tick_lo: u32,
    tick_hi: u32,
    key_min: u16,
    key_max: u16,
) -> BandJob {
    job_for_current(document, tick_lo, tick_hi, key_min, key_max, 1)
}

fn job_for_current(
    document: Arc<MidiDocument>,
    tick_lo: u32,
    tick_hi: u32,
    key_min: u16,
    key_max: u16,
    current_track: usize,
) -> BandJob {
    let track_count = document.notes.len();
    let index = Arc::new(TrackIndex::build(document.as_ref()));
    BandJob {
        x0: 0,
        x1: BAND_WIDTH,
        camera: CanvasCamera {
            width: BAND_WIDTH,
            height: BAND_HEIGHT,
            scroll_x: 0.0,
            scroll_y: 0.0,
            zoom_x: 1.0,
            zoom_y: ZOOM_Y,
            key_count: KEY_COUNT,
        },
        tick_lo,
        tick_hi,
        key_min,
        key_max,
        current_track,
        muted: Arc::from(Vec::<bool>::new()),
        style: Arc::new(NoteStyle::new(track_count.max(1))),
        index,
        document,
        simd: SimdLevel::detect(false),
        early_coverage: false,
    }
}

/// 渲染一条 band，返回统计（测试构建里带 `draw_order`）。
fn render(
    document: &MidiDocument,
    tick_lo: u32,
    tick_hi: u32,
    key_min: u16,
    key_max: u16,
) -> BandStats {
    let job = job_for(
        Arc::new(document.clone()),
        tick_lo,
        tick_hi,
        key_min,
        key_max,
    );
    let mut buffer = BandBuffer::default();
    render_band(&job, &mut buffer)
}

/// 同 start_tick：短音先插入（事件序更小）→ 长音优先级更高，先画长音。
#[test]
fn same_start_short_first_long_has_higher_priority() {
    let short = NoteEvent::new(100, 300, 60, 100, 0); // 200 tick ≤ LOOKBACK
    let long = NoteEvent::new(100, 1100, 62, 100, 0); // 1000 tick > LOOKBACK
    let stats = render(&document(&[short, long]), 0, 1200, 60, 70);
    assert_eq!(
        stats.draw_order,
        vec![long, short],
        "同起点长音后插入（事件序更大）必须优先绘制并覆盖"
    );
    assert_eq!(stats.visible_notes, 2, "两条音符都必须真正画出");
}

/// 同 start_tick：长音先插入（事件序更小）→ 短音优先级更高，先画短音。
#[test]
fn same_start_long_first_short_has_higher_priority() {
    let long = NoteEvent::new(100, 1100, 62, 100, 0);
    let short = NoteEvent::new(100, 300, 60, 100, 0);
    let stats = render(&document(&[long, short]), 0, 1200, 60, 70);
    assert_eq!(
        stats.draw_order,
        vec![short, long],
        "同起点短音后插入（事件序更大）必须优先绘制并覆盖"
    );
    assert_eq!(stats.visible_notes, 2);
}

/// 同 start 多条长音 + 多条短音混插：顺序必须等于文档源序逆序。
#[test]
fn same_start_mixed_notes_follow_reverse_document_order() {
    let a = NoteEvent::new(100, 300, 60, 100, 0); // 短
    let b = NoteEvent::new(100, 1100, 62, 100, 0); // 长
    let c = NoteEvent::new(100, 400, 64, 100, 0); // 短
    let d = NoteEvent::new(100, 1600, 66, 100, 0); // 长
    let stats = render(&document(&[a, b, c, d]), 0, 1200, 60, 70);
    assert_eq!(
        stats.draw_order,
        vec![d, c, b, a],
        "同 tick 混插必须按源序逆序（后事件先画）"
    );
    assert_eq!(stats.visible_notes, 4);
}

/// 不同 start_tick 的长/短音符按 start 降序归并。
#[test]
fn different_starts_sort_descending() {
    let n100 = NoteEvent::new(100, 200, 60, 100, 0); // 短
    let n200 = NoteEvent::new(200, 1200, 62, 100, 0); // 长
    let n300 = NoteEvent::new(300, 400, 64, 100, 0); // 短
    let n400 = NoteEvent::new(400, 1300, 66, 100, 0); // 长
    let n500 = NoteEvent::new(500, 600, 68, 100, 0); // 短
    // 乱序插入：容器内部仍按 start_tick 排序。
    let stats = render(&document(&[n300, n500, n100, n400, n200]), 0, 1400, 60, 70);
    assert_eq!(
        stats.draw_order,
        vec![n500, n400, n300, n200, n100],
        "长短混合流必须按 start_tick 降序（后起优先）"
    );
    assert_eq!(stats.visible_notes, 5);
}

/// 组内 key 越界 / `end < tick_lo` 不画，但两条流推进正确（后续音符不漏）。
#[test]
fn tick_group_filters_bad_notes_without_stalling_streams() {
    let long_ends_before_window = NoteEvent::new(0, 550, 62, 100, 0); // 550 > 512 且 end < 600
    let short_ends_before_window = NoteEvent::new(100, 500, 60, 100, 0); // end < 600
    let short_key_out = NoteEvent::new(100, 612, 20, 100, 0); // 512 tick，边界上仍算窗口音符
    let long_in_group = NoteEvent::new(100, 1100, 62, 100, 0);
    let short_in_group = NoteEvent::new(100, 612, 64, 100, 0);
    let short_later = NoteEvent::new(700, 712, 66, 100, 0);
    let long_later = NoteEvent::new(700, 1700, 68, 100, 0);
    let short_last = NoteEvent::new(800, 812, 70, 100, 0);

    let stats = render(
        &document(&[
            long_ends_before_window,
            short_ends_before_window,
            short_key_out,
            long_in_group,
            short_in_group,
            short_later,
            long_later,
            short_last,
        ]),
        600,
        1200,
        60,
        70,
    );
    assert_eq!(
        stats.draw_order,
        vec![
            short_last,
            long_later,
            short_later,
            short_in_group,
            long_in_group
        ],
        "组内越界/跨出窗口的音符不得绘制，且后续 tick 的音符不得漏画"
    );
    assert_eq!(
        stats.visible_notes, 5,
        "只有落在窗口与 key 范围内的音符计数"
    );
}

/// `u32::MAX` 的组：右界不得溢出，只取该 tick（不漏、不越界）。
#[test]
fn tick_group_at_u32_max_covers_only_that_tick() {
    let previous_tick = NoteEvent::new(u32::MAX - 1, u32::MAX, 60, 100, 0);
    let max_tick = NoteEvent::new(u32::MAX, u32::MAX, 62, 100, 0);
    let document = Arc::new(document(&[previous_tick, max_tick]));
    let job = job_for_current(Arc::clone(&document), u32::MAX - 1, u32::MAX, 60, 70, 1);
    let notes = document.track_notes(0);
    let mut cursor = TrackCursor::new(&job, 0, notes, job.index.long_notes(0));
    let mut order = Vec::new();
    while let Some(note) = cursor.next_note() {
        order.push(note);
    }
    assert_eq!(
        order,
        vec![max_tick, previous_tick],
        "u32::MAX 边界：两 tick 音符均须覆盖且按 start 降序绘制"
    );
}

/// 提前退出必须跳过被更高优先级轨完全遮挡的后续轨，且像素逐位一致。
#[test]
fn early_coverage_skips_occluded_tracks_pixel_exact() {
    let mut document = MidiDocument::empty_with_tracks(2, 480);
    // 轨 0 / 轨 1 覆盖同一批像素（轨 1 优先级更高，先画并占满）。
    for tick in 0..1200 {
        for key in 60..66 {
            document.insert_note(0, NoteEvent::new(tick, tick + 1, key, 100, 0));
            document.insert_note(1, NoteEvent::new(tick, tick + 1, key, 100, 1));
        }
    }
    let document = Arc::new(document);
    let mut early_job = job_for_current(Arc::clone(&document), 0, 1200, 60, 65, 2);
    early_job.early_coverage = true;
    let mut full_job = job_for_current(document, 0, 1200, 60, 65, 2);
    full_job.early_coverage = false;

    let mut early_buffer = BandBuffer::default();
    let early = render_band(&early_job, &mut early_buffer);
    let mut full_buffer = BandBuffer::default();
    let full = render_band(&full_job, &mut full_buffer);

    assert!(early.covered >= early.coverage_target);
    assert!(
        early.visible_notes < full.visible_notes,
        "提前退出必须跳过被完全遮挡的后续轨：{} vs {}",
        early.visible_notes,
        full.visible_notes
    );
    assert_eq!(
        early_buffer.pixels, full_buffer.pixels,
        "提前退出不得改变任何像素"
    );
}

#[test]
fn window_only_stream_sorts_descending() {
    let n1 = NoteEvent::new(100, 200, 60, 100, 0);
    let n2 = NoteEvent::new(100, 300, 62, 100, 0);
    let n3 = NoteEvent::new(200, 300, 64, 100, 0);
    let stats = render(&document(&[n1, n2, n3]), 0, 400, 60, 70);
    assert_eq!(stats.draw_order, vec![n3, n2, n1]);
    assert_eq!(stats.visible_notes, 3);
}

/// 跨轨 PFA：后起音符（更小轨）覆盖先起音符（更大轨）；同起点高轨胜出。
#[test]
fn cross_track_pfa_later_start_then_higher_track() {
    let mut document = MidiDocument::empty_with_tracks(2, 480);
    // 轨 1 先开始且长；轨 0 后开始，按 PFA 应胜出。
    document.insert_note(1, NoteEvent::new(10, 400, 60, 100, 0));
    document.insert_note(0, NoteEvent::new(100, 200, 60, 100, 0));
    // 同起点 500：高轨 1 胜出。
    document.insert_note(0, NoteEvent::new(500, 600, 62, 100, 0));
    document.insert_note(1, NoteEvent::new(500, 600, 62, 100, 0));
    let document = Arc::new(document);
    let job = job_for_current(Arc::clone(&document), 0, 1200, 60, 70, 99);
    let mut buffer = BandBuffer::default();
    let stats = render_band(&job, &mut buffer);
    assert_eq!(
        stats.draw_order,
        vec![
            NoteEvent::new(500, 600, 62, 100, 0), // 轨 1 同起点在后（事件序高）
            NoteEvent::new(500, 600, 62, 100, 0), // 轨 0
            NoteEvent::new(100, 200, 60, 100, 0),
            NoteEvent::new(10, 400, 60, 100, 0),
        ],
        "跨轨顺序：start 降序，同起点高轨先画"
    );
    // 像素断言：key 60（y=134..136）x=150 处由后起轨 0 胜出；key 62（y=130..132）由高轨 1 胜出。
    // 行高 2px 小于上下描边，取轨描边色即可区分两轨。
    let style = &job.style;
    let row60 = job.camera.key_to_y(60) as usize + 1;
    let row62 = job.camera.key_to_y(62) as usize + 1;
    assert_eq!(
        buffer.pixels[row60 * BAND_WIDTH as usize + 150],
        style.border(0),
        "轨 0 后起音符必须覆盖先起的轨 1"
    );
    assert_eq!(
        buffer.pixels[row62 * BAND_WIDTH as usize + 550],
        style.border(1),
        "同起点必须由更高轨 1 胜出"
    );
}

/// 同轨同起点：后事件序音符胜出（不只是绘制顺序）。
#[test]
fn same_track_same_start_later_event_wins_pixel() {
    let early = NoteEvent::new(100, 300, 60, 100, 0);
    let late = NoteEvent::new(100, 200, 60, 100, 0);
    let document = Arc::new(document(&[early, late]));
    let job = job_for_current(Arc::clone(&document), 0, 400, 60, 70, 1);
    let mut buffer = BandBuffer::default();
    let stats = render_band(&job, &mut buffer);
    assert_eq!(stats.draw_order, vec![late, early]);
    let row = job.camera.key_to_y(60) as usize + 1;
    assert_eq!(
        buffer.pixels[row * BAND_WIDTH as usize + 150],
        job.style.border(0),
        "后事件序音符（late）必须在重叠区占住像素"
    );
}

/// 占用倒排过滤与全轨扫描必须逐像素一致（含跨桶长音、当前轨跳过）。
#[test]
fn occupancy_filtered_render_matches_full_scan_pixels() {
    let mut document = MidiDocument::empty_with_tracks(8, 480);
    let mut state = 0x2545_f491_4f6c_dd1du64;
    for track in 0..8usize {
        for index in 0..60u32 {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            let start = (state % 9_000) as u32;
            let len = if index % 9 == 0 {
                600 + (state % 1_200) as u32
            } else {
                1 + (state % 300) as u32
            };
            let key = 48 + ((track as u32 * 5 + index) % 24) as u8;
            document.insert_note(track, NoteEvent::new(start, start + len, key, 100, 0));
        }
    }
    document.total_ticks = 12_000;
    let document = Arc::new(document);
    let job_occ = job_for_current(Arc::clone(&document), 1_000, 2_000, 48, 72, 3);
    assert!(
        job_occ.index.occupancy.is_some(),
        "测试文档应命中占用倒排路径"
    );
    let mut job_full = job_occ.clone();
    job_full.index = Arc::new(job_occ.index.without_occupancy());

    let mut buf_occ = BandBuffer::default();
    let stats_occ = render_band(&job_occ, &mut buf_occ);
    let mut buf_full = BandBuffer::default();
    let stats_full = render_band(&job_full, &mut buf_full);

    assert_eq!(buf_occ.pixels, buf_full.pixels, "像素必须逐位一致");
    assert_eq!(buf_occ.owner, buf_full.owner, "owner 掩码必须一致");
    assert_eq!(stats_occ.visible_notes, stats_full.visible_notes);
    assert_eq!(stats_occ.covered, stats_full.covered);
    assert_eq!(
        stats_occ.draw_order, stats_full.draw_order,
        "绘制顺序必须一致"
    );
}
