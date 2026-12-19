use super::chunk::ChunkLayout;
use super::types::{NoteInstance, VISIBLE_INDEX_ATTRIBUTES};
use crate::gpu_resource_tracker::TrackedBuffer;
use crate::note_renderer::NoteRenderer;

/// 可见索引缓冲每个元素的字节数（u32）
const VISIBLE_INDEX_SIZE: usize = std::mem::size_of::<u32>();

/// 渲染绑定组创建所需的全部输入（命名参数打包，替代原有 8 个位置参数）。
pub(super) struct RenderBindGroupInputs<'a> {
    /// wgpu 设备，用于创建绑定组。
    pub(super) device: &'a wgpu::Device,
    /// 渲染绑定组布局。
    pub(super) layout: &'a wgpu::BindGroupLayout,
    /// 视口 uniform 缓冲，绑定为 binding 0。
    pub(super) viewport_buffer: &'a wgpu::Buffer,
    /// 视图状态 uniform 缓冲，绑定为 binding 1。
    pub(super) view_state_buffer: &'a wgpu::Buffer,
    /// 音符实例缓冲，按 chunk 切片绑定为 binding 2。
    pub(super) instance_buffer: &'a wgpu::Buffer,
    /// 可见索引缓冲，仅用于推导分区容量，不作为渲染 binding。
    pub(super) visible_instance_buffer: &'a wgpu::Buffer,
    /// cull uniform 缓冲，按 chunk 槽位绑定为 binding 3。
    pub(super) cull_uniform_buffer: &'a wgpu::Buffer,
    /// chunk 分层布局，决定 chunk 数量与切片偏移。
    pub(super) chunk_layout: &'a ChunkLayout,
}

impl NoteRenderer {
    /// 创建可见索引缓冲区（cull 输出 / 渲染顶点输入）
    ///
    /// 2026-08-07：可见缓冲不再存完整 NoteInstance，只存 u32 源索引，
    /// 渲染时从 all_instances storage buffer 读取原数据，显存占用降为 1/4。
    pub(super) fn create_visible_index_buffer(
        device: &wgpu::Device,
        capacity: usize,
    ) -> TrackedBuffer {
        let size = (capacity * VISIBLE_INDEX_SIZE) as wgpu::BufferAddress;
        TrackedBuffer::new(
            device,
            &wgpu::BufferDescriptor {
                label: Some("note_visible_index_buffer"),
                size,
                usage: wgpu::BufferUsages::STORAGE
                    | wgpu::BufferUsages::VERTEX
                    | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            },
        )
    }

    /// 扩容可见索引缓冲区
    ///
    /// 用户硬约束：不得限制 GPU 内存使用——移除 .min(self.max_capacity) 封顶，
    /// 实际容量仅受 wgpu 硬件限制。
    pub(super) fn grow_visible_buffer(&mut self, device: &wgpu::Device, required_capacity: usize) {
        puffin::profile_function!();
        let growth_factor = crate::constants::rendering::BUFFER_GROWTH_FACTOR;
        let mut new_capacity = (self.capacity.saturating_mul(growth_factor)).max(required_capacity);

        if new_capacity <= self.capacity {
            return;
        }

        // 限制容量余量：超大可见 buffer 不因单个增量而翻倍。
        const MAX_EXTRA_INSTANCES: usize = 1_048_576;
        let extra = new_capacity.saturating_sub(required_capacity);
        if extra > MAX_EXTRA_INSTANCES {
            new_capacity = required_capacity.saturating_add(MAX_EXTRA_INSTANCES);
        }

        tracing::debug!(
            "Growing note visible index buffer: {} -> {} (required: {})",
            self.capacity,
            new_capacity,
            required_capacity
        );

        self.visible_instance_buffer = Self::create_visible_index_buffer(device, new_capacity);
        self.capacity = new_capacity;
    }

