use super::types::ArrangementCullDispatch;
use super::{
    ArrangementNoteInstance, ArrangementNoteUniform, ArrangementRenderer, ArrangementUniform,
    CULL_WORKGROUP_SIZE, MAX_CULL_RANGE_SLOTS, MAX_DISPATCH_X,
};
use crate::CullRange;
use crate::note_renderer::types::{CullUniform, DrawIndirectArgs};
use std::time::Instant;

/// cull 区间 uniform（与 `arrangement_cull.wgsl` 的 `CullRangeInfo` 同布局，16B）。
///
/// 每个候选区间一个槽位（动态 offset = `slot × slot_align`）：`start/len` 为
/// 全局实例子区间，`dispatch_cols` 为该区间 2D dispatch 的 x 宽度。
#[repr(C)]
#[derive(Copy, Clone, Debug, bytemuck::Pod, bytemuck::Zeroable)]
struct CullRangeUniform {
    start: u32,
    len: u32,
    dispatch_cols: u32,
    _padding: u32,
}

/// 相邻 cull 区间合并的间隙上限（实例数）。
///
/// 依据 RTX 2060 实测：一次额外区间 dispatch+动态 offset 约 20~25µs，
/// 而全量 cull 扫描约 0.083ns/实例 ⇒ 约 25 万实例的扫描代价与一次 dispatch
/// 同量级。合并间隙 ≤ 26 万实例的相邻区间可减少 dispatch 数，扫描量只增
/// 极小（合并后仍是可见性判定的超集，逐实例重新判定，画面零变化）。
const MAX_COALESCE_GAP: u32 = 262_144;

/// 规划本帧走带 cull 区间 dispatch（单 chunk，start/len 即全局实例区间）。
///
/// 语义与 `note_renderer::prepare::cull_dispatch::build_cull_dispatches` 的
/// 单 chunk 情形一致：
/// - `ranges == None`：旧全量扫描，一个 `[0, instance_count)` 区间；
/// - `ranges == Some(rs)`：逐区间 dispatch，空列表 = 本帧不扫描任何实例；
/// - 区间按 `[start, end)` 裁剪到 `instance_count`，空区间丢弃；
/// - 相邻区间间隙 ≤ `coalesce_gap` 时合并为一次 dispatch（扫描超集，正确性不变）；
/// - 有效区间数超过 `max_slots` 时整帧回退全量（保证正确性，不截断）。
pub(super) fn plan_cull_dispatches(
    out: &mut Vec<ArrangementCullDispatch>,
    ranges: Option<&[CullRange]>,
    instance_count: u32,
    max_slots: usize,
    coalesce_gap: u32,
) {
    out.clear();
    if instance_count == 0 {
        return;
    }
    let push_full = |out: &mut Vec<ArrangementCullDispatch>| {
        let workgroup_count = instance_count.div_ceil(CULL_WORKGROUP_SIZE);
        out.push(ArrangementCullDispatch {
            start: 0,
            len: instance_count,
            slot: 0,
            dispatch_cols: workgroup_count.min(MAX_DISPATCH_X),
        });
    };
    let Some(ranges) = ranges else {
        push_full(out);
        return;
    };
    let mut overflow = false;
    for range in ranges {
        let start = range.start.min(instance_count);
        let end = range.end.min(instance_count);
        if end <= start {
            continue;
        }
        if let Some(last) = out.last_mut() {
            let last_end = last.start.saturating_add(last.len);
            if start <= last_end.saturating_add(coalesce_gap) {
                let merged_end = end.max(last_end);
                let merged_len = merged_end - last.start;
                last.len = merged_len;
                last.dispatch_cols = merged_len.div_ceil(CULL_WORKGROUP_SIZE).min(MAX_DISPATCH_X);
                continue;
            }
        }
        if out.len() >= max_slots {
            overflow = true;
            break;
        }
        let len = end - start;
        let workgroup_count = len.div_ceil(CULL_WORKGROUP_SIZE);
        let slot = out.len();
        out.push(ArrangementCullDispatch {
            start,
            len,
            slot,
            dispatch_cols: workgroup_count.min(MAX_DISPATCH_X),
        });
    }
    if overflow {
        out.clear();
        push_full(out);
    }
}

/// 把本帧各 dispatch 的区间参数写入 range uniform 槽位（每槽位 `slot_align` 对齐）。
fn write_range_uniforms(
    queue: &wgpu::Queue,
    range_uniform_buffer: &wgpu::Buffer,
    slot_align: u64,
    dispatches: &[ArrangementCullDispatch],
) {
    for dispatch in dispatches {
        let uniform = CullRangeUniform {
            start: dispatch.start,
            len: dispatch.len,
            dispatch_cols: dispatch.dispatch_cols,
            _padding: 0,
        };
        queue.write_buffer(
            range_uniform_buffer,
            dispatch.slot as u64 * slot_align,
            bytemuck::cast_slice(&[uniform]),
        );
    }
}

