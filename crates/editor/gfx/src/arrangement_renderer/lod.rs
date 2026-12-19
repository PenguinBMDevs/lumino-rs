//! 走带概览 LOD：GPU cell-mask 聚合（compute）+ cell 渲染管线。
//!
//! 数据流（LOD 激活时替换精确 run_cull + 逐音符 draw，不是叠加）：
//! 1. `prepare_lod`：校验 UI 下发的 `ArrangementLodPlan`，按需扩容 cell/lane 颜色
//!    缓冲、上传 uniform、重建 LOD bind group；
//! 2. `run_lod_aggregate`：`clear_buffer` 清空 cell → 复用 `cull_dispatches` 区间
//!    dispatch 跑聚合 compute（每音符对覆盖屏幕列做 atomicOr，写 256 位 key 掩码）；
//! 3. `draw`：画 `lane_count × columns` 个 dense cell（新 LOD 管线），FS 按像素 y
//!    反推 key 区间测试掩码，命中输出轨道色×0.4。
//!
//! 硬约束：LOD 只做**表示聚合**，不剔除任何音符（亚像素音符至少 1px 列覆盖）。

use super::{ArrangementRenderer, CULL_WORKGROUP_SIZE, MAX_DISPATCH_X};
use crate::ArrangementLodPlan;
use crate::gpu_resource_tracker::TrackedBuffer;
use crate::pipeline::{ComputePipelineBuilder, RenderPipelineBuilder};
use crate::shader::create_shader_module;

const LOD_AGGREGATE_SHADER: &str = crate::shader::ARRANGEMENT_LOD_AGGREGATE_SHADER_WGSL;
const LOD_RENDER_SHADER: &str = crate::shader::ARRANGEMENT_LOD_SHADER_WGSL;

/// 每 cell 8×u32（256 位 key 掩码）= 32 字节。
const LOD_CELL_BYTES: u64 = 32;
/// 初始 cell 槽位数（按需 2× 扩容）。
const INITIAL_LOD_CELLS: usize = 4096;
/// 初始泳道颜色槽位数（u32 个数）。
const INITIAL_LANE_COLORS: usize = 64;

/// LOD uniform（与 `common/arrangement_common.wgsl::LodUniform` 严格对齐，16B）。
#[repr(C)]
#[derive(Copy, Clone, Debug, bytemuck::Pod, bytemuck::Zeroable)]
struct ArrangementLodUniform {
    first_lane: u32,
    lane_count: u32,
    columns: u32,
    cell_px: f32,
}

/// 第三阶段走带 LOD 全部 GPU 资源与帧状态（聚合到单个子结构，守住字段数上限）。
pub(super) struct ArrangementLodState {
    aggregate_pipeline: wgpu::ComputePipeline,
    /// cell 渲染管线（`draw.rs` 分支选择）
    pub(super) render_pipeline: wgpu::RenderPipeline,
    aggregate_layout: wgpu::BindGroupLayout,
    render_layout: wgpu::BindGroupLayout,
    aggregate_bind_group: Option<wgpu::BindGroup>,
    /// cell 渲染 bind group（与 pipeline 同生命周期，重建于 `prepare_lod`）
    pub(super) render_bind_group: Option<wgpu::BindGroup>,
    cells_buffer: TrackedBuffer,
    cells_capacity_cells: usize,
    lane_colors_buffer: TrackedBuffer,
    lane_colors_capacity: usize,
    uniform_buffer: TrackedBuffer,
    /// 本帧 UI 下发的 LOD 计划（`None` = 精确路径）；由 `set_lod_plan` 写入
    plan: Option<ArrangementLodPlan>,
    /// 本帧 LOD 是否真正生效（计划校验通过且 instance_count > 0）
    pub(super) active: bool,
    /// 本帧活跃 cell 数（`lane_count × columns`）
    pub(super) active_cells: u32,
}

impl ArrangementLodState {
    pub(super) fn new(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        needs_depth: bool,
    ) -> Self {
        let aggregate_layout = Self::create_aggregate_layout(device);
        let render_layout = Self::create_render_layout(device);
        let aggregate_pipeline = ComputePipelineBuilder::new(
            device,
            "arrangement_note_lod_aggregate_pipeline",
            &create_shader_module(
                device,
                "arrangement_lod_aggregate_shader",
                LOD_AGGREGATE_SHADER,
            ),
        )
        .bind_group(&aggregate_layout)
        .build();
        let render_pipeline = RenderPipelineBuilder::new(
            device,
            "arrangement_note_lod_pipeline",
            &create_shader_module(device, "arrangement_lod_shader", LOD_RENDER_SHADER),
        )
        .bind_group(&render_layout)
        // 实例索引来自 @builtin(instance_index)，无顶点缓冲
        .triangle_strip()
        .alpha_blended_target(format)
        .depth_stencil(crate::constants::rendering::depth_stencil_state_for(
            needs_depth,
        ))
        .build();
        let uniform_buffer = TrackedBuffer::new_init(
            device,
            &wgpu::util::BufferInitDescriptor {
                label: Some("arrangement_lod_uniform"),
                contents: bytemuck::cast_slice(&[ArrangementLodUniform {
                    first_lane: 0,
                    lane_count: 0,
                    columns: 1,
                    cell_px: 1.0,
                }]),
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            },
        );
        let cells_buffer = Self::create_cells_buffer(device, INITIAL_LOD_CELLS);
        let lane_colors_buffer = Self::create_lane_colors_buffer(device, INITIAL_LANE_COLORS);
        Self {
            aggregate_pipeline,
            render_pipeline,
            aggregate_layout,
            render_layout,
            aggregate_bind_group: None,
            render_bind_group: None,
            cells_buffer,
            cells_capacity_cells: INITIAL_LOD_CELLS,
            lane_colors_buffer,
            lane_colors_capacity: INITIAL_LANE_COLORS,
            uniform_buffer,
            plan: None,
            active: false,
            active_cells: 0,
        }
    }

