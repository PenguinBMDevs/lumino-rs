//! 密度/覆盖布局扩容：编辑把音符写到既有右界之外时，只追加空 bin，
//! 保留既有计数与覆盖单元，不再整份重扫文档。
//!
//! 内存上限内直接追加空 bin；超过上限时把基础层 2:1 降采样（丢弃最细层、
//! 补一个更粗的顶层），再继续扩容——不重扫文档、不整建。

use super::coverage::{CoverageCell, CoverageCellOps};
use super::{DensityLevel, DensityPyramid, LEVELS as COVERAGE_LEVELS, MAX_BASE_BINS};

/// 保证 `[start, end)` 落在布局内；必要时降采样 + 追加空 bin。
///
/// 返回 `false` 表示已经无法再降采样（极端总 tick），调用方必须整建。
pub(super) fn ensure_layout(pyramid: &mut DensityPyramid, start_tick: u32, end_tick: u32) -> bool {
    crate::profiling::tracy_span!("cpu_onion.density.ensure_layout");
    let keys = pyramid.key_count.max(1) as usize;
    loop {
        let Some(first) = pyramid.levels.first() else {
            return false;
        };
        let needed_counts =
            (end_tick.max(start_tick) as usize / first.bin_ticks.max(1) as usize).saturating_add(1);
        let coverage_bin = pyramid
            .coverage
            .first()
            .map_or(first.bin_ticks, |level| level.bin_ticks.max(1));
        let needed_coverage =
            (end_tick.max(start_tick) as usize / coverage_bin as usize).saturating_add(1);
        let over_counts = needed_counts > MAX_BASE_BINS;
        let over_coverage = needed_coverage > CoverageCell::MAX_CELLS / keys.max(1);
        if !over_counts && !over_coverage {
            break;
        }
        if !coarsen(pyramid) {
            return false;
        }
    }

    // 计数层：行优先，追加空行即可保持既有 2:1 合并关系。
    for level in &mut pyramid.levels {
        let needed = (end_tick as usize / level.bin_ticks.max(1) as usize).saturating_add(1);
        if needed > level.bins {
            level.cells.resize(needed.saturating_mul(keys), 0);
            level.bins = needed;
        }
    }

    grow_coverage(pyramid, end_tick, keys);
    pyramid.total_ticks = pyramid.total_ticks.max(end_tick);
    true
}

/// 丢弃最细层，把上一层当新基础层，并补一个更粗的顶层。
/// 把密度/覆盖的 key 维度从当前值扩到 `new_key_count`。
///
/// 只搬移旧列 + 扫描含高 key 的轨，不重扫全文档、不重建金字塔。
pub(super) fn grow_keys(
    pyramid: &mut DensityPyramid,
    document: &lumino_midi_model::MidiDocument,
    index: &crate::index::TrackIndex,
    new_key_count: u16,
) -> bool {
    crate::profiling::tracy_span!("cpu_onion.density.grow_keys");
    let old_keys = pyramid.key_count.max(1) as usize;
    let new_keys = new_key_count.max(1) as usize;
    if new_keys <= old_keys {
        return true;
    }
    if pyramid.levels.is_empty() {
        return false;
    }
    // 扩 key 会放大覆盖层；先降采样，保持内存上限。
    while pyramid
        .coverage
        .first()
        .is_some_and(|base| base.bins.saturating_mul(new_keys) > CoverageCell::MAX_CELLS)
    {
        if !coarsen(pyramid) {
            return false;
        }
    }
    regrow_count_columns(pyramid, document, index, old_keys, new_keys);
    regrow_coverage_columns(pyramid, document, index, old_keys, new_keys);
    finalize_keys(pyramid, new_key_count);
    true
}