    /// 可见索引缓冲区布局描述（渲染管线顶点输入）
    pub(super) fn visible_index_buffer_layout() -> wgpu::VertexBufferLayout<'static> {
        wgpu::VertexBufferLayout {
            array_stride: VISIBLE_INDEX_SIZE as wgpu::BufferAddress,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &VISIBLE_INDEX_ATTRIBUTES,
        }
    }

    /// 创建渲染 bind groups（每 chunk 一个，规避 storage binding 2GB 上限）
    ///
    /// 2026-08-07：顶点着色器从 all_instances storage buffer 读取原实例数据，
    /// 因此渲染 bind group 也需要按 chunk 绑定 source buffer 切片，
    /// 避免大 buffer 整体绑定超过 `max_storage_buffer_binding_size`。
    ///
    /// 2026-09 深度加固：binding 3 绑定本 chunk 的 cull uniform 槽位
    /// （`chunk_start` 字段）——VS 以 `chunk_start + 本地可见索引` 得全局索引，
    /// 使深度跨 chunk 连续（chunk 局部索引重置不再造成深度别名/平局）。
    /// 直接复用 cull uniform buffer，零额外分配；uniform 数据由
    /// `write_cull_uniforms` 在每次 `update_cull_info` 时写入。
    pub(super) fn create_render_bind_groups(
        inputs: RenderBindGroupInputs<'_>,
    ) -> Vec<wgpu::BindGroup> {
        puffin::profile_function!();
        // 解构命名参数，后续函数体逻辑保持原样。
        let RenderBindGroupInputs {
            device,
            layout,
            viewport_buffer,
            view_state_buffer,
            instance_buffer,
            visible_instance_buffer,
            cull_uniform_buffer,
            chunk_layout,
        } = inputs;
        let instance_size = std::mem::size_of::<NoteInstance>() as u64;
        let visible_capacity_instances =
            (visible_instance_buffer.size() / VISIBLE_INDEX_SIZE as u64) as usize;
        let source_capacity_instances = (instance_buffer.size() / instance_size) as usize;
        let capacity_instances = source_capacity_instances.min(visible_capacity_instances);
        let chunk_count = chunk_layout
            .chunk_count(capacity_instances)
            .min(super::chunk::MAX_CHUNKS);

        // SAFETY: 16 为编译期常量（4 × u32），必非零。
        let chunk_uniform_size = unsafe { std::num::NonZeroU64::new_unchecked(16) };

        let mut bind_groups = Vec::with_capacity(chunk_count);
        for idx in 0..chunk_count {
            let (chunk_start, chunk_len) = chunk_layout.chunk_range(capacity_instances, idx);
            if chunk_len == 0 {
                tracing::error!(
                    "NoteRenderer: render 跳过空 chunk idx={} capacity={}",
                    idx,
                    capacity_instances
                );
                continue;
            }
            let chunk_bytes = (chunk_len as u64) * instance_size;
            let chunk_offset = (chunk_start as u64) * instance_size;
            let slot_offset = chunk_layout.chunk_offset_bytes(idx);
            if chunk_offset + chunk_bytes > instance_buffer.size()
                || slot_offset + 16 > cull_uniform_buffer.size()
            {
                tracing::error!(
                    "NoteRenderer: render chunk{} 越界跳过 chunk=({},{}) {}/{} uniform {}/{}",
                    idx,
                    chunk_start,
                    chunk_len,
                    chunk_offset + chunk_bytes,
                    instance_buffer.size(),
                    slot_offset + 16,
                    cull_uniform_buffer.size()
                );
                continue;
            }

            bind_groups.push(device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("note_render_bind_group"),
                layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: viewport_buffer.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: view_state_buffer.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                            buffer: instance_buffer,
                            offset: chunk_offset,
                            size: std::num::NonZeroU64::new(chunk_bytes),
                        }),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                            buffer: cull_uniform_buffer,
                            offset: chunk_layout.chunk_offset_bytes(idx),
                            size: Some(chunk_uniform_size),
                        }),
                    },
                ],
            }));
        }
        bind_groups
    }

    /// 创建计算 bind groups（按 chunk 切片，规避 storage binding 2GB 上限）
    ///
    /// 每 chunk 一个 bind group，各绑定自己的 offset/size 切片：
    /// - binding 0/1: viewport / cull_uniform（uniform 槽位 offset = idx × slot_align）
    /// - binding 2:   实例 buffer 切片 [chunk_start × 16, chunk 字节范围)
    /// - binding 3:   可见索引 buffer 切片 [chunk_start × 4, chunk_len × 4)
    /// - binding 4:   indirect buffer 槽位（idx × slot_align，32B DrawIndirectArgs）
    /// - binding 5:   视图状态 uniform（当前音轨 / 洋葱皮开关 / 静音位图；整 buffer，
    ///   与 render bind group 的 binding 1 同源，零额外显存）
    /// - binding 6:   cull 范围 uniform（整 buffer + 动态 offset；大小 16B）
    ///
    /// 分区基准 = 实例 buffer 与可见索引 buffer 容量的**较小值**（按实例数对齐，
    /// 可见 buffer 字节数 = 容量 × 4）。两者独立扩容，分区必须同步，
    /// 否则 first_instance = chunk_start 语义失效。
    /// shader 以 uniform 的 chunk_count 限制访问范围，未初始化的尾部数据不会被读取。
    #[allow(clippy::too_many_arguments)]
    pub(super) fn create_cull_bind_groups(
        device: &wgpu::Device,
        layout: &ChunkLayout,
        instance_buffer: &wgpu::Buffer,
        visible_instance_buffer: &wgpu::Buffer,
        indirect_buffer: &wgpu::Buffer,
        cull_uniform_buffer: &wgpu::Buffer,
        view_state_buffer: &wgpu::Buffer,
        viewport_buffer: &wgpu::Buffer,
        range_uniform_buffer: &wgpu::Buffer,
        cull_uniform_buffer_size: u64,
        bind_group_layout: &wgpu::BindGroupLayout,
    ) -> Vec<wgpu::BindGroup> {
        puffin::profile_function!();
        let instance_size = std::mem::size_of::<NoteInstance>() as u64;

        // 可见索引 buffer 按 u32 分区，容量（实例数）= 字节数 / 4
        let visible_capacity_instances =
            (visible_instance_buffer.size() / VISIBLE_INDEX_SIZE as u64) as usize;
        let source_capacity_instances = (instance_buffer.size() / instance_size) as usize;
        let capacity_instances = source_capacity_instances.min(visible_capacity_instances);
        let chunk_count = layout
            .chunk_count(capacity_instances)
            .min(super::chunk::MAX_CHUNKS);

        let buffers = CullBuffers {
            instance: instance_buffer,
            visible_instance: visible_instance_buffer,
            indirect: indirect_buffer,
            cull_uniform: cull_uniform_buffer,
            view_state: view_state_buffer,
            viewport: viewport_buffer,
            range_uniform: range_uniform_buffer,
        };

        let mut bind_groups = Vec::with_capacity(chunk_count);
        for idx in 0..chunk_count {
            if let Some(slice) = resolve_cull_chunk(
                idx,
                capacity_instances,
                layout,
                &buffers,
                cull_uniform_buffer_size,
            ) {
                bind_groups.push(build_cull_bind_group(
                    device,
                    bind_group_layout,
                    &buffers,
                    slice,
                ));
            }
        }
        bind_groups
    }
}