    /// 聚合阶段 bind group layout：与 cull 同一批 buffer（uniform/实例/泳道映射/
    /// 区间 uniform）+ 输出 cells（read_write）+ LOD uniform。
    fn create_aggregate_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
        device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("arrangement_lod_aggregate_bind_group_layout"),
            entries: &[
                crate::pipeline::uniform_entry(0),
                crate::pipeline::uniform_entry(1),
                crate::pipeline::storage_entry(2, true),
                crate::pipeline::storage_entry(3, true),
                crate::pipeline::storage_entry(4, false),
                crate::pipeline::uniform_entry(5),
                // binding 6：区间裁剪 uniform（动态 offset，与 cull 共用同一缓冲）
                wgpu::BindGroupLayoutEntry {
                    binding: 6,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: true,
                        min_binding_size: wgpu::BufferSize::new(16),
                    },
                    count: None,
                },
            ],
        })
    }

    fn create_render_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
        device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("arrangement_lod_render_bind_group_layout"),
            entries: &[
                lod_uniform_entry(0, wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT),
                lod_uniform_entry(1, wgpu::ShaderStages::VERTEX),
                lod_storage_read_entry(2, wgpu::ShaderStages::FRAGMENT),
                lod_storage_read_entry(3, wgpu::ShaderStages::VERTEX),
            ],
        })
    }

    fn create_cells_buffer(device: &wgpu::Device, cells: usize) -> TrackedBuffer {
        TrackedBuffer::new(
            device,
            &wgpu::BufferDescriptor {
                label: Some("arrangement_lod_cells_buffer"),
                size: cells as u64 * LOD_CELL_BYTES,
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            },
        )
    }

    fn create_lane_colors_buffer(device: &wgpu::Device, lanes: usize) -> TrackedBuffer {
        TrackedBuffer::new(
            device,
            &wgpu::BufferDescriptor {
                label: Some("arrangement_lod_lane_colors_buffer"),
                size: (lanes * std::mem::size_of::<u32>()) as u64,
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            },
        )
    }

    fn ensure_cells_capacity(&mut self, device: &wgpu::Device, needed_cells: usize) {
        let needed = needed_cells.next_power_of_two().max(INITIAL_LOD_CELLS);
        if needed > self.cells_capacity_cells {
            self.cells_capacity_cells = needed;
            self.cells_buffer = Self::create_cells_buffer(device, needed);
        }
    }

    fn ensure_lane_colors_capacity(&mut self, device: &wgpu::Device, needed_lanes: usize) {
        let needed = needed_lanes.next_power_of_two().max(INITIAL_LANE_COLORS);
        if needed > self.lane_colors_capacity {
            self.lane_colors_capacity = needed;
            self.lane_colors_buffer = Self::create_lane_colors_buffer(device, needed);
        }
    }
}

/// LOD 渲染 bind group layout 条目：uniform（visibility 按 stage 区分）。
fn lod_uniform_entry(binding: u32, visibility: wgpu::ShaderStages) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    }
}

/// LOD 渲染 bind group layout 条目：只读 storage（visibility 按 stage 区分）。
fn lod_storage_read_entry(
    binding: u32,
    visibility: wgpu::ShaderStages,
) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Storage { read_only: true },
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    }
}

impl ArrangementRenderer {
    /// 设置本帧 LOD 计划（渲染循环每帧调用；`None` = 精确渲染路径）。
    ///
    /// 调用方只在 cull 计划版本栅栏解析成功时传入 `Some`；计划在 `prepare_lod`
    /// 校验（维度/颜色表长度/实例数），校验失败按精确路径渲染（保守不劣化）。
    pub fn set_lod_plan(&mut self, plan: Option<ArrangementLodPlan>) {
        self.lod.plan = plan;
    }

