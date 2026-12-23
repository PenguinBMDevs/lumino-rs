//! CPU 洋葱皮总览密度缓存（极限缩放 LOD 的数据侧）。
//!
//! 与文档快照/索引同生命周期：
//! - 索引整建（加载 / 批量编辑 / 结构变化）→ 丢弃，下次进入总览时重建；
//! - 单笔原子变更 → 若缓存正好对应「上一代文档」则原地 ±1（O(变更数)），
//!   覆盖层只标记受影响 tick 区间，下一次 ensure 局部重建；
//! - 直接 `track_notes_mut` 编辑没有原子变更 → 渲染层用索引提示与上一帧快照
//!   差分后合成变更（O(提示数)），再走同一条增量路径；只有提示溢出才整建。
//!
//! 统计覆盖**全部音轨**，切轨 / 静音不需要重建；彩色覆盖光栅在渲染时按单元
//! 内 PFA 优先级最高的两条不同轨道候选过滤当前轨/静音轨。单笔编辑只标记受影响 tick 区间，下一次
//! 使用前做**局部重建**（只扫该区间的音符），不再整建 310M 音符。

use lumino_cpu_onion::{DensityPyramid, TrackIndex};
use lumino_editor_state::CpuOnionChange;
use lumino_midi_model::MidiDocument;

/// 密度金字塔缓存。
#[derive(Debug, Default)]
pub(crate) struct DensityCache {
    /// 当前金字塔（`None` = 未构建 / 已整建失效）。
    pyramid: Option<DensityPyramid>,
    /// 金字塔对应的文档代次。
    built_gen: Option<u64>,
    /// 金字塔实际覆盖的 key 数（256-key 切换只扩列，不重建）。
    built_keys: u16,
    /// 尚未重建的脏 tick 区间（历史回放/大变更），下次 ensure 局部重建。
    pending_ranges: Vec<(u32, u32)>,
    /// 测试诊断：按区间重建的次数（用于断言没有退回整建）。
    #[cfg(test)]
    pub(crate) range_rebuilds: u32,
    /// 测试诊断：整建次数（256-key 切换不得增加）。
    #[cfg(test)]
    pub(crate) full_builds: u32,
}

impl DensityCache {
    /// 安装后台线程构建好的密度金字塔（P3 首帧异步构建用）。
    pub(crate) fn install(&mut self, track_gen: u64, key_count: u16, pyramid: DensityPyramid) {
        crate::profiling::tracy_span!("ui.cpu_onion.density.install");
        self.pyramid = Some(pyramid);
        self.built_gen = Some(track_gen);
        self.built_keys = key_count;
        self.pending_ranges.clear();
    }

    /// 测试诊断：当前是否持有密度金字塔。
    #[cfg(test)]
    pub(crate) fn has_pyramid(&self) -> bool {
        self.pyramid.is_some()
    }

    /// 索引整建时丢弃（数 MiB～数十 MiB，不能长期留着过期数据）。
    pub(crate) fn reset(&mut self) {
        crate::profiling::tracy_span!("ui.cpu_onion.density.reset");
        self.pyramid = None;
        self.built_gen = None;
        self.built_keys = 0;
        self.pending_ranges.clear();
    }

    /// 记录脏 tick 区间；下次 [`Self::ensure`] 只重建这些区间。
    pub(crate) fn apply_ranges(
        &mut self,
        old_gen: Option<u64>,
        new_gen: u64,
        ranges: &[(u32, u32)],
    ) {
        crate::profiling::tracy_span!("ui.cpu_onion.density.apply_ranges");
        if ranges.is_empty() || self.built_gen != old_gen || self.pyramid.is_none() {
            return;
        }
        for &(lo, hi) in ranges {
            if hi > lo {
                self.pending_ranges.push((lo, hi));
            }
        }
        if !self.pending_ranges.is_empty() {
            self.built_gen = Some(new_gen);
        }
    }

    /// 按原子变更增量维护（仅当缓存正好对应 `old_gen` 时）。
    pub(crate) fn apply_changes(
        &mut self,
        old_gen: Option<u64>,
        new_gen: u64,
        changes: &[CpuOnionChange],
    ) {
        crate::profiling::tracy_span!("ui.cpu_onion.density.apply_changes");
        let Some(built_gen) = self.built_gen else {
            return;
        };
        if Some(built_gen) != old_gen || changes.is_empty() {
            return;
        }
        // 当前金字塔不覆盖高 key 时，直接丢弃；下次 ensure 按视口 key 数重建。
        if changes.iter().any(|change| {
            change
                .new
                .is_some_and(|note| u16::from(note.key) >= self.built_keys)
        }) {
            self.reset();
            return;
        }
        let Some(pyramid) = self.pyramid.as_mut() else {
            return;
        };
        let mut valid = true;
        for change in changes {
            if let Some(old) = change.old
                && u16::from(old.key) < self.built_keys
            {
                valid &=
                    pyramid.apply_note_range(old.start_tick, old.end_tick, u16::from(old.key), -1);
            }
            if let Some(new) = change.new {
                valid &=
                    pyramid.apply_note_range(new.start_tick, new.end_tick, u16::from(new.key), 1);
            }
        }
        if valid {
            self.built_gen = Some(new_gen);
        } else {
            // 超过安全内存上限（极远越界）：丢弃缓存，下次进入总览时整建。
            self.reset();
        }
    }