/// 计数层扩列：搬移旧列、补扫高 key 轨，再按 2:1 重算新增列的上层计数。
fn regrow_count_columns(
    pyramid: &mut DensityPyramid,
    document: &lumino_midi_model::MidiDocument,
    index: &crate::index::TrackIndex,
    old_keys: usize,
    new_keys: usize,
) {
    for level in &mut pyramid.levels {
        let mut cells = vec![0u16; level.bins.saturating_mul(new_keys)];
        for bin in 0..level.bins {
            let source = bin.saturating_mul(old_keys);
            let destination = bin.saturating_mul(new_keys);
            let Some(source) = level.cells.get(source..source.saturating_add(old_keys)) else {
                continue;
            };
            let Some(target) = cells.get_mut(destination..destination.saturating_add(old_keys))
            else {
                continue;
            };
            target.copy_from_slice(source);
        }
        level.cells = cells;
    }

    for track in 0..document.track_count() {
        if usize::from(index.track_max_key(track)) < old_keys {
            continue;
        }
        for note in document.track_notes(track).iter() {
            if usize::from(note.key) < old_keys {
                continue;
            }
            for level in &mut pyramid.levels {
                let bin = (note.start_tick / level.bin_ticks.max(1)) as usize;
                if let Some(cell) = level.cells.get_mut(
                    bin.saturating_mul(new_keys)
                        .saturating_add(usize::from(note.key)),
                ) {
                    *cell = cell.saturating_add(1);
                }
            }
        }
    }

    for level in 1..pyramid.levels.len() {
        let (before, after) = pyramid.levels.split_at_mut(level);
        let previous = &before[level - 1];
        let current = &mut after[0];
        for bin in 0..current.bins {
            for key in old_keys..new_keys {
                let a = previous
                    .cells
                    .get(bin * 2 * new_keys + key)
                    .copied()
                    .unwrap_or(0);
                let b = previous
                    .cells
                    .get((bin * 2 + 1) * new_keys + key)
                    .copied()
                    .unwrap_or(0);
                if let Some(cell) = current
                    .cells
                    .get_mut(bin.saturating_mul(new_keys).saturating_add(key))
                {
                    *cell = a.saturating_add(b);
                }
            }
        }
    }
}

/// 覆盖层扩列：搬移旧列、补扫高 key 轨，再按 2:1 重算新增列的上层单元。
fn regrow_coverage_columns(
    pyramid: &mut DensityPyramid,
    document: &lumino_midi_model::MidiDocument,
    index: &crate::index::TrackIndex,
    old_keys: usize,
    new_keys: usize,
) {
    let base_bin = pyramid
        .levels
        .first()
        .map_or(1, |level| level.bin_ticks.max(1));
    if !pyramid.coverage.is_empty() {
        for level in 0..pyramid.coverage.len() {
            let current = &mut pyramid.coverage[level];
            let mut cells = vec![CoverageCell::EMPTY; current.bins.saturating_mul(new_keys)];
            for bin in 0..current.bins {
                let source = bin.saturating_mul(old_keys);
                let destination = bin.saturating_mul(new_keys);
                let Some(source) = current.cells.get(source..source.saturating_add(old_keys))
                else {
                    continue;
                };
                let Some(target) = cells.get_mut(destination..destination.saturating_add(old_keys))
                else {
                    continue;
                };
                target.copy_from_slice(source);
            }
            current.cells = cells;
        }

        for track in 0..document.track_count() {
            if usize::from(index.track_max_key(track)) < old_keys {
                continue;
            }
            let Ok(track_id) = u16::try_from(track) else {
                continue;
            };
            let notes = document.track_notes(track);
            let first = &mut pyramid.coverage[0];
            for note in notes.iter() {
                if usize::from(note.key) < old_keys {
                    continue;
                }
                let first_bin = (note.start_tick / base_bin) as usize;
                let last_bin = (note.end_tick.saturating_sub(1) / base_bin) as usize;
                for bin in first_bin..=last_bin.min(first.bins.saturating_sub(1)) {
                    if let Some(cell) = first.cells.get_mut(
                        bin.saturating_mul(new_keys)
                            .saturating_add(usize::from(note.key)),
                    ) {
                        cell.add_note(track_id, note.start_tick);
                    }
                }
            }
        }

        for level in 1..pyramid.coverage.len() {
            let (before, after) = pyramid.coverage.split_at_mut(level);
            let previous = &before[level - 1];
            let current = &mut after[0];
            for bin in 0..current.bins {
                for key in old_keys..new_keys {
                    let cell = previous.get(bin * 2, key, new_keys).merge(previous.get(
                        bin * 2 + 1,
                        key,
                        new_keys,
                    ));
                    if let Some(slot) = current
                        .cells
                        .get_mut(bin.saturating_mul(new_keys).saturating_add(key))
                    {
                        *slot = cell;
                    }
                }
            }
        }
    }
}