/// cull 阶段各 chunk 分片共用的 buffer 引用（打包传递，控制助手参数数量）。
struct CullBuffers<'a> {
    instance: &'a wgpu::Buffer,
    visible_instance: &'a wgpu::Buffer,
    indirect: &'a wgpu::Buffer,
    cull_uniform: &'a wgpu::Buffer,
    view_state: &'a wgpu::Buffer,
    viewport: &'a wgpu::Buffer,
    range_uniform: &'a wgpu::Buffer,
}

/// 单个 chunk 在实例 / 可见索引 / uniform / indirect buffer 中的切片偏移。
#[derive(Clone, Copy)]
struct CullChunkSlice {
    slot_offset: u64,
    chunk_offset: u64,
    chunk_bytes: u64,
    visible_chunk_offset: u64,
    visible_chunk_bytes: u64,
}

/// 计算单个 chunk 的切片偏移；空 chunk 或任一 buffer 切片越界时记录错误并返回 `None`。
fn resolve_cull_chunk(
    idx: usize,
    capacity_instances: usize,
    layout: &ChunkLayout,
    buffers: &CullBuffers<'_>,
    cull_uniform_buffer_size: u64,
) -> Option<CullChunkSlice> {
    let instance_size = std::mem::size_of::<NoteInstance>() as u64;
    let (chunk_start, chunk_len) = layout.chunk_range(capacity_instances, idx);
    // 防御：空 chunk 不建组（否则 size=None 语义变为整 buffer，极易越界成 invalid）。
    if chunk_len == 0 {
        tracing::error!(
            "NoteRenderer: 跳过空 chunk idx={} capacity={}，防 invalid bind group",
            idx,
            capacity_instances
        );
        return None;
    }
    let chunk_bytes = (chunk_len as u64) * instance_size;
    let chunk_offset = (chunk_start as u64) * instance_size;
    // 可见索引 buffer 的切片：按 u32 偏移/长度
    let visible_chunk_bytes = (chunk_len as u64) * VISIBLE_INDEX_SIZE as u64;
    let visible_chunk_offset = (chunk_start as u64) * VISIBLE_INDEX_SIZE as u64;
    let slot_offset = layout.chunk_offset_bytes(idx);

    // 发布构建切工程必守：offset+size 越界会直接产出 invalid bind group，
    // 错误延迟到 Queue::submit 的 set_bind_group 才爆发（本 BUG 现象）。
    // 此处提前拦截并跳过，prepare/draw 用 min(group_len) 降级显示，不断渲染。
    let indirect_size = std::mem::size_of::<super::types::DrawIndirectArgs>() as u64;
    if slot_offset + 16 > cull_uniform_buffer_size
        || slot_offset + indirect_size > buffers.indirect.size()
        || chunk_offset + chunk_bytes > buffers.instance.size()
        || visible_chunk_offset + visible_chunk_bytes > buffers.visible_instance.size()
    {
        tracing::error!(
            "NoteRenderer: chunk{} 越界跳过 建组 slot={} chunk=({},{}) instance={}/{} visible={}/{} uniform={}/{} indirect={}/{}",
            idx,
            slot_offset,
            chunk_start,
            chunk_len,
            chunk_offset + chunk_bytes,
            buffers.instance.size(),
            visible_chunk_offset + visible_chunk_bytes,
            buffers.visible_instance.size(),
            slot_offset + 16,
            cull_uniform_buffer_size,
            slot_offset + indirect_size,
            buffers.indirect.size()
        );
        return None;
    }
    debug_assert!(slot_offset + 16 <= cull_uniform_buffer_size);

    Some(CullChunkSlice {
        slot_offset,
        chunk_offset,
        chunk_bytes,
        visible_chunk_offset,
        visible_chunk_bytes,
    })
}