    /// 取得与 `gen` / `key_count` 匹配的金字塔；不匹配则整建一次。
    pub(crate) fn ensure(
        &mut self,
        new_gen: u64,
        document: &MidiDocument,
        index: &TrackIndex,
        key_count: u16,
        workers: usize,
    ) -> Option<&DensityPyramid> {
        crate::profiling::tracy_span!("ui.cpu_onion.density.ensure");
        let coverage_stale = self
            .pyramid
            .as_ref()
            .is_some_and(|pyramid| !pyramid.coverage_valid());
        let mut shape_changed = self.pyramid.is_none() || self.built_gen != Some(new_gen);
        crate::profiling::tracy_plot!(
            "ui.cpu_onion.density.shape_changed",
            if shape_changed { 1.0 } else { 0.0 }
        );
        crate::profiling::tracy_plot!(
            "ui.cpu_onion.density.coverage_stale",
            if coverage_stale { 1.0 } else { 0.0 }
        );
        if !shape_changed && key_count > self.built_keys && index.max_key() >= self.built_keys {
            let grown = crate::profiling::tracy_zone!("ui.cpu_onion.density.grow_keys", {
                self.pyramid
                    .as_mut()
                    .is_some_and(|pyramid| pyramid.grow_keys(document, index, key_count))
            });
            if grown {
                self.built_keys = key_count;
            } else {
                shape_changed = true;
            }
        }
        if shape_changed {
            #[cfg(test)]
            {
                self.full_builds = self.full_builds.saturating_add(1);
            }
            let started = std::time::Instant::now();
            self.pyramid = Some(crate::profiling::tracy_zone!(
                "ui.cpu_onion.density.full_build",
                { DensityPyramid::build_with_index(document, index, workers, key_count) }
            ));
            self.built_gen = Some(new_gen);
            self.built_keys = key_count;
            self.pending_ranges.clear();
            tracing::debug!(
                doc_gen = new_gen,
                key_count,
                ms = started.elapsed().as_millis(),
                "[cpu-onion] 构建总览密度金字塔"
            );
        } else if !self.pending_ranges.is_empty() {
            #[cfg(test)]
            {
                self.range_rebuilds = self.range_rebuilds.saturating_add(1);
            }
            let started = std::time::Instant::now();
            let ranges = std::mem::take(&mut self.pending_ranges);
            let rebuilt = crate::profiling::tracy_zone!("ui.cpu_onion.density.rebuild_ranges", {
                self.pyramid
                    .as_mut()
                    .is_some_and(|pyramid| pyramid.rebuild_dirty_ranges(document, index, &ranges))
            });
            if !rebuilt {
                self.pyramid = Some(crate::profiling::tracy_zone!(
                    "ui.cpu_onion.density.full_build",
                    { DensityPyramid::build_with_index(document, index, workers, key_count) }
                ));
            }
            self.built_gen = Some(new_gen);
            tracing::debug!(
                doc_gen = new_gen,
                ranges = ranges.len(),
                dirty = rebuilt,
                ms = started.elapsed().as_millis(),
                "[cpu-onion] 按脏区间重建密度"
            );
        } else if coverage_stale {
            let started = std::time::Instant::now();
            let dirty_rebuilt =
                crate::profiling::tracy_zone!("ui.cpu_onion.density.rebuild_coverage", {
                    self.pyramid
                        .as_mut()
                        .is_some_and(|pyramid| pyramid.rebuild_dirty_coverage(document, index))
                });
            if !dirty_rebuilt {
                self.pyramid = Some(crate::profiling::tracy_zone!(
                    "ui.cpu_onion.density.full_build",
                    { DensityPyramid::build_with_index(document, index, workers, key_count) }
                ));
            }
            self.built_gen = Some(new_gen);
            tracing::debug!(
                doc_gen = new_gen,
                key_count,
                dirty = dirty_rebuilt,
                ms = started.elapsed().as_millis(),
                "[cpu-onion] 局部重建覆盖金字塔"
            );
        }
        if let Some(pyramid) = self.pyramid.as_ref() {
            crate::profiling::tracy_plot!(
                "ui.cpu_onion.density.memory_bytes",
                pyramid.memory_bytes()
            );
        }
        self.pyramid.as_ref()
    }
}

#[cfg(test)]
#[path = "density_cache/tests.rs"]
mod tests;
