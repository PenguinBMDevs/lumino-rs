//! `TrackIndex` 聚合 / 掩码 / 上限回归（`index.rs` 的子模块，守住单文件 ≤600 行）。

use lumino_midi_model::{MidiDocument, NoteEvent};

use super::{MAX_MEASURE_BUCKETS, TrackIndex};

fn document() -> MidiDocument {
    let mut document = MidiDocument::empty_with_tracks(2, 480);
    document.insert_note(0, NoteEvent::new(0, 100, 60, 100, 0));
    // 600 tick > LOOKBACK_TICKS，进入 long_notes。
    document.insert_note(0, NoteEvent::new(100, 700, 62, 100, 0));
    document.insert_note(1, NoteEvent::new(200, 300, 64, 100, 0));
    document
}

/// 并行分片构建必须与单线程逐字一致（多轨 / 长音符 / 多小节 / key 掩码）。
#[test]
fn parallel_build_matches_sequential() {
    let mut document = MidiDocument::empty_with_tracks(40, 480);
    for track in 0..40usize {
        for index in 0..64usize {
            let start = (index as u32 * 137 + track as u32 * 53) % 20_000;
            let len = if index % 11 == 0 {
                800 + track as u32 * 7
            } else {
                1 + (index as u32 * 13 + track as u32) % 400
            };
            let key = (36 + (track + index) % 60) as u8;
            document.insert_note(track, NoteEvent::new(start, len, key, 100, 0));
        }
    }
    // 测试音符没有维护 total_ticks（保持 0 → 覆盖容量只有 2 桶），部分音符越界
    // 会整体放弃占用倒排；并行 / 串行必须给出一致结论。
    let parallel = TrackIndex::build(&document);
    let sequential = super::finalize_index(super::build_sequential(&document));
    assert_eq!(parallel.max_len, sequential.max_len);
    assert_eq!(parallel.short_note_ticks, sequential.short_note_ticks);
    assert_eq!(parallel.long_notes, sequential.long_notes);
    assert_eq!(parallel.long_note_count, sequential.long_note_count);
    assert_eq!(parallel.measure_counts, sequential.measure_counts);
    assert_eq!(parallel.measure_ticks, sequential.measure_ticks);
    assert_eq!(parallel.densest_measure, sequential.densest_measure);
    assert_eq!(
        parallel.densest_measure_notes,
        sequential.densest_measure_notes
    );
    assert_eq!(parallel.total_notes, sequential.total_notes);
    assert_eq!(parallel.track_note_counts, sequential.track_note_counts);
    assert_eq!(parallel.track_max_keys, sequential.track_max_keys);
    assert_eq!(parallel.key_masks, sequential.key_masks);
    assert_eq!(parallel.key_mask_measures, sequential.key_mask_measures);
    assert!(parallel.occupancy.is_none());
    assert_eq!(parallel.occupancy, sequential.occupancy);
    assert_eq!(parallel.occupancy_extra, sequential.occupancy_extra);
}

/// 合法音符 + 足够 total_ticks：并行与串行的占用倒排必须逐字一致且成功建立。
#[test]
fn parallel_occupancy_matches_sequential() {
    let mut document = MidiDocument::empty_with_tracks(40, 480);
    for track in 0..40usize {
        for index in 0..64u32 {
            let start = (index * 137 + track as u32 * 53) % 20_000;
            let len = if index % 11 == 0 {
                800 + track as u32 * 7
            } else {
                1 + (index * 13 + track as u32) % 400
            };
            let key = (36 + (track as u32 + index) % 60) as u8;
            document.insert_note(track, NoteEvent::new(start, start + len, key, 100, 0));
        }
    }
    document.total_ticks = 24_000;
    let parallel = TrackIndex::build(&document);
    let sequential = super::finalize_index(super::build_sequential(&document));
    assert!(
        parallel.occupancy.is_some(),
        "24k tick 覆盖范围内应成功建立占用倒排"
    );
    assert_eq!(parallel.occupancy, sequential.occupancy);
    assert_eq!(parallel.occupancy_extra, sequential.occupancy_extra);
    let mut parallel_out = Vec::new();
    let mut sequential_out = Vec::new();
    for (lo, hi) in [(0u32, 500u32), (1_900, 2_300), (19_500, 20_500)] {
        let p = parallel.occupancy_candidates(lo, hi, &mut parallel_out);
        let s = sequential.occupancy_candidates(lo, hi, &mut sequential_out);
        assert_eq!(p, s);
        assert_eq!(parallel_out, sequential_out);
    }
}

