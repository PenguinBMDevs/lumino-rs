//! 钢琴瀑布流渲染器构造：创建管线与共享缓冲，纹理/实例缓冲按需懒建。

use lumino_gfx::GpuEpoch;
use wgpu;

use super::{KeyboardRenderer, pipelines};

impl KeyboardRenderer {
    /// 创建渲染器（键盘/音符/剔除/键色管线，及跨帧复用缓冲）
    ///
    /// `epoch`：创建时所属 GPU 代次（REND-019 PR-B 登记）。
    pub fn new(device: &wgpu::Device, epoch: GpuEpoch) -> Self {
        let (render, compute) = pipelines::create_render_and_compute_pipelines(device);
        let buffers = pipelines::create_shared_buffers(device);
        Self {
            render,
            compute,
            buffers,
            tex: None,
            tex_view: None,
            depth_tex: None,
            depth_view: None,
            last_w: 0,
            last_h: 0,
            last_count: 0,
            instance_buffer: None,
            inst_w: 0,
            inst_h: 0,
            inst_keys: 0,
            epoch,
        }
    }
}
