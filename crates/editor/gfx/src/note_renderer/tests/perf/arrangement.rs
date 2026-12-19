//! 走带 cull 区间裁剪 GPU 基准（2026-12-19）。
//!
//! 走带复用钢琴卷帘常驻 GPU 音符缓冲，但渲染参数按泳道（300 轨）组织：
//! - 全景档：x 全曲可见，竖向默认缩放（lane 54px / 视口 1080 → 可见约 21/300 泳道）；
//! - 放大档：x 可见约 2% tick，仍 21/300 泳道。
//!
//! 对比 `set_cull_ranges(None)`（旧全量扫描）与候选区间裁剪的整帧耗时
//! （prepare + cull compute + draw，`median_time` 计时 submit+poll）。
//! 构建 `--features tracy` 后在 Tracy 中可见 `gfx.arrangement.*` zone 与
//! `gfx.arrangement.cull_scan_instances` / `cull_range_slots` 曲线。
//!
//! 运行：
//! ```text
//! cargo nextest run -p lumino-gfx --lib bench_arrangement_cull_range \
//!   --run-ignored only --no-capture --test-threads=1
//! LUMINO_PERF_NOTES=2000000,8000000,16000000 ITERS=7 ...
//! ```

use super::helpers::*;
use super::measure::*;
use super::*;

use crate::{
    ARRANGEMENT_NOTE_HEIGHT, ArrangementLodPlan, ArrangementNoteUniform, ArrangementRenderer,
    ArrangementUniform, CullRange, NoteInstance,
};

/// 走带基准轨道数（与 4444W / 300 轨评估口径一致的轨道量）
const ARR_TRACKS: usize = 300;
/// 竖向默认缩放：48px × 1.125 = 54px，视口 1080px 约露出 21 条泳道（含 2px 音符溢出）
const ARR_LANE_HEIGHT: f32 = 54.0;
/// 可见泳道数（0..=20，21 轨；与 shader 边界条件保守对齐）
const ARR_VISIBLE_LANES: usize = 21;
/// 放大档可见 tick 比例（2%）
const ARR_ZOOM_TICK_FRACTION: f64 = 0.02;

/// 合成 300 轨走带场景：每轨内按 tick 单调排列（cull 计划要求有序），
/// 返回 `(实例, lane_index, 每轨实例数基准)`。
fn synth_arrangement_notes(count: usize) -> (Vec<NoteInstance>, Vec<f32>) {
    let mut notes = Vec::with_capacity(count);
    let per_track = count / ARR_TRACKS;
    let remainder = count % ARR_TRACKS;
    for track in 0..ARR_TRACKS {
        let n = per_track + usize::from(track < remainder);
        let track_enc = (track as u32 + 1) << 16;
        for i in 0..n {
            let tick = if n <= 1 {
                0.0
            } else {
                i as f32 * TOTAL_TICKS / n as f32
            };
            let key = 21 + ((track * 7 + i * 13) % 88) as u8;
            notes.push(NoteInstance::new(
                tick,
                key,
                NOTE_LEN,
                [0.2, 0.55, 1.0, 1.0],
                track_enc | 1,
            ));
        }
    }
    let lane_index: Vec<f32> = (0..ARR_TRACKS).map(|t| t as f32).collect();
    (notes, lane_index)
}

/// 构造候选区间：前 `ARR_VISIBLE_LANES` 条泳道对应的文档轨各取前
/// `tick_fraction` 比例音符（覆盖视口 tick 窗口）；返回全局实例区间列表。
fn visible_track_ranges(count: usize, tick_fraction: f64) -> Vec<CullRange> {
    let per_track = count / ARR_TRACKS;
    let remainder = count % ARR_TRACKS;
    let mut ranges = Vec::with_capacity(ARR_VISIBLE_LANES);
    let mut offset = 0usize;
    for track in 0..ARR_VISIBLE_LANES {
        let n = per_track + usize::from(track < remainder);
        if n > 0 {
            let take = ((n as f64 * tick_fraction).ceil() as usize).clamp(1, n);
            ranges.push(CullRange {
                start: offset as u32,
                end: (offset + take) as u32,
            });
        }
        offset += n;
    }
    ranges
}