/// 占用倒排候选必须覆盖窗口内所有可能命中的轨（短音 lookback + 跨窗长音）。
#[test]
fn occupancy_candidates_cover_window_hits() {
    let mut document = MidiDocument::empty_with_tracks(24, 480);
    let mut state = 0x1234_5678_9abc_def0u64;
    for track in 0..24usize {
        for index in 0..40u32 {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            let start = (state % 190_000) as u32;
            let len = if index % 7 == 0 {
                600 + (index * 137) % 4000
            } else {
                1 + (index * 13) % 400
            };
            let key = 36 + ((track as u32 * 3 + index) % 60) as u8;
            document.insert_note(track, NoteEvent::new(start, start + len, key, 100, 0));
        }
    }
    document.total_ticks = 200_000;
    let index = TrackIndex::build(&document);
    assert!(
        index.occupancy.is_some(),
        "200k tick / 24 轨应成功建立占用倒排"
    );
    let mut out = Vec::new();
    let mut checked = 0usize;
    for step in 0..200u32 {
        let lo = (step * 997) % 198_000;
        let hi = lo + (step % 5 + 1) * 137;
        let candidates = index.occupancy_candidates(lo, hi, &mut out);
        assert!(candidates.is_some(), "窗口 [{lo}, {hi}] 不应超出覆盖范围");
        for track in 0..24usize {
            let lookback = index.lookback(track);
            let hit = document.track_notes(track).iter().any(|note| {
                let short = note.start_tick >= lo.saturating_sub(lookback)
                    && note.start_tick <= hi
                    && note.length() <= super::LOOKBACK_TICKS
                    && note.end_tick >= lo;
                let long = note.length() > super::LOOKBACK_TICKS
                    && note.start_tick <= hi
                    && note.end_tick >= lo;
                short || long
            });
            if hit {
                assert!(
                    out.binary_search(&(track as u32)).is_ok(),
                    "窗口 [{lo}, {hi}] 漏掉命中轨 {track}"
                );
                checked += 1;
            }
        }
    }
    assert!(checked > 0, "采样窗口必须实际命中若干轨");
}

/// 增量插入的轨必须进入 `occupancy_extra`，窗口候选包含该轨（桶表未重建也不漏画）。
#[test]
fn occupancy_marks_incremental_insert_track() {
    let mut document = MidiDocument::empty_with_tracks(8, 480);
    document.insert_note(0, NoteEvent::new(0, 100, 60, 100, 0));
    document.total_ticks = 10_000;
    let index = TrackIndex::build(&document);
    assert!(index.occupancy.is_some());
    let mut out = Vec::new();
    assert!(index.occupancy_candidates(8000, 8010, &mut out).is_some());
    assert!(!out.contains(&7), "插入前窗口内没有轨 7");

    let inserted = NoteEvent::new(8000, 8100, 60, 100, 0);
    let next = index.with_changes_fast(7, &[], &[inserted]);
    assert!(next.occupancy.is_some(), "少量增量编辑不得丢弃占用索引");
    assert_eq!(next.occupancy_extra, vec![7]);
    let mut out = Vec::new();
    assert!(next.occupancy_candidates(8000, 8010, &mut out).is_some());
    assert!(out.contains(&7), "增量插入的轨必须出现在候选列表");
}

/// 音符越过 total_ticks 覆盖的桶容量时整体放弃占用索引（并行/串行一致），
/// 渲染退回全轨扫描而不是漏画。
#[test]
fn occupancy_is_skipped_when_note_exceeds_covered_ticks() {
    let mut document = MidiDocument::empty_with_tracks(4, 480);
    document.insert_note(3, NoteEvent::new(7_000, 7_100, 60, 100, 0));
    document.total_ticks = 4_000;
    let parallel = TrackIndex::build(&document);
    let sequential = super::finalize_index(super::build_sequential(&document));
    assert!(
        parallel.occupancy.is_none(),
        "越界音符必须使占用索引整体放弃"
    );
    assert_eq!(parallel.occupancy, sequential.occupancy);
    let mut out = Vec::new();
    assert!(
        parallel.occupancy_candidates(0, 8_000, &mut out).is_none(),
        "占用索引放弃后必须返回 None 回退全轨扫描"
    );
}

