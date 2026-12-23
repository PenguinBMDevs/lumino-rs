//! 区域重绘（Step 5a）：只重画 `[x, x+w) × [y, y+h)`，其余像素保持不动。
//!
//! # 为什么能保证「区域 = 整帧的裁剪」
//!
//! 光栅化对每个像素的判定只依赖 `(tick, key, 相机) → 屏幕坐标`，且**没有任何
//! 跨像素耦合**（无模糊、无背景、无渐变）。因此把相机滚动平移
//! `(rect.x, rect.y)`、宽高设成区域尺寸后：
//!
//! - 音符的局部坐标 = 全局坐标 − 区域左上角（纯整数平移）；
//! - band 局部 x 从 0 起，`draw_note` 的裁剪窗口变成 `[0, rect.width)`，
//!   纵向裁剪窗口变成 `[0, rect.height)`；
//! - `visible_key_range` / `tick_range_for_x` 对区域与整帧给出的判定对
//!   「与区域相交的音符」完全一致（ceil/floor 的内向取整在本区间内等价）。
//!
//! first-wins（owner 掩码）是逐 band 的：每个像素只属于一个 band，而 band 内
//! 的绘制顺序（PFA 优先级降序：start_tick → 轨下标 → 事件序，再 first-wins）
//! 在整帧与区域两种切分下完全相同，故「高优先级先占像素」结论也完全相同——
//! band 边界位置不影响结果。
//!
//! 长音符候选来自同一份 [`TrackIndex`]，窗口 lookback 来自同一函数，
//! 因此跨区域的长音符同样只画落在区域内的那段（由 `draw_note` 裁剪）。

use std::sync::Arc;

use lumino_midi_model::MidiDocument;

use super::CpuOnionRenderer;
use crate::{
    CpuOnionRect, band::BandStats, buffer::BandBuffer, camera::CanvasCamera, compose,
    frame::CpuFrame, index::TrackIndex, slot::put_buffer,
};

impl CpuOnionRenderer {
    /// 只重画 `rect` 覆盖的区域（先清区域，再重画所有与区域相交的洋葱音符）。
    ///
    /// 区域外的旧像素**原样保留**；区域内的像素与「同参数 `render_full` 后取同
    /// 一块区域」逐像素一致（见 `tests/region_render.rs`）。
    ///
    /// 总览 LOD 下**不得**调用本入口：密度按屏幕列重采样，单音符脏区覆盖不了
    /// 受影响的整列（且颜色归一化会随整帧变化）；调用方必须改走整帧
    /// [`super::CpuOnionRenderer::render_full_with_density`]。
    ///
    /// 越界部分被裁剪；完全越界或帧尺寸为 0 时不做任何改动。
    pub fn render_region(
        &mut self,
        document: Arc<MidiDocument>,
        index: Arc<TrackIndex>,
        camera: &CanvasCamera,
        current_track: usize,
        muted: &[bool],
        rect: CpuOnionRect,
    ) -> &CpuFrame {
        crate::profiling::tracy_span!("cpu_onion.render_region");
        crate::profiling::tracy_plot!("cpu_onion.region.x", rect.x);
        crate::profiling::tracy_plot!("cpu_onion.region.y", rect.y);
        crate::profiling::tracy_plot!("cpu_onion.region.width", rect.width);
        crate::profiling::tracy_plot!("cpu_onion.region.height", rect.height);
        self.ensure_frame_size();
        self.ensure_output_current();
        self.visible_notes = 0;
        let width = self.width;
        let height = self.height;
        if width == 0 || height == 0 {
            return &self.output;
        }
        let Some(rect) = rect.clamp_to(width, height) else {
            return &self.output;
        };

        // 子相机：区域左上角平移到局部原点（`scroll + rect`）。
        let sub_camera = CanvasCamera {
            width: rect.width,
            height: rect.height,
            scroll_x: camera.scroll_x + rect.x as f32,
            scroll_y: camera.scroll_y + rect.y as f32,
            zoom_x: camera.zoom_x,
            zoom_y: camera.zoom_y,
            key_count: camera.key_count,
        };

        let local_width = rect.width as usize;
        let local_height = rect.height as usize;
        crate::profiling::tracy_zone!("cpu_onion.region.prepare_frame", {
            self.prepare_region_frame(local_width, local_height);
        });

        let (ranges, jobs) = crate::profiling::tracy_zone!("cpu_onion.region.build_jobs", {
            self.build_band_jobs(
                rect.width,
                &sub_camera,
                current_track,
                muted,
                &index,
                &document,
            )
        });
        let results = self.run_band_jobs(jobs);
        let visible = crate::profiling::tracy_zone!("cpu_onion.region.compose_bands", {
            self.compose_region_bands(results, &ranges, local_width, local_height)
        });

        crate::profiling::tracy_zone!("cpu_onion.region.blit", {
            compose::blit_region(
                &mut self.frame,
                width as usize,
                height as usize,
                rect.x,
                rect.y,
                local_width,
                local_height,
                &self.region_frame,
            );
        });
        compose::write_output_region(
            &self.frame,
            width as usize,
            height as usize,
            &mut self.output,
            rect.x,
            rect.x + rect.width,
            rect.y,
            rect.y + rect.height,
            self.simd,
        );
        self.visible_notes = visible;
        &self.output
    }