fn arrangement_note_uniform(zoom_x: f32) -> ArrangementNoteUniform {
    ArrangementNoteUniform {
        scroll: [0.0, 0.0],
        zoom: [zoom_x, 1.0],
        viewport_size: [BENCH_W as f32, BENCH_H as f32],
        canvas_offset: [0.0, 0.0],
        lane_height: ARR_LANE_HEIGHT,
        note_height: ARRANGEMENT_NOTE_HEIGHT,
        _pad: [0.0, 0.0],
    }
}

/// 走带基准单场景上下文：固定源缓冲、目标纹理与渲染器，按区间计划切换测量。
struct ArrangementBench<'a> {
    gpu: &'a BenchGpu,
    source: &'a wgpu::Buffer,
    instance_count: usize,
    lane_index: &'a [f32],
    note_uniform: ArrangementNoteUniform,
    targets: BenchTargets,
    renderer: ArrangementRenderer,
    iters: usize,
}

impl ArrangementBench<'_> {
    /// 单次 `median_time` 测量；`with_draw = false` 只测 prepare + 音符准备 pass，
    /// `true` 测 prepare + 音符准备 pass + render pass（真实帧形状）。
    fn measure(&mut self, ranges: Option<Vec<CullRange>>, with_draw: bool) -> f64 {
        self.measure_with_lod(ranges, None, with_draw)
    }

    fn measure_lod(
        &mut self,
        ranges: Option<Vec<CullRange>>,
        lod: Option<ArrangementLodPlan>,
        with_draw: bool,
    ) -> f64 {
        self.measure_with_lod(ranges, lod, with_draw)
    }

    fn measure_with_lod(
        &mut self,
        ranges: Option<Vec<CullRange>>,
        lod: Option<ArrangementLodPlan>,
        with_draw: bool,
    ) -> f64 {
        let device = self.gpu.device.clone();
        let queue = self.gpu.queue.clone();
        let iters = self.iters;
        self.renderer.set_cull_ranges(ranges);
        self.renderer.set_lod_plan(lod);
        ms(median_time(&device, &queue, iters, |enc| {
            self.renderer.prepare(
                &device,
                &queue,
                ArrangementUniform::default(),
                &[],
                0,
                self.source,
                self.instance_count as u32,
                self.note_uniform,
                self.lane_index,
            );
            self.renderer.run_note_pass(enc);
            if with_draw {
                let mut pass = self.targets.begin_pass(enc, "arrangement_perf_draw");
                self.renderer.draw(&mut pass);
            }
        }))
    }
}

/// 单场景 A/B 测量结果（ms）：full/range × cull-only/整帧。
#[derive(Clone, Copy)]
struct ArrangementPair {
    full_cull: f64,
    range_cull: f64,
    full_total: f64,
    range_total: f64,
}

/// 双向轮转（正序/逆序各测一轮取最小值）消除顺序偏置（PREF-005 教训）。
fn measure_pair(
    gpu: &BenchGpu,
    notes: &[NoteInstance],
    lane_index: &[f32],
    note_uniform: ArrangementNoteUniform,
    ranges: Vec<CullRange>,
    iters: usize,
) -> ArrangementPair {
    let source = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("arrangement_perf_source"),
        size: std::mem::size_of_val(notes) as u64,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    gpu.queue
        .write_buffer(&source, 0, bytemuck::cast_slice(notes));
    let mut bench = ArrangementBench {
        gpu,
        source: &source,
        instance_count: notes.len(),
        lane_index,
        note_uniform,
        targets: BenchTargets::new(gpu, "arrangement_perf_color", "arrangement_perf_depth"),
        renderer: ArrangementRenderer::new(&gpu.device, gpu.format),
        iters,
    };

    let mut best = [f64::INFINITY; 4];
    for reversed in [false, true] {
        let order: [usize; 4] = if reversed { [3, 2, 1, 0] } else { [0, 1, 2, 3] };
        for metric in order {
            let value = match metric {
                0 => bench.measure(None, false),
                1 => bench.measure(Some(ranges.clone()), false),
                2 => bench.measure(None, true),
                _ => bench.measure(Some(ranges.clone()), true),
            };
            best[metric] = best[metric].min(value);
        }
    }
    ArrangementPair {
        full_cull: best[0],
        range_cull: best[1],
        full_total: best[2],
        range_total: best[3],
    }
}

