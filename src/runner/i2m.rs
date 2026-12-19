//! 图片转 MIDI 后台转换服务（H-D1d）。
//!
//! 转换是 CPU 重活（解码 + 调色板聚类 + 抖动），从 `Root` 移到 Runner：
//! 本服务持有在飞通道、缓存键与取消位，线程只调用
//! [`run_conversion_cancellable`](lumino_ui::right_sidebar::run_conversion_cancellable)。

use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

use lumino_ui::right_sidebar::{ConvertResult, I2mCacheKey};
use lumino_ui::root::I2mConversionJob;

/// 在飞期间的轮询间隔（替代迁移前 Host 的逐帧轮询）。
pub(crate) const POLL_INTERVAL: Duration = Duration::from_millis(50);

/// 完成结果：缓存键 + 转换结果 + 本次任务共享的取消位。
pub(crate) type I2mFinished = (Option<I2mCacheKey>, ConvertResult, Arc<AtomicBool>);

/// 图片转 MIDI 在飞状态（Runner 唯一持有）。
#[derive(Debug, Default)]
pub(crate) struct I2mService {
    pending: Option<(
        Option<I2mCacheKey>,
        Receiver<ConvertResult>,
        Arc<AtomicBool>,
    )>,
}

impl I2mService {
    /// 启动转换；重复请求时丢弃旧任务（用户重新点「转换为 MIDI」）。
    pub(crate) fn start(&mut self, job: I2mConversionJob) {
        self.pending = None;
        let I2mConversionJob {
            path,
            config,
            cache_key,
            cancel,
        } = job;
        let (tx, rx) = mpsc::channel();
        let thread_cancel = Arc::clone(&cancel);
        std::thread::spawn(move || {
            let result = lumino_ui::right_sidebar::run_conversion_cancellable(
                &path,
                &config,
                &thread_cancel,
            );
            let _ = tx.send(result);
        });
        self.pending = Some((cache_key, rx, cancel));
    }

    /// 收割结果；没有完成项时返回 `None`。
    ///
    /// 线程断开按失败收尾（`Err`），让 Root 退出转换态而不是永久卡住。
    pub(crate) fn try_finish(&mut self) -> Option<I2mFinished> {
        let (key, receiver, cancel) = self.pending.as_ref()?;
        let key = key.clone();
        let cancel = Arc::clone(cancel);
        match receiver.try_recv() {
            Ok(result) => {
                self.pending = None;
                Some((key, result, cancel))
            }
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => {
                tracing::warn!("图片转 MIDI 线程异常断开");
                self.pending = None;
                Some((key, Err("图片转 MIDI 线程异常断开".to_string()), cancel))
            }
        }
    }

    /// 下一个需要唤醒轮询的时刻（在飞时为 `now + 50ms`）。
    pub(crate) fn next_wake(&self, now: Instant) -> Option<Instant> {
        self.pending.is_some().then(|| now + POLL_INTERVAL)
    }
}

#[cfg(test)]
mod tests {
    use super::{I2mService, POLL_INTERVAL};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Instant;

    /// 结果回传后清空在飞状态。
    #[test]
    fn try_finish_collects_result() {
        let mut service = I2mService::default();
        let (tx, rx) = std::sync::mpsc::channel();
        service.pending = Some((None, rx, Arc::new(AtomicBool::new(false))));
        tx.send(Err("boom".to_string())).expect("发送转换结果");

        let (key, result, cancel) = service.try_finish().expect("应收割到结果");
        assert!(key.is_none());
        assert!(result.is_err());
        assert!(!cancel.load(Ordering::Relaxed), "返回旗标应仍为未取消");
        assert!(service.pending.is_none());
        assert!(service.next_wake(Instant::now()).is_none());
    }

    /// 未完成时继续等待，并按 50ms 唤醒。
    #[test]
    fn empty_channel_keeps_waiting() {
        let mut service = I2mService::default();
        let (_tx, rx) = std::sync::mpsc::channel();
        service.pending = Some((None, rx, Arc::new(AtomicBool::new(false))));
        let now = Instant::now();

        assert!(service.try_finish().is_none());
        assert_eq!(service.next_wake(now), Some(now + POLL_INTERVAL));
    }

    /// 线程断开：按失败收尾，Root 能退出转换态。
    #[test]
    fn disconnected_thread_reports_failure() {
        let mut service = I2mService::default();
        let (tx, rx) = std::sync::mpsc::channel();
        service.pending = Some((None, rx, Arc::new(AtomicBool::new(false))));
        drop(tx);

        let (_, result, cancel) = service.try_finish().expect("断开也应收割");
        assert!(result.is_err());
        assert!(!cancel.load(Ordering::Relaxed), "断开不改变取消位");
        assert!(service.pending.is_none());
    }
}
