//! 钢琴瀑布流 GPU 资源创建：渲染 / compute 管线与跨帧复用缓冲。

use wgpu::util::DeviceExt;

use super::shaders::{
    COUNT_SHADER, FILL_SHADER, KEYBOARD_SHADER, KEYCOLOR_SHADER, NOTE_SHADER, PREFIX_SHADER,
};
use super::{
    ComputeStage, KEY_COUNT_MAX, KeyComputePipelines, NoteRenderPipelines, SharedBuffers,
    TRACK_BUCKETS,
};

/// bind group layout 的缓冲条目种类（纯数据）。
#[derive(Clone, Copy)]
enum BindingKind {
    /// 只读 storage
    ReadOnlyStorage,
    /// 读写 storage
    Storage,
    /// uniform
    Uniform,
}

/// 由 `(binding, visibility, kind)` 表构造 bind group layout。
fn buffer_layout(
    device: &wgpu::Device,
    label: &str,
    bindings: &[(u32, wgpu::ShaderStages, BindingKind)],
) -> wgpu::BindGroupLayout {
    let entries: Vec<wgpu::BindGroupLayoutEntry> = bindings
        .iter()
        .map(|&(binding, visibility, kind)| wgpu::BindGroupLayoutEntry {
            binding,
            visibility,
            ty: wgpu::BindingType::Buffer {
                ty: match kind {
                    BindingKind::ReadOnlyStorage => {
                        wgpu::BufferBindingType::Storage { read_only: true }
                    }
                    BindingKind::Storage => wgpu::BufferBindingType::Storage { read_only: false },
                    BindingKind::Uniform => wgpu::BufferBindingType::Uniform,
                },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        })
        .collect();
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some(label),
        entries: &entries,
    })
}

/// 管线布局：单个 bind group、无 push constant。
fn pipeline_layout(
    device: &wgpu::Device,
    label: &str,
    bgl: &wgpu::BindGroupLayout,
) -> wgpu::PipelineLayout {
    device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some(label),
        bind_group_layouts: &[Some(bgl)],
        immediate_size: 0,
    })
}

/// 纯 2D 渲染管线：Rgba8Unorm / 无混合 / 无多重采样，入口 `vs` / `fs`。
fn render_pipeline(
    device: &wgpu::Device,
    label: &str,
    layout: &wgpu::PipelineLayout,
    module: &wgpu::ShaderModule,
    buffers: &[Option<wgpu::VertexBufferLayout<'_>>],
    depth_stencil: Option<wgpu::DepthStencilState>,
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module,
            entry_point: Some("vs"),
            buffers,
            compilation_options: wgpu::PipelineCompilationOptions::default(),
        },
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            ..Default::default()
        },
        depth_stencil,
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module,
            entry_point: Some("fs"),
            targets: &[Some(wgpu::ColorTargetState {
                format: wgpu::TextureFormat::Rgba8Unorm,
                blend: None,
                write_mask: wgpu::ColorWrites::ALL,
            })],
            compilation_options: wgpu::PipelineCompilationOptions::default(),
        }),
        multiview_mask: None,
        cache: None,
    })
}

/// 深度/模板状态：格式与钢琴卷帘对齐（`lumino_gfx::constants::rendering::DEPTH_FORMAT`）。
fn depth_state(
    depth_write_enabled: bool,
    depth_compare: wgpu::CompareFunction,
) -> Option<wgpu::DepthStencilState> {
    Some(wgpu::DepthStencilState {
        format: lumino_gfx::constants::rendering::DEPTH_FORMAT,
        depth_write_enabled: Some(depth_write_enabled),
        depth_compare: Some(depth_compare),
        stencil: wgpu::StencilState::default(),
        bias: wgpu::DepthBiasState::default(),
    })
}

/// compute 管线：入口固定 `main`。
fn compute_pipeline(
    device: &wgpu::Device,
    label: &str,
    bgl: &wgpu::BindGroupLayout,
    module: &wgpu::ShaderModule,
) -> ComputeStage {
    let layout = pipeline_layout(device, label, bgl);
    ComputeStage {
        pipeline: device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some(label),
            layout: Some(&layout),
            module,
            entry_point: Some("main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            cache: None,
        }),
        bgl: bgl.clone(),
    }
}

fn shader_module(device: &wgpu::Device, label: &str, source: &'static str) -> wgpu::ShaderModule {
    device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some(label),
        source: wgpu::ShaderSource::Wgsl(source.into()),
    })
}