/// 偏斜负载：全部音符集中在 `ARR_VISIBLE_LANES` 条可见泳道（黑乐谱重轨形态）。
fn synth_arrangement_notes_skewed(count: usize) -> (Vec<NoteInstance>, Vec<f32>) {
    let tracks = ARR_VISIBLE_LANES;
    let mut notes = Vec::with_capacity(count);
    let per_track = count / tracks;
    let remainder = count % tracks;
    for track in 0..tracks {
        let n = per_track + usize::from(track < remainder);
        let track_enc = (track as u32 + 1) << 16;
        for i in 0..n {
            let tick = if n <= 1 {
                0.0
            } else {
                i as f32 * TOTAL_TICKS / n as f32
            };
            let key = 21 + ((track * 7 + i * 13) % 88) as u8;
            notes.push(NoteInstance::new(
                tick,
                key,
                NOTE_LEN,
                [0.2, 0.55, 1.0, 1.0],
                track_enc | 1,
            ));
        }
    }
    let lane_index: Vec<f32> = (0..tracks).map(|t| t as f32).collect();
    (notes, lane_index)
}

fn bench_lod_plan(columns: u32) -> ArrangementLodPlan {
    let packed = NoteInstance::new(0.0, 0, 1.0, [0.2, 0.55, 1.0, 1.0], 1).key_color >> 8;
    ArrangementLodPlan {
        first_lane: 0,
        lane_count: ARR_VISIBLE_LANES as u32,
        columns,
        cell_px: 1.0,
        lane_colors: vec![packed; ARR_VISIBLE_LANES],
    }
}

/// LOD A/B 测量：`(exact_total, lod_total, lod_agg_only)`（ms），双向轮转取最小。
fn measure_lod_pair(
    gpu: &BenchGpu,
    notes: &[NoteInstance],
    lane_index: &[f32],
    note_uniform: ArrangementNoteUniform,
    ranges: Vec<CullRange>,
    lod: ArrangementLodPlan,
    iters: usize,
) -> (f64, f64, f64) {
    let source = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("arrangement_lod_bench_source"),
        size: std::mem::size_of_val(notes) as u64,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    gpu.queue
        .write_buffer(&source, 0, bytemuck::cast_slice(notes));
    let mut bench = ArrangementBench {
        gpu,
        source: &source,
        instance_count: notes.len(),
        lane_index,
        note_uniform,
        targets: BenchTargets::new(
            gpu,
            "arrangement_lod_perf_color",
            "arrangement_lod_perf_depth",
        ),
        renderer: ArrangementRenderer::new(&gpu.device, gpu.format),
        iters,
    };
    let mut best = [f64::INFINITY; 3];
    for reversed in [false, true] {
        let order: [usize; 3] = if reversed { [2, 1, 0] } else { [0, 1, 2] };
        for metric in order {
            let value = match metric {
                0 => bench.measure(Some(ranges.clone()), true),
                1 => bench.measure_lod(Some(ranges.clone()), Some(lod.clone()), true),
                _ => bench.measure_lod(Some(ranges.clone()), Some(lod.clone()), false),
            };
            best[metric] = best[metric].min(value);
        }
    }
    (best[0], best[1], best[2])
}

fn print_lod_row(count: usize, scene: &str, exact: f64, lod: f64, agg: f64) {
    eprintln!(
        "{:>12} {:>12} {:>10.3} {:>10.3} {:>10.3} {:>7.2}x",
        count,
        scene,
        exact,
        lod,
        agg,
        exact / lod.max(f64::EPSILON)
    );
}

