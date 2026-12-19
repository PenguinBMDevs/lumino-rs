//! 视频导出风格共用的收尾逻辑。
//!
//! 三种风格（钢琴卷帘 / 瀑布流 / MIDITrail）的差异在「画什么」，
//! 读回段完全相同：尺寸对齐 → 背压读最早帧 → copy 到 staging 并提交
//! → 非阻塞读回。这里只保留这份公共实现与瀑布流分桶索引换算。

use super::readback::ExportPipeline;
use crate::NoteInstance;
use crate::render_thread::commands::{FrameSender, VideoFrameMessage};

/// 从权威 `note_instances` 换算瀑布流分桶偏移表（派生索引，可忽略）。
///
/// 调用方须保证输入已按 (key, start) 有序（`sort_visible_notes` 语义），
/// 输出 `offsets[k]` = 第一个 `key >= k` 的音符索引，满足 shader 桶内二分前提。
/// 音符本体零拷贝——shader 直接读共享缓冲，本表是唯一的每帧派生数据。
pub(crate) fn note_instances_to_key_offsets(notes: &[NoteInstance], key_count: usize) -> Vec<u32> {
    let key_count = key_count.max(1);
    let mut counts = vec![0u32; key_count];
    for n in notes {
        let (key, _) = crate::unpack_key_color(n.key_color);
        // 不变式：瀑布流生产侧已按 key_count 过滤（见 render_params/waterfall.rs），
        // 共享缓冲内不应出现越界 key，否则分桶边界错位。
        debug_assert!(
            (key as usize) < key_count,
            "共享缓冲含越界 key {key}（key_count={key_count}）"
        );
        if (key as usize) < key_count {
            counts[key as usize] += 1;
        }
    }
    let mut offsets = vec![0u32; key_count + 1];
    for k in 0..key_count {
        offsets[k + 1] = offsets[k] + counts[k];
    }
    offsets
}

/// 导出管线收尾：尺寸对齐 → 背压读最早帧 → copy 离屏纹理到 staging 并提交 → 非阻塞读回。
///
/// 三种风格共用；差异仅在日志标签与是否携带钢琴卷帘键色。
/// 调用方须保证 `encoder` 内已写入目标纹理的渲染命令。
pub(crate) fn copy_texture_and_drain(input: CopyDrainInput<'_>) {
    let CopyDrainInput {
        pipeline,
        tx,
        encoder,
        texture,
        queue,
        width,
        height,
        label,
        key_colors,
    } = input;
    pipeline.ensure_size(width, height);
    // GPU 背压：staging ring 满时阻塞等最早一帧读完（该耗时是纯粹的 GPU/读回等待）
    crate::profiling::tracy_zone!("gfx.export.wait_slot", {
        while !pipeline.can_write() {
            let (data, key_colors) = pipeline.wait_read();
            if tx.0.send(VideoFrameMessage { data, key_colors }).is_err() {
                tracing::warn!("{label}帧发送失败：Runner 通道已关闭");
                return;
            }
        }
    });
    // copy 离屏纹理到 staging buffer + submit + map_async（非阻塞，立即返回）
    // 键色（钢琴卷帘）随当前帧写入 staging 槽，读回时同槽取出，保证乱序流水线不串帧。
    crate::profiling::tracy_zone!("gfx.export.copy_submit", {
        pipeline.copy_and_submit(encoder, texture, queue, key_colors);
    });
    // 尝试非阻塞读回已就绪的帧（流水线推进，不阻塞下一帧渲染）
    crate::profiling::tracy_zone!("gfx.export.try_read", {
        while let Some((data, key_colors)) = pipeline.try_read() {
            if tx.0.send(VideoFrameMessage { data, key_colors }).is_err() {
                tracing::warn!("{label}帧发送失败：Runner 通道已关闭");
                return;
            }
        }
    });
}

/// `copy_texture_and_drain` 入参（替代多个位置参数，消除 `too_many_arguments`）
pub(crate) struct CopyDrainInput<'a> {
    pub pipeline: &'a mut ExportPipeline,
    pub tx: &'a FrameSender,
    pub encoder: wgpu::CommandEncoder,
    pub texture: &'a wgpu::Texture,
    pub queue: &'a wgpu::Queue,
    pub width: u32,
    pub height: u32,
    pub label: &'static str,
    /// 钢琴卷帘活跃键色（128 键 × RGBA）；瀑布流 / MIDITrail 传 `None`。
    pub key_colors: Option<[u8; 1024]>,
}