/// 创建全部渲染与 compute 管线（含各自 bind group layout）。
pub(super) fn create_render_and_compute_pipelines(
    device: &wgpu::Device,
) -> (NoteRenderPipelines, KeyComputePipelines) {
    (
        create_render_pipelines(device),
        create_key_compute_pipelines(device),
    )
}

/// 创建键盘 / 音符渲染管线。
fn create_render_pipelines(device: &wgpu::Device) -> NoteRenderPipelines {
    let keyboard_shader = shader_module(device, "piano_waterfall_keyboard", KEYBOARD_SHADER);
    let note_shader = shader_module(device, "piano_waterfall_note", NOTE_SHADER);

    let keyboard_bgl = buffer_layout(
        device,
        "piano_waterfall_key_bgl",
        &[(0, wgpu::ShaderStages::VERTEX, BindingKind::ReadOnlyStorage)],
    );
    let note_bgl = buffer_layout(
        device,
        "piano_waterfall_note_bgl",
        &[
            (0, wgpu::ShaderStages::VERTEX, BindingKind::ReadOnlyStorage),
            (1, wgpu::ShaderStages::VERTEX, BindingKind::Uniform),
            (2, wgpu::ShaderStages::VERTEX, BindingKind::ReadOnlyStorage),
        ],
    );
    let keyboard_layout = pipeline_layout(device, "piano_waterfall_keyboard", &keyboard_bgl);
    let note_layout = pipeline_layout(device, "piano_waterfall_note", &note_bgl);
    let keyboard_pipeline = render_pipeline(
        device,
        "piano_waterfall_keyboard",
        &keyboard_layout,
        &keyboard_shader,
        &keyboard_vertex_layouts(),
        // 键盘在音符之后绘制且必须恒覆盖落点线：只读深度、比较恒通过。
        depth_state(false, wgpu::CompareFunction::Always),
    );
    let note_pipeline = render_pipeline(
        device,
        "piano_waterfall_note",
        &note_layout,
        &note_shader,
        &[],
        // 音符写深度：层内 start_tick 越大越靠前，同深度由轨升序后画覆盖。
        depth_state(true, wgpu::CompareFunction::LessEqual),
    );
    NoteRenderPipelines {
        keyboard: keyboard_pipeline,
        note: note_pipeline,
        keyboard_bgl,
        note_bgl,
    }
}

/// 键盘着色器顶点缓冲布局（单位四边形顶点 + 每键实例）。
fn keyboard_vertex_layouts() -> [Option<wgpu::VertexBufferLayout<'static>>; 2] {
    [
        Some(wgpu::VertexBufferLayout {
            array_stride: 8,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &[wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x2,
                offset: 0,
                shader_location: 0,
            }],
        }),
        Some(wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<super::Instance>() as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &[
                wgpu::VertexAttribute {
                    format: wgpu::VertexFormat::Float32x4,
                    offset: 0,
                    shader_location: 1,
                },
                wgpu::VertexAttribute {
                    format: wgpu::VertexFormat::Float32x4,
                    offset: 16,
                    shader_location: 2,
                },
                wgpu::VertexAttribute {
                    format: wgpu::VertexFormat::Uint32,
                    offset: 32,
                    shader_location: 3,
                },
            ],
        }),
    ]
}