/// 收尾：写入新 key 数，并按新列宽重算各层最大计数。
fn finalize_keys(pyramid: &mut DensityPyramid, new_key_count: u16) {
    pyramid.key_count = new_key_count.max(1);
    for (level, max) in pyramid.max_counts.iter_mut().enumerate() {
        if let Some(level) = pyramid.levels.get(level) {
            *max = level.cells.iter().copied().max().unwrap_or(1).max(1);
        }
    }
}

fn coarsen(pyramid: &mut DensityPyramid) -> bool {
    if pyramid.levels.len() < 2 || pyramid.coverage.len() < 2 {
        return false;
    }
    pyramid.levels.remove(0);
    let Some(last) = pyramid.levels.last() else {
        return false;
    };
    let bins = last.bins.div_ceil(2).max(1);
    let bin_ticks = last.bin_ticks.saturating_mul(2);
    let keys = pyramid.key_count.max(1) as usize;
    let mut cells = vec![0u16; bins.saturating_mul(keys)];
    for bin in 0..bins {
        for key in 0..keys {
            let a = last.cells.get(bin * 2 * keys + key).copied().unwrap_or(0);
            let b = last
                .cells
                .get((bin * 2 + 1) * keys + key)
                .copied()
                .unwrap_or(0);
            if let Some(cell) = cells.get_mut(bin.saturating_mul(keys).saturating_add(key)) {
                *cell = a.saturating_add(b);
            }
        }
    }
    pyramid.levels.push(DensityLevel {
        bin_ticks,
        bins,
        cells,
    });
    for (index, level) in pyramid.levels.iter().enumerate() {
        if let Some(max) = pyramid.max_counts.get_mut(index) {
            *max = level.cells.iter().copied().max().unwrap_or(1).max(1);
        }
    }

    pyramid.coverage.remove(0);
    let Some(last) = pyramid.coverage.last() else {
        return false;
    };
    let bins = last.bins.div_ceil(2).max(1);
    let bin_ticks = last.bin_ticks.saturating_mul(2);
    let mut cells = vec![CoverageCell::EMPTY; bins.saturating_mul(keys)];
    for bin in 0..bins {
        for key in 0..keys {
            let cell = last
                .get(bin * 2, key, keys)
                .merge(last.get(bin * 2 + 1, key, keys));
            if let Some(slot) = cells.get_mut(bin.saturating_mul(keys).saturating_add(key)) {
                *slot = cell;
            }
        }
    }
    pyramid.coverage.push(super::coverage::CoverageLevel {
        bin_ticks,
        bins,
        cells,
    });
    true
}

/// 覆盖层追加空 bin；上层 bin 数按 2:1 同步增长，局部重建会补齐新单元。
fn grow_coverage(pyramid: &mut DensityPyramid, end_tick: u32, keys: usize) {
    let Some(base) = pyramid.coverage.first() else {
        return;
    };
    let coverage_bins = (end_tick as usize / base.bin_ticks.max(1) as usize).saturating_add(1);
    let needed_base_bins = coverage_bins.max(base.bins);
    for level in 0..pyramid.coverage.len().min(COVERAGE_LEVELS) {
        let needed = if level == 0 {
            needed_base_bins
        } else {
            needed_base_bins.div_ceil(1usize << level)
        };
        let current = &mut pyramid.coverage[level];
        if needed > current.bins {
            current
                .cells
                .resize(needed.saturating_mul(keys), CoverageCell::EMPTY);
            current.bins = needed;
        }
    }
}
