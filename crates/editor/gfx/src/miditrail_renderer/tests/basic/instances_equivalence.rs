use super::*;

/// 等价性测试的固定 uniform（320×180，tick=480，Normal 视图）。
fn equivalence_uniform() -> MiditrailUniformGpu {
    MiditrailUniformGpu {
        tick: 480,
        ppq: 480,
        key_count: 128,
        frame_width: 320,
        frame_height: 180,
        kb_height: 20,
        _reserved: 0,
        speed: 1.0,
        param1: 0.0,
        param2: 0.0,
        fps: 60.0,
        z_far_distance: 7.5,
        view_mode: MiditrailViewMode::Normal,
        ticks_per_second: 960.0,
        _padding1: 0,
    }
}

/// 实例集：(start, length, key) 覆盖起始/长音/右边界/越界 key。
fn equivalence_instances() -> Vec<crate::NoteInstance> {
    // (start, length, key)：起始/长音/右边界/越界 key 全覆盖。
    let raw = [
        (0u32, 1920u32, 60u8),
        (480, 480, 64),
        (960, 240, 200),
        (480, 960, 67),
    ];
    let mut instances = Vec::with_capacity(raw.len());
    for &(s, l, k) in &raw {
        instances.push(crate::NoteInstance {
            start_length: [s as f32, (l as f32).max(1.0)],
            key_color: crate::pack_key_color(k, [1.0, 0.0, 0.0, 1.0]),
            border_width: 0,
        });
    }
    instances
}

/// 旧路径参考换算（与已删除的 `note_instances_to_miditrail` 同公式）。
fn manual_convert(instances: &[crate::NoteInstance]) -> Vec<MiditrailNoteGpu> {
    let mut manual = Vec::with_capacity(instances.len());
    for n in instances {
        let (key, rgb) = crate::unpack_key_color(n.key_color);
        let start = n.start_length[0].max(0.0) as u32;
        let end = start.saturating_add(n.start_length[1].max(1.0) as u32);
        manual.push(MiditrailNoteGpu {
            key: key as u32,
            start_tick: start,
            end_tick: end,
            color_packed: pack_color([rgb[0], rgb[1], rgb[2], 1.0]),
            track_idx: 0,
            velocity: 100,
            channel: 0,
            _padding: 0,
        });
    }
    manual
}

/// 快捷路径渲一帧并统计非黑像素（同一 encoder 内 render＋拷贝读回，一次 submit）。
fn render_shortcut_non_black(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    uniform: &MiditrailUniformGpu,
    instances: &[crate::NoteInstance],
) -> usize {
    let (width, height) = (uniform.frame_width, uniform.frame_height);
    let mut renderer_b = MiditrailRenderer::new(device);
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("miditrail_equiv_shortcut"),
    });
    renderer_b.render_from_instances(device, queue, &mut encoder, uniform, instances);
    let texture = renderer_b.output_texture().expect("渲染后应存在输出纹理");
    let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
    let padded = (width * 4).next_multiple_of(align);
    let staging = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("miditrail_equiv_staging"),
        contents: &vec![0u8; (padded * height) as usize],
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
    });
    encoder.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &staging,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded),
                rows_per_image: Some(height),
            },
        },
        wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
    );
    queue.submit(std::iter::once(encoder.finish()));
    let slice = staging.slice(..);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |r| {
        tx.send(r).expect("map_async 回调发送失败");
    });
    // 有界等待（禁止 timeout: None 无限阻塞）：超时由 recv_timeout 明确失败
    let _ = device.poll(wgpu::PollType::Wait {
        submission_index: None,
        timeout: Some(std::time::Duration::from_secs(30)),
    });
    rx.recv_timeout(std::time::Duration::from_secs(30))
        .expect("map_async 回调未收到")
        .expect("map_async 失败");
    let data = slice.get_mapped_range().expect("映射范围应有效");
    let mut shortcut_non_black = 0usize;
    for row in 0..height {
        let row_start = (row * padded) as usize;
        for col in 0..width {
            let idx = row_start + (col * 4) as usize;
            if data[idx] != 0 || data[idx + 1] != 0 || data[idx + 2] != 0 {
                shortcut_non_black += 1;
            }
        }
    }
    drop(data);
    staging.unmap();
    shortcut_non_black
}

/// 等价性：`render_from_instances` 与 `render(手动换算)` 输出像素一致。
///
/// 换算逻辑从 `note_instances_to_miditrail` 逐行搬迁，覆盖边界：
/// 起始音符/跨视口长音符/右边界音符/越界 key（下游跳过）。
#[test]
fn test_render_from_instances_matches_manual_convert() {
    let (device, queue) = crate::test_gpu::shared_device();

    let uniform = equivalence_uniform();
    let instances = equivalence_instances();
    let manual = manual_convert(&instances);

    let mut renderer_a = MiditrailRenderer::new(&device);
    let via_render =
        render_and_count_non_black(&device, &queue, &mut renderer_a, &uniform, &manual);

    // 独立 renderer 跑快捷路径（动画初始状态与 renderer_a 一致才可比）。
    let shortcut_non_black = render_shortcut_non_black(&device, &queue, &uniform, &instances);

    assert!(via_render > 0, "参考路径应渲染出可见内容");
    assert_eq!(
        shortcut_non_black, via_render,
        "render_from_instances 输出像素应与手动换算一致"
    );
}
