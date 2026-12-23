//! 钢琴瀑布流 compute 调度：按轨计数 → 前缀和 → 按轨升序填充可见索引 → 键色写入。

use wgpu::util::DeviceExt;

use super::{KeyboardRenderer, WORKGROUP_SIZE};

/// 单次 dispatch 的工作群组上限（WebGPU `dispatchWorkgroups` 每维上限）。
const MAX_WORKGROUPS_PER_DIM: u32 = 65535;

/// 构造分块调度偏移 uniform（16 字节）。
fn offset_uniform(device: &wgpu::Device, label: &str, offset: u32) -> wgpu::Buffer {
    let mut bytes = [0u8; 16];
    bytes[..4].copy_from_slice(&offset.to_le_bytes());
    device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some(label),
        contents: &bytes,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
    })
}

impl KeyboardRenderer {
    /// COUNT：可见音符按轨计数 + 同键活跃最大起点。
    pub(super) fn dispatch_count(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        note_data: Option<&(wgpu::Buffer, u32)>,
    ) {
        let Some((buf, count)) = note_data else {
            return;
        };
        if *count == 0 {
            return;
        }
        let buffers = &self.buffers;
        let total_wg = count.div_ceil(WORKGROUP_SIZE);
        let mut cp = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("piano_waterfall_count_pass"),
            timestamp_writes: None,
        });
        cp.set_pipeline(&self.compute.count.pipeline);
        let mut dispatched = 0u32;
        while dispatched < total_wg {
            let wg_count = (total_wg - dispatched).min(MAX_WORKGROUPS_PER_DIM);
            let offset = offset_uniform(
                device,
                "piano_waterfall_count_offset",
                dispatched * WORKGROUP_SIZE,
            );
            let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("piano_waterfall_count_bg"),
                layout: &self.compute.count.bgl,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: buf.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: buffers.uniform_white.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: buffers.track_counts.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: buffers.key_max_start.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 4,
                        resource: offset.as_entire_binding(),
                    },
                ],
            });
            cp.set_bind_group(0, &bg, &[]);
            cp.dispatch_workgroups(wg_count, 1, 1);
            dispatched += wg_count;
        }
    }

    /// PREFIX：65536 轨计数互斥前缀和 + 写间接绘制 / 键色调度参数。
    pub(super) fn dispatch_prefix(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
    ) {
        let buffers = &self.buffers;
        let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("piano_waterfall_prefix_bg"),
            layout: &self.compute.prefix.bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: buffers.track_counts.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: buffers.draw_args.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: buffers.keycolor_args.as_entire_binding(),
                },
            ],
        });
        let mut cp = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("piano_waterfall_prefix_pass"),
            timestamp_writes: None,
        });
        cp.set_pipeline(&self.compute.prefix.pipeline);
        cp.set_bind_group(0, &bg, &[]);
        cp.dispatch_workgroups(1, 1, 1);
    }

    /// FILL：按轨升序分段填充可见索引 + 并列最大起点取最高轨。
    pub(super) fn dispatch_fill(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        note_data: Option<&(wgpu::Buffer, u32)>,
    ) {
        let Some((buf, count)) = note_data else {
            return;
        };
        if *count == 0 {
            return;
        }
        let buffers = &self.buffers;
        let total_wg = count.div_ceil(WORKGROUP_SIZE);
        let mut cp = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("piano_waterfall_fill_pass"),
            timestamp_writes: None,
        });
        cp.set_pipeline(&self.compute.fill.pipeline);
        let mut dispatched = 0u32;
        while dispatched < total_wg {
            let wg_count = (total_wg - dispatched).min(MAX_WORKGROUPS_PER_DIM);
            let offset = offset_uniform(
                device,
                "piano_waterfall_fill_offset",
                dispatched * WORKGROUP_SIZE,
            );
            let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("piano_waterfall_fill_bg"),
                layout: &self.compute.fill.bgl,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: buf.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: buffers.uniform_white.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: buffers.visible_indices.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: buffers.track_counts.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 4,
                        resource: buffers.key_max_start.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 5,
                        resource: buffers.key_max_track.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 6,
                        resource: offset.as_entire_binding(),
                    },
                ],
            });
            cp.set_bind_group(0, &bg, &[]);
            cp.dispatch_workgroups(wg_count, 1, 1);
            dispatched += wg_count;
        }
    }

    /// KEYCOLOR：仅遍历可见索引，写入 PFA 优先级胜者的键色。
    pub(super) fn dispatch_keycolor(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        note_data: Option<&(wgpu::Buffer, u32)>,
    ) {
        let Some((buf, count)) = note_data else {
            return;
        };
        if *count == 0 {
            return;
        }
        let buffers = &self.buffers;
        let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("piano_waterfall_keycolor_bg"),
            layout: &self.compute.keycolor.bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: buffers.uniform_white.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: buffers.visible_indices.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: buffers.key_colors.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: buffers.key_max_start.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: buffers.key_max_track.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 6,
                    resource: buffers.draw_args.as_entire_binding(),
                },
            ],
        });
        let mut cp = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("piano_waterfall_keycolor_pass"),
            timestamp_writes: None,
        });
        cp.set_pipeline(&self.compute.keycolor.pipeline);
        cp.set_bind_group(0, &bg, &[]);
        cp.dispatch_workgroups_indirect(&buffers.keycolor_args, 0);
    }
}