/// 创建 count / prefix / fill / keycolor compute 管线。
fn create_key_compute_pipelines(device: &wgpu::Device) -> KeyComputePipelines {
    let count_shader = shader_module(device, "piano_waterfall_count", COUNT_SHADER);
    let prefix_shader = shader_module(device, "piano_waterfall_prefix", PREFIX_SHADER);
    let fill_shader = shader_module(device, "piano_waterfall_fill", FILL_SHADER);
    let keycolor_shader = shader_module(device, "piano_waterfall_keycolor", KEYCOLOR_SHADER);

    let count_bgl = buffer_layout(
        device,
        "piano_waterfall_count_bgl",
        &[
            (0, wgpu::ShaderStages::COMPUTE, BindingKind::ReadOnlyStorage),
            (1, wgpu::ShaderStages::COMPUTE, BindingKind::Uniform),
            (2, wgpu::ShaderStages::COMPUTE, BindingKind::Storage),
            (3, wgpu::ShaderStages::COMPUTE, BindingKind::Storage),
            (4, wgpu::ShaderStages::COMPUTE, BindingKind::Uniform),
        ],
    );
    let prefix_bgl = buffer_layout(
        device,
        "piano_waterfall_prefix_bgl",
        &[
            (0, wgpu::ShaderStages::COMPUTE, BindingKind::Storage),
            (1, wgpu::ShaderStages::COMPUTE, BindingKind::Storage),
            (2, wgpu::ShaderStages::COMPUTE, BindingKind::Storage),
        ],
    );
    let fill_bgl = buffer_layout(
        device,
        "piano_waterfall_fill_bgl",
        &[
            (0, wgpu::ShaderStages::COMPUTE, BindingKind::ReadOnlyStorage),
            (1, wgpu::ShaderStages::COMPUTE, BindingKind::Uniform),
            (2, wgpu::ShaderStages::COMPUTE, BindingKind::Storage),
            (3, wgpu::ShaderStages::COMPUTE, BindingKind::Storage),
            (4, wgpu::ShaderStages::COMPUTE, BindingKind::ReadOnlyStorage),
            (5, wgpu::ShaderStages::COMPUTE, BindingKind::Storage),
            (6, wgpu::ShaderStages::COMPUTE, BindingKind::Uniform),
        ],
    );
    let keycolor_bgl = buffer_layout(
        device,
        "piano_waterfall_keycolor_bgl",
        &[
            (0, wgpu::ShaderStages::COMPUTE, BindingKind::ReadOnlyStorage),
            (1, wgpu::ShaderStages::COMPUTE, BindingKind::Uniform),
            (2, wgpu::ShaderStages::COMPUTE, BindingKind::ReadOnlyStorage),
            (3, wgpu::ShaderStages::COMPUTE, BindingKind::Storage),
            (4, wgpu::ShaderStages::COMPUTE, BindingKind::ReadOnlyStorage),
            (5, wgpu::ShaderStages::COMPUTE, BindingKind::ReadOnlyStorage),
            (6, wgpu::ShaderStages::COMPUTE, BindingKind::ReadOnlyStorage),
        ],
    );
    KeyComputePipelines {
        count: compute_pipeline(device, "piano_waterfall_count", &count_bgl, &count_shader),
        prefix: compute_pipeline(
            device,
            "piano_waterfall_prefix",
            &prefix_bgl,
            &prefix_shader,
        ),
        fill: compute_pipeline(device, "piano_waterfall_fill", &fill_bgl, &fill_shader),
        keycolor: compute_pipeline(
            device,
            "piano_waterfall_keycolor",
            &keycolor_bgl,
            &keycolor_shader,
        ),
    }
}

/// 创建固定尺寸共享缓冲与单位四边形缓冲。
pub(super) fn create_shared_buffers(device: &wgpu::Device) -> SharedBuffers {
    // 单位正方形 [0,1]^2 → 两个三角形（6 顶点）
    let quad: [f32; 12] = [0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 1.0, 1.0, 0.0, 1.0, 1.0];
    let quad_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("piano_waterfall_keyboard_quad"),
        contents: &f32_bytes(&quad),
        usage: wgpu::BufferUsages::VERTEX,
    });
    let uniform = |label: &str| {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size: std::mem::size_of::<super::NoteUniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    };
    let key_state = |label: &str| {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size: u64::from(KEY_COUNT_MAX) * 4,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    };
    let visible_indices = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("piano_waterfall_visible_indices"),
        size: 4,
        usage: wgpu::BufferUsages::STORAGE,
        mapped_at_creation: false,
    });
    let draw_args = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("piano_waterfall_draw_args"),
        size: 16,
        usage: wgpu::BufferUsages::STORAGE
            | wgpu::BufferUsages::INDIRECT
            | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let track_counts = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("piano_waterfall_track_counts"),
        size: u64::from(TRACK_BUCKETS) * 4,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let keycolor_args = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("piano_waterfall_keycolor_args"),
        size: 16,
        usage: wgpu::BufferUsages::STORAGE
            | wgpu::BufferUsages::INDIRECT
            | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    SharedBuffers {
        quad: quad_buffer,
        uniform_white: uniform("piano_waterfall_uniform_white"),
        uniform_black: uniform("piano_waterfall_uniform_black"),
        visible_indices,
        draw_args,
        key_colors: key_state("piano_waterfall_key_colors"),
        key_max_start: key_state("piano_waterfall_key_max_start"),
        key_max_track: key_state("piano_waterfall_key_max_track"),
        track_counts,
        keycolor_args,
    }
}

/// `&[f32]` → 小端字节（避免引入 bytemuck 依赖）。
fn f32_bytes(values: &[f32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(values.len() * 4);
    for value in values {
        out.extend_from_slice(&value.to_le_bytes());
    }
    out
}
