//! CPU 渲染帧缓冲复用池（EXP-008 #160）。
//!
//! 导出线程的 CPU 渲染模式（计数器 / 数据曲线 / MidiConsole CPU）原先每帧
//! `vec![0u8; w*h*4]` 新分配整帧缓冲；写线程完成编码后把同一 `Vec<u8>` 归还到本池，
//! 导出线程下一帧直接取回复用，消除每帧整帧堆分配与零初始化峰值。
//!
//! GPU 出图路径仍使用渲染线程四槽读回环的回收通道（既有行为不变）。

use std::sync::{Arc, Mutex};

/// 池内最多保留的整帧缓冲数量：与四槽读回环池上限一致，防止异常堆积占用内存。
const MAX_FRAME_POOL_SIZE: usize = 8;

/// 跨线程共享的 CPU 帧缓冲池（导出线程取用，ffmpeg 写线程归还）。
#[derive(Clone)]
pub(super) struct CpuFramePool {
    buffers: Arc<Mutex<Vec<Vec<u8>>>>,
}

impl CpuFramePool {
    /// 创建空的帧缓冲池（首帧按需分配，之后由写线程归还复用）。
    pub(super) fn new() -> Self {
        Self {
            buffers: Arc::new(Mutex::new(Vec::new())),
        }
    }

    /// 取一个整帧缓冲，返回 `(buffer, first_use)`。
    ///
    /// - 优先从池中取回写线程归还的缓冲；`first_use == false` 表示该缓冲此前已被本导出任务
    ///   渲染过。
    /// - 池空或分辨率变化（长度不匹配）时新分配全零缓冲，`first_use == true`；计数器模式
    ///   据此在首次使用时整帧清黑一次。
    /// - `zero_recycled == true` 时把复用缓冲清零，保持旧 `vec![0u8; len]` 的初始内容语义
    ///   （数据曲线 / MidiConsole CPU 的透明混色与栅格化边缘依赖全零起点）；计数器模式传
    ///   `false`，保留旧帧带外黑底，由行带清除处理旧文本。
    pub(super) fn take_frame(&self, len: usize, zero_recycled: bool) -> (Vec<u8>, bool) {
        let recycled = self
            .buffers
            .lock()
            .ok()
            .and_then(|mut buffers| buffers.pop());
        match recycled {
            Some(mut buffer) if buffer.len() == len => {
                if zero_recycled {
                    buffer.fill(0);
                }
                (buffer, false)
            }
            Some(_) | None => (vec![0u8; len], true),
        }
    }

    /// 写线程归还已编码完的帧缓冲；池已满时直接丢弃，避免内存无界增长。
    pub(super) fn recycle(&self, buffer: Vec<u8>) {
        let Ok(mut buffers) = self.buffers.lock() else {
            return;
        };
        if buffers.len() < MAX_FRAME_POOL_SIZE {
            buffers.push(buffer);
        }
    }
}

impl Default for CpuFramePool {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 冷池首次取用返回全零缓冲且 `first_use == true`；归还后复用同一分配、`first_use == false`。
    #[test]
    fn test_take_frame_reuses_returned_allocation() {
        let pool = CpuFramePool::new();
        let (mut first, first_use) = pool.take_frame(64, true);
        assert!(first_use, "冷池首帧应标记首次使用");
        assert_eq!(first, vec![0u8; 64], "冷池缓冲应为全零");
        first.fill(7);
        let ptr = first.as_ptr();
        pool.recycle(first);

        let (second, second_use) = pool.take_frame(64, true);
        assert!(!second_use, "归还缓冲复用不应标记首次使用");
        assert_eq!(second.as_ptr(), ptr, "应复用同一块 Vec 分配");
        assert_eq!(second, vec![0u8; 64], "zero_recycled 应把复用缓冲清零");
    }

    /// 计数器模式：`zero_recycled == false` 保留旧帧带外黑底，仅首次使用标记为 true。
    #[test]
    fn test_counter_mode_keeps_existing_pixels_when_recycled() {
        let pool = CpuFramePool::new();
        let (mut first, first_use) = pool.take_frame(16, false);
        assert!(first_use);
        first.copy_from_slice(&[0, 0, 0, 255, 1, 2, 3, 255, 0, 0, 0, 255, 0, 0, 0, 255]);
        pool.recycle(first);

        let (second, second_use) = pool.take_frame(16, false);
        assert!(!second_use);
        assert_eq!(&second[..4], &[0, 0, 0, 255], "复用缓冲应保留旧黑底/内容");
        assert_eq!(&second[4..8], &[1, 2, 3, 255]);
    }

    /// 分辨率变化（长度不匹配）时丢弃旧缓冲并新分配全零，标记首次使用。
    #[test]
    fn test_take_frame_resize_allocates_fresh_zeroed_buffer() {
        let pool = CpuFramePool::new();
        let (old, _) = pool.take_frame(16, true);
        pool.recycle(old);
        let (new_buf, first_use) = pool.take_frame(32, false);
        assert!(first_use, "长度不匹配的新缓冲按首次使用处理");
        assert_eq!(new_buf, vec![0u8; 32]);
    }

    /// 池容量有上限：超出后归还的缓冲被丢弃，不会无界堆积。
    #[test]
    fn test_recycle_bounds_pool_size() {
        let pool = CpuFramePool::new();
        for _ in 0..(MAX_FRAME_POOL_SIZE + 4) {
            pool.recycle(vec![1u8; 8]);
        }
        let buffered = pool.buffers.lock().expect("池锁未 poison").len();
        assert_eq!(buffered, MAX_FRAME_POOL_SIZE);
    }
}