/// 为单个 chunk 构建 cull bind group（7 个 binding 的布局见 `create_cull_bind_groups`）。
fn build_cull_bind_group(
    device: &wgpu::Device,
    bind_group_layout: &wgpu::BindGroupLayout,
    buffers: &CullBuffers<'_>,
    slice: CullChunkSlice,
) -> wgpu::BindGroup {
    // 每 chunk 的 uniform 条目（chunk_start/chunk_count 在 dispatch 前写入）
    // SAFETY: 16 为编译期常量，必非零。
    let uniform_size = unsafe { std::num::NonZeroU64::new_unchecked(16) };
    let instance_binding = wgpu::BindingResource::Buffer(wgpu::BufferBinding {
        buffer: buffers.instance,
        offset: slice.chunk_offset,
        size: std::num::NonZeroU64::new(slice.chunk_bytes),
    });
    let visible_binding = wgpu::BindingResource::Buffer(wgpu::BufferBinding {
        buffer: buffers.visible_instance,
        offset: slice.visible_chunk_offset,
        size: std::num::NonZeroU64::new(slice.visible_chunk_bytes),
    });

    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("note_cull_bind_group"),
        layout: bind_group_layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: buffers.viewport.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: buffers.cull_uniform,
                    offset: slice.slot_offset,
                    size: Some(uniform_size),
                }),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: instance_binding,
            },
            wgpu::BindGroupEntry {
                binding: 3,
                resource: visible_binding,
            },
            wgpu::BindGroupEntry {
                binding: 4,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: buffers.indirect,
                    offset: slice.slot_offset,
                    size: std::num::NonZeroU64::new(std::mem::size_of::<
                        super::types::DrawIndirectArgs,
                    >() as u64),
                }),
            },
            wgpu::BindGroupEntry {
                binding: 5,
                resource: buffers.view_state.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 6,
                // 动态 offset 在每次区间 dispatch 的 set_bind_group 中给出槽位偏移
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: buffers.range_uniform,
                    offset: 0,
                    size: Some(uniform_size),
                }),
            },
        ],
    })
}