    /// 准备区域局部合成帧：局部尺寸变化时重建，每次重绘前清零。
    fn prepare_region_frame(&mut self, local_width: usize, local_height: usize) {
        let local_len = local_width.saturating_mul(local_height);
        if self.region_frame.len() != local_len {
            self.region_frame = vec![0; local_len];
        }
        // band 缓冲本身会先清空，这里再填 0 一次保证每个局部像素都被覆盖写入
        // （band 覆盖满局部宽度，任何残留都不可能存活，但显式清零更防未来改动）。
        self.region_frame.fill(0);
    }

    /// 把 band 结果合成进区域局部帧、回填缓冲；返回可见音符数。
    fn compose_region_bands(
        &mut self,
        results: Vec<(usize, BandBuffer, BandStats)>,
        ranges: &[(u32, u32)],
        local_width: usize,
        local_height: usize,
    ) -> u64 {
        let mut visible = 0u64;
        for (band_index, buffer, stats) in results {
            if let Some(&(x0, x1)) = ranges.get(band_index) {
                compose::compose_band(
                    &mut self.region_frame,
                    local_width,
                    local_height,
                    x0,
                    x1,
                    &buffer,
                );
            }
            visible = visible.saturating_add(stats.visible_notes);
            if let Some(slot) = self.slots.get(band_index) {
                put_buffer(slot, buffer);
            }
        }
        visible
    }
}

#[cfg(test)]
mod tests {
    use crate::CpuOnionRect;

    #[test]
    fn clamp_crops_out_of_bounds() {
        let rect = CpuOnionRect::new(10, 10, 100, 100);
        assert_eq!(rect.clamp_to(200, 200), Some(rect));
        assert_eq!(
            rect.clamp_to(50, 50),
            Some(CpuOnionRect::new(10, 10, 40, 40)),
            "越界部分必须裁剪，不能平移"
        );
        assert_eq!(rect.clamp_to(10, 10), None, "完全越界必须返回 None");
        assert_eq!(
            CpuOnionRect::new(0, 0, 0, 5).clamp_to(10, 10),
            None,
            "空矩形必须返回 None"
        );
    }

    #[test]
    fn union_covers_both_rects() {
        let a = CpuOnionRect::new(10, 20, 5, 5);
        let b = CpuOnionRect::new(16, 10, 4, 4);
        assert_eq!(a.union(b), CpuOnionRect::new(10, 10, 10, 15));
        let empty = CpuOnionRect::new(3, 3, 0, 0);
        assert_eq!(a.union(empty), a, "空矩形不得扩张并集");
        assert_eq!(empty.union(a), a);
    }

    #[test]
    fn area_and_empty_are_consistent() {
        assert_eq!(CpuOnionRect::new(0, 0, 3, 4).area(), 12);
        assert!(CpuOnionRect::new(0, 0, 0, 4).is_empty());
        assert!(CpuOnionRect::new(0, 0, 4, 0).is_empty());
        assert!(!CpuOnionRect::new(0, 0, 1, 1).is_empty());
    }
}