impl ArrangementRenderer {
    /// 准备渲染数据
    ///
    /// 覆盖层（背景/lane/网格/框选/指示线）每帧重建并上传；
    /// 音符层**不再拥有第二份缓冲**——直接复用钢琴卷帘常驻 GPU 音符缓冲
    /// （`note_source`），仅上传走带专属的 uniform 与 `lane_index` 映射，
    /// 并用 `cull` 计算着色器在 GPU 上完成可视范围裁剪（消除此前每帧 ~67ms
    /// 的 CPU 逐音符重建）。绘制阶段由 `run_cull` + `draw` 配合 `draw_indirect`
    /// 一次性提交可见音符，CPU 零参与。
    #[allow(clippy::too_many_arguments)]
    pub fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        uniform: ArrangementUniform,
        overlay: &[ArrangementNoteInstance],
        overlay_back_len: usize,
        note_source: &wgpu::Buffer,
        note_instance_count: u32,
        note_uniform: ArrangementNoteUniform,
        lane_index: &[f32],
    ) {
        puffin::profile_scope!("arrangement::gpu_upload");
        crate::profiling::tracy_span!("gfx.arrangement.prepare");
        let t0 = Instant::now();

        // 覆盖层 uniform（滚动/缩放每帧变化）
        queue.write_buffer(
            self.uniform_buffer.inner(),
            0,
            bytemuck::cast_slice(&[uniform]),
        );

        // 覆盖层每帧重建并上传
        self.upload_overlay(device, queue, overlay, overlay_back_len, t0);

        // ── 音符层：复用常驻 GPU 缓冲，GPU 裁剪 + draw_indirect ──
        let note_t0 = Instant::now();

        self.bind_note_source(device, queue, note_source, note_instance_count, lane_index);
        self.upload_note_cull_inputs(device, queue, note_instance_count, note_uniform);
        // LOD 依赖上面的 note_source / lane_index / dispatches 已就绪，必须最后准备
        self.prepare_lod(device, queue);

        let upload_ms = note_t0.elapsed().as_secs_f64() * 1000.0;
        let cull_scan_instances: u64 = self.cull_dispatches.iter().map(|d| u64::from(d.len)).sum();
        crate::profiling::tracy_plot!(
            "gfx.arrangement.cull_range_slots",
            self.cull_dispatches.len() as f64
        );
        crate::profiling::tracy_plot!(
            "gfx.arrangement.cull_scan_instances",
            cull_scan_instances as f64
        );
        tracing::debug!(
            target: "perf::arrangement",
            visible_tracks = lane_index.len(),
            note_instance_count,
            cull_scan_instances,
            cull_dispatch_slots = self.cull_dispatches.len(),
            lod_active = self.lod.active,
            lod_cells = self.lod.active_cells,
            upload_ms,
            "gpu_upload_notes(reused_gpu_buffer)"
        );
    }

    /// 上传覆盖层实例并按需扩容
    ///
    /// `t0` 为本次 `prepare` 的起始时刻，用于统计覆盖层上传耗时。
    fn upload_overlay(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        overlay: &[ArrangementNoteInstance],
        overlay_back_len: usize,
        t0: Instant,
    ) {
        let overlay_count = overlay.len();
        if overlay_count > 0 {
            let cap_t0 = Instant::now();
            Self::ensure_capacity(
                &mut self.overlay_buffer,
                &mut self.overlay_capacity,
                device,
                overlay_count,
            );
            let grow_ms = cap_t0.elapsed().as_secs_f64() * 1000.0;
            queue.write_buffer(
                self.overlay_buffer.inner(),
                0,
                bytemuck::cast_slice(overlay),
            );
            let upload_ms = t0.elapsed().as_secs_f64() * 1000.0;
            let bytes = std::mem::size_of_val(overlay);
            tracing::debug!(
                target: "perf::arrangement",
                instances = overlay_count,
                bytes,
                grow_ms,
                upload_ms,
                "gpu_upload_overlay"
            );
        }
        self.overlay_count = overlay_count as u32;
        self.overlay_back_len = overlay_back_len as u32;
    }

    /// 保存共享音符缓冲引用，并上传 `lane_index` 泳道映射
    ///
    /// 泳道映射缓冲需在此处扩容并写入，重建 bind group 时才能引用到最新大小。
    fn bind_note_source(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        note_source: &wgpu::Buffer,
        note_instance_count: u32,
        lane_index: &[f32],
    ) {
        // 共享音符缓冲（GPU，按 NoteInstance 分段）；保存引用
        self.note_source = note_source.clone();
        self.note_instance_count = note_instance_count;

        // lane_index：文档音轨 → 泳道序号（随侧栏排序变化才刷新，通常逐帧重传开销极小）
        if !lane_index.is_empty() {
            Self::ensure_lane_capacity(
                &mut self.lane_index_buffer,
                &mut self.lane_index_capacity,
                device,
                lane_index.len(),
            );
            queue.write_buffer(
                self.lane_index_buffer.inner(),
                0,
                bytemuck::cast_slice(lane_index),
            );
        }
    }

    /// 上传音符 uniform、可见索引容量、bind group、裁剪 uniform 与间接参数
    ///
    /// 顺序不可调换：先扩容可见索引缓冲，再重建 bind group，最后写入裁剪输入、
    /// 重置间接绘制参数，并规划本帧区间 dispatch 写入 range uniform。
    fn upload_note_cull_inputs(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        note_instance_count: u32,
        note_uniform: ArrangementNoteUniform,
    ) {
        // 音符着色器 uniform（滚动/缩放/泳道高/画布偏移）
        queue.write_buffer(
            self.note_uniform_buffer.inner(),
            0,
            bytemuck::cast_slice(&[note_uniform]),
        );

        // 可见索引缓冲容量：至少容纳全部实例的 u32 索引（cull 输出全局源索引）。
        // 必须在重建 bind group 之前扩容，否则 bind group 会绑定到过小的旧缓冲。
        let required_visible = (note_instance_count as u64) * std::mem::size_of::<u32>() as u64;
        Self::ensure_visible_capacity(&mut self.note_visible_buffer, device, required_visible);

        // 重建裁剪/绘制 bind group —— 两个 bind group 都按整份 `all_instances`
        // （共享的钢琴卷帘常驻缓冲）绑定，cull 输出全局源索引。每帧重建成本极低
        // （仅 2 个 bind group），但可同时覆盖首帧与 onion 缓冲 / 可见缓冲扩容的情况，
        // 保证 bind group 永远引用到当前最新大小的缓冲。
        self.rebuild_note_bind_groups(device);

        // 裁剪 uniform：全量实例总数（单 chunk：chunk_start=0, chunk_count=总数；
        // 实际扫描范围由 range uniform 的逐区间 dispatch 决定）
        let cull_uniform = CullUniform {
            instance_count: note_instance_count,
            chunk_start: 0,
            chunk_count: note_instance_count,
            _padding: 0,
        };
        queue.write_buffer(
            self.cull_info_buffer.inner(),
            0,
            bytemuck::cast_slice(&[cull_uniform]),
        );

        // 重置间接绘制参数（instance_count=0，cull 阶段原子累加可见数）
        queue.write_buffer(
            self.note_indirect_buffer.inner(),
            0,
            bytemuck::cast_slice(&[DrawIndirectArgs::default()]),
        );

        // 规划本帧 cull 区间 dispatch，并写入对应的 range uniform 槽位
        plan_cull_dispatches(
            &mut self.cull_dispatches,
            self.cull_ranges.as_deref(),
            note_instance_count,
            MAX_CULL_RANGE_SLOTS,
            MAX_COALESCE_GAP,
        );
        write_range_uniforms(
            queue,
            self.note_range_uniform_buffer.inner(),
            self.range_slot_align,
            &self.cull_dispatches,
        );
    }

    /// 重建音符裁剪 / 绘制 bind group（共享缓冲句柄变化时调用）
    ///
    /// 两个 bind group 都按整份 `all_instances`（即共享的钢琴卷帘常驻缓冲）绑定，
    /// cull 阶段输出全局源索引，绘制阶段用 `visible_index` 直接从该缓冲回查。
    fn rebuild_note_bind_groups(&mut self, device: &wgpu::Device) {
        let source = self.note_source.as_entire_binding();

        // 绘制 bind group：uniform + lane_index 存储 + 全部实例存储
        self.note_draw_bind_group = Some(device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("arrangement_note_draw_bind_group"),
            layout: &self.note_draw_bind_group_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: self.note_uniform_buffer.inner().as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: self.lane_index_buffer.inner().as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: source.clone(),
                },
            ],
        }));

        // 裁剪 bind group：uniform + cull_info + 实例 + lane_index + 可见索引 + indirect
        self.note_cull_bind_group = Some(device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("arrangement_note_cull_bind_group"),
            layout: &self.note_cull_bind_group_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: self.note_uniform_buffer.inner().as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: self.cull_info_buffer.inner().as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: source,
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: self.lane_index_buffer.inner().as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: self.note_visible_buffer.inner().as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: self.note_indirect_buffer.inner().as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 6,
                    // 动态 offset 在每次区间 dispatch 的 set_bind_group 中给出槽位偏移
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: self.note_range_uniform_buffer.inner(),
                        offset: 0,
                        size: wgpu::BufferSize::new(16),
                    }),
                },
            ],
        }));
    }
}