/// 稀疏大跳小节下并行与单线程仍须逐字一致（尾部零桶长度已对齐）。
#[test]
fn parallel_build_matches_sequential_with_sparse_measures() {
    let mut document = MidiDocument::empty_with_tracks(32, 480);
    document.insert_note(0, NoteEvent::new(0, 10, 60, 100, 0));
    document.insert_note(31, NoteEvent::new(200_000, 10, 61, 100, 0));
    document.insert_note(16, NoteEvent::new(50_000, 10, 62, 100, 0));
    let parallel = TrackIndex::build(&document);
    let sequential = super::finalize_index(super::build_sequential(&document));
    assert_eq!(parallel.measure_counts, sequential.measure_counts);
    assert_eq!(
        parallel.estimate_visible(0, 300_000),
        sequential.estimate_visible(0, 300_000)
    );
}

#[test]
fn build_aggregates_without_copying_notes() {
    let index = TrackIndex::build(&document());
    assert_eq!(index.max_len, vec![600, 100]);
    assert_eq!(index.long_note_count, 1);
    assert_eq!(index.long_notes(0).len(), 1);
    assert!(index.long_notes(0).iter().any(|note| note.key == 62));
    assert_eq!(index.measure_ticks, 1920);
    // 三个音符都落在第 0 小节。
    assert_eq!(index.measure_counts[0], 3);
    assert_eq!(index.densest_measure, 0);
    assert_eq!(index.densest_measure_notes, 3);
    assert_eq!(index.total_notes, 3);
    assert_eq!(index.track_note_counts, vec![2, 1]);
}

#[test]
fn estimate_visible_uses_measure_buckets() {
    let index = TrackIndex::build(&document());
    assert_eq!(index.estimate_visible(0, 1919), 3);
    assert_eq!(index.estimate_visible(1920, 10_000), 0);
    assert_eq!(index.estimate_visible(200, 100), 0);
}

#[test]
fn measure_counts_are_capped_for_extreme_ticks() {
    let mut document = MidiDocument::empty_with_tracks(1, 1);
    document.insert_note(0, NoteEvent::new(u32::MAX - 1, u32::MAX, 60, 100, 0));
    let index = TrackIndex::build(&document);
    assert!(index.measure_counts.len() <= MAX_MEASURE_BUCKETS);
    assert_eq!(index.total_notes, 1);
    // 正常 tick 仍可估算；超限 tick 返回 0 而不是巨量分配。
    assert_eq!(index.estimate_visible(u32::MAX - 1, u32::MAX), 0);
}

#[test]
fn active_keys_excludes_current_and_muted_tracks() {
    let index = TrackIndex::build(&document());
    let onion_only = index.active_keys(0, 1000, 1, &[]);
    assert_ne!(onion_only & (1u128 << 60), 0);
    assert_ne!(onion_only & (1u128 << 62), 0);
    assert_eq!(onion_only & (1u128 << 64), 0, "当前轨不得计入覆盖目标");

    let muted_track = index.active_keys(0, 1000, usize::MAX, &[true, false]);
    assert_eq!(muted_track & (1u128 << 60), 0, "静音轨不得计入覆盖目标");
    assert_ne!(muted_track & (1u128 << 64), 0);
}

#[test]
fn inserted_note_extends_key_mask_removed_note_is_safe() {
    let index = TrackIndex::build(&document());
    let inserted = NoteEvent::new(0, 10, 100, 100, 0);
    let next = index.with_changes_fast(0, &[], &[inserted]);
    assert_ne!(
        next.active_keys(0, 1000, usize::MAX, &[]) & (1u128 << 100),
        0,
        "插入必须扩展 key 掩码"
    );
    let removed = next.with_changes_fast(0, &[inserted], &[]);
    assert_ne!(
        removed.active_keys(0, 1000, usize::MAX, &[]) & (1u128 << 100),
        0,
        "删除保留陈旧位只会让目标偏大，不得提前跳过新像素"
    );
}