fn run_lod_bench(gpu: &BenchGpu, counts: &[usize], iters: usize) {
    eprintln!(
        "\n=== 走带 LOD 覆盖聚合 A/B · adapter={} · tracks={ARR_TRACKS} · 可见泳道={ARR_VISIBLE_LANES} · {iters} 轮中位数 ===",
        gpu.adapter_info
    );
    eprintln!(
        "{:>12} {:>12} {:>10} {:>10} {:>10} {:>8}",
        "notes", "scene", "exact_ms", "lod_ms", "agg_only", "ratio"
    );
    for &count in counts {
        let (notes, lane_index) = synth_arrangement_notes(count);
        let uniform = arrangement_note_uniform(BENCH_W as f32 / TOTAL_TICKS);
        let (e, l, a) = measure_lod_pair(
            gpu,
            &notes,
            &lane_index,
            uniform,
            visible_track_ranges(count, 1.0),
            bench_lod_plan(BENCH_W),
            iters,
        );
        print_lod_row(count, "overview", e, l, a);

        let zoomed_uniform = arrangement_note_uniform(
            BENCH_W as f32 / (TOTAL_TICKS * ARR_ZOOM_TICK_FRACTION as f32),
        );
        let (e, l, a) = measure_lod_pair(
            gpu,
            &notes,
            &lane_index,
            zoomed_uniform,
            visible_track_ranges(count, ARR_ZOOM_TICK_FRACTION),
            bench_lod_plan(BENCH_W),
            iters,
        );
        print_lod_row(count, "zoomed2%", e, l, a);

        let (skew_notes, skew_lane) = synth_arrangement_notes_skewed(count);
        let skew_ranges = vec![CullRange {
            start: 0,
            end: count as u32,
        }];
        let (e, l, a) = measure_lod_pair(
            gpu,
            &skew_notes,
            &skew_lane,
            uniform,
            skew_ranges,
            bench_lod_plan(BENCH_W),
            iters,
        );
        print_lod_row(count, "heavy-skew", e, l, a);
    }
}

/// 走带概览 LOD GPU 基准（exact vs cell-mask LOD）。
///
/// 场景：overview（21/300 可见泳道）、zoom2%（音符变宽，应保持精确路径）、
/// heavy-skew（全部音符落可见泳道，原子竞争最坏档）。
#[test]
#[ignore = "GPU 基准：需显式 --ignored 运行，见模块头注释"]
fn bench_arrangement_lod() {
    #[cfg(feature = "tracy")]
    let _tracy_client = tracy_client::Client::start();
    let gpu = BenchGpu::new();
    let counts = env_counts(&gpu);
    let iters = env_iters();
    assert!(!counts.is_empty(), "无可测档位（设备容量过小？）");
    run_lod_bench(&gpu, &counts, iters);
}

#[test]
#[ignore = "GPU 基准：需显式 --ignored 运行，见模块头注释"]
fn bench_arrangement_cull_range() {
    #[cfg(feature = "tracy")]
    let _tracy_client = tracy_client::Client::start();

    let gpu = BenchGpu::new();
    let counts = env_counts(&gpu);
    let iters = env_iters();
    assert!(!counts.is_empty(), "无可测档位（设备容量过小？）");

    eprintln!(
        "\n=== 走带 cull 区间裁剪 A/B · adapter={} · tracks={ARR_TRACKS} · 可见泳道={ARR_VISIBLE_LANES} · {iters} 轮中位数 ===",
        gpu.adapter_info
    );
    eprintln!(
        "{:>12} {:>8} {:>10} {:>10} {:>10} {:>10} {:>8}",
        "notes", "scene", "cull_full", "cull_rng", "total_full", "total_rng", "ratio"
    );

    for &count in &counts {
        let (notes, lane_index) = synth_arrangement_notes(count);
        for (scene, zoom_x, tick_fraction) in [
            ("overview", BENCH_W as f32 / TOTAL_TICKS, 1.0_f64),
            (
                "zoomed2%",
                BENCH_W as f32 / (TOTAL_TICKS * ARR_ZOOM_TICK_FRACTION as f32),
                ARR_ZOOM_TICK_FRACTION,
            ),
        ] {
            let ranges = visible_track_ranges(count, tick_fraction);
            let uniform = arrangement_note_uniform(zoom_x);
            let r = measure_pair(&gpu, &notes, &lane_index, uniform, ranges, iters);
            eprintln!(
                "{:>12} {:>8} {:>10.3} {:>10.3} {:>10.3} {:>10.3} {:>8.2}x",
                count,
                scene,
                r.full_cull,
                r.range_cull,
                r.full_total,
                r.range_total,
                r.full_total / r.range_total.max(f64::EPSILON)
            );
        }
    }
}