    /// 准备本帧 LOD 状态：校验计划、扩容缓冲、上传 uniform/色表、重建 bind group。
    pub(super) fn prepare_lod(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) {
        crate::profiling::tracy_span!("gfx.arrangement.lod_prepare");
        let plan = self.lod.plan.clone();
        let Some(plan) = plan else {
            self.lod.active = false;
            self.lod.active_cells = 0;
            crate::profiling::tracy_plot!("gfx.arrangement.lod_active", 0.0);
            return;
        };
        let cells_u64 = u64::from(plan.lane_count) * u64::from(plan.columns);
        let valid = self.note_instance_count > 0
            && plan.lane_count > 0
            && plan.columns > 0
            && plan.cell_px.is_finite()
            && plan.cell_px > 0.0
            && plan.lane_colors.len() == plan.lane_count as usize
            && cells_u64 > 0
            && cells_u64 <= u64::from(u32::MAX);
        if !valid {
            self.lod.active = false;
            self.lod.active_cells = 0;
            crate::profiling::tracy_plot!("gfx.arrangement.lod_active", 0.0);
            return;
        }

        let active_cells = cells_u64 as usize;
        self.lod.ensure_cells_capacity(device, active_cells);
        self.lod
            .ensure_lane_colors_capacity(device, plan.lane_colors.len());
        let uniform = ArrangementLodUniform {
            first_lane: plan.first_lane,
            lane_count: plan.lane_count,
            columns: plan.columns,
            cell_px: plan.cell_px,
        };
        queue.write_buffer(
            self.lod.uniform_buffer.inner(),
            0,
            bytemuck::cast_slice(&[uniform]),
        );
        queue.write_buffer(
            self.lod.lane_colors_buffer.inner(),
            0,
            bytemuck::cast_slice(&plan.lane_colors),
        );

        let aggregate_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("arrangement_lod_aggregate_bind_group"),
            layout: &self.lod.aggregate_layout,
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
                    resource: self.note_source.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: self.lane_index_buffer.inner().as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: self.lod.cells_buffer.inner().as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: self.lod.uniform_buffer.inner().as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 6,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: self.note_range_uniform_buffer.inner(),
                        offset: 0,
                        size: wgpu::BufferSize::new(16),
                    }),
                },
            ],
        });
        let render_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("arrangement_lod_render_bind_group"),
            layout: &self.lod.render_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: self.note_uniform_buffer.inner().as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: self.lod.uniform_buffer.inner().as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: self.lod.cells_buffer.inner().as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: self.lod.lane_colors_buffer.inner().as_entire_binding(),
                },
            ],
        });
        self.lod.aggregate_bind_group = Some(aggregate_bg);
        self.lod.render_bind_group = Some(render_bg);
        self.lod.active = true;
        self.lod.active_cells = active_cells as u32;

        crate::profiling::tracy_plot!("gfx.arrangement.lod_active", 1.0);
        crate::profiling::tracy_plot!("gfx.arrangement.lod_cells", active_cells as f64);
        crate::profiling::tracy_plot!("gfx.arrangement.lod_lane_count", f64::from(plan.lane_count));
        crate::profiling::tracy_plot!("gfx.arrangement.lod_columns", f64::from(plan.columns));
    }

    /// 运行 LOD 聚合 pass：清空活跃 cell → 复用 cull 区间 dispatch 聚合。
    pub(super) fn run_lod_aggregate(&self, encoder: &mut wgpu::CommandEncoder) {
        puffin::profile_scope!("arrangement::lod_aggregate");
        crate::profiling::tracy_span!("gfx.arrangement.lod_aggregate_encode");
        if !self.lod.active || self.lod.active_cells == 0 {
            return;
        }
        let Some(bind_group) = self.lod.aggregate_bind_group.as_ref() else {
            return;
        };
        let clear_bytes = u64::from(self.lod.active_cells) * LOD_CELL_BYTES;
        encoder.clear_buffer(self.lod.cells_buffer.inner(), 0, Some(clear_bytes));
        if self.cull_dispatches.is_empty() {
            return;
        }
        let mut compute_pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("arrangement_note_lod_aggregate_pass"),
            timestamp_writes: None,
        });
        compute_pass.set_pipeline(&self.lod.aggregate_pipeline);
        for dispatch in &self.cull_dispatches {
            let slot_offset = (dispatch.slot as u64 * self.range_slot_align) as u32;
            compute_pass.set_bind_group(0, bind_group, &[slot_offset]);
            let workgroup_count = dispatch.len.div_ceil(CULL_WORKGROUP_SIZE);
            let dispatch_y = workgroup_count.div_ceil(MAX_DISPATCH_X);
            compute_pass.dispatch_workgroups(dispatch.dispatch_cols, dispatch_y, 1);
        }
    }

    /// 音符层准备 pass 分派：LOD 激活走聚合，否则走原 cull。
    pub fn run_note_pass(&self, encoder: &mut wgpu::CommandEncoder) {
        if self.lod.active {
            self.run_lod_aggregate(encoder);
        } else {
            self.run_cull(encoder);
        }
    }
}
