//! 素材后台任务服务（H-D1c）。
//!
//! 扫描要遍历用户素材目录并解析每个 `.lmmaterial`；导入要打开原生对话框、
//! 校验并复制文件。两者都是阻塞 IO，从 `Root` 移到 Runner：本服务持有两个
//! 在飞通道，线程只执行 [`scan_materials`] / [`import_material_from_dialog`]。
//!
//! 素材 UI 只在主窗，结果无需按窗口路由。

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

use lumino_ui::right_sidebar::{
    MaterialEntry, MaterialFileOp, MaterialFileOutcome, MaterialImportOutcome,
    execute_material_file_op, import_material_from_dialog, scan_materials,
};

/// 在飞期间的轮询间隔（替代迁移前 Host 的每帧轮询）。
pub(crate) const POLL_INTERVAL: Duration = Duration::from_millis(50);

/// 一轮收割得到的素材结果；三个字段独立。
#[derive(Debug, Default)]
pub(crate) struct MaterialResults {
    pub(crate) entries: Option<Vec<MaterialEntry>>,
    pub(crate) import: Option<MaterialImportOutcome>,
    pub(crate) file_op: Option<MaterialFileOutcome>,
}

/// 素材扫描 / 导入在飞状态（Runner 唯一持有）。
#[derive(Debug, Default)]
pub(crate) struct MaterialService {
    pending_scan: Option<Receiver<Vec<MaterialEntry>>>,
    pending_import: Option<Receiver<MaterialImportOutcome>>,
    /// 待执行的素材文件操作（重命名 / 删除），按用户操作顺序串行执行
    file_queue: std::collections::VecDeque<MaterialFileOp>,
    /// 当前在飞的文件操作
    active_file: Option<Receiver<MaterialFileOutcome>>,
}

impl MaterialService {
    /// 启动素材扫描；重新请求时丢弃旧任务（与迁移前覆盖接收端一致）。
    pub(crate) fn start_scan(&mut self, user_dir: PathBuf) {
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let entries = scan_materials(&user_dir);
            let _ = tx.send(entries);
        });
        self.pending_scan = Some(rx);
    }

    /// 启动素材导入；重复触发时丢弃旧任务（用户重新打开对话框）。
    pub(crate) fn start_import(&mut self, user_dir: PathBuf) {
        self.pending_import = None;
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let outcome = import_material_from_dialog(&user_dir);
            let _ = tx.send(outcome);
        });
        self.pending_import = Some(rx);
    }

    /// 排队一次素材文件操作（重命名 / 删除）。
    pub(crate) fn enqueue_file_op(&mut self, op: MaterialFileOp) {
        self.file_queue.push_back(op);
    }

    /// 若没有在飞操作，启动队首任务；一次只跑一个，保持用户操作顺序。
    pub(crate) fn start_next_file_op(&mut self) {
        if self.active_file.is_some() {
            return;
        }
        let Some(op) = self.file_queue.pop_front() else {
            return;
        };
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(execute_material_file_op(op));
        });
        self.active_file = Some(rx);
    }

    /// 收割已完成的结果；没有完成项时返回 `None`。
    ///
    /// 线程断开按「空列表 / 取消」收尾并清空槽位——迁移前的轮询会永远停在
    /// 在途状态（spinner 不灭），这里顺手修掉。
    pub(crate) fn try_finish(&mut self) -> Option<MaterialResults> {
        let entries = take_result(&mut self.pending_scan, "素材扫描", Vec::new());
        let import = take_result(
            &mut self.pending_import,
            "素材导入",
            MaterialImportOutcome::Cancelled,
        );
        let file_op = finish_file_op(&mut self.active_file);
        if entries.is_none() && import.is_none() && file_op.is_none() {
            return None;
        }
        Some(MaterialResults {
            entries,
            import,
            file_op,
        })
    }

    /// 下一个需要唤醒轮询的时刻（在飞时为 `now + 50ms`）。
    pub(crate) fn next_wake(&self, now: Instant) -> Option<Instant> {
        let busy = self.pending_scan.is_some()
            || self.pending_import.is_some()
            || self.active_file.is_some()
            || !self.file_queue.is_empty();
        busy.then(|| now + POLL_INTERVAL)
    }
}

/// 收割在飞的文件操作：空 → 继续等，断开 → 报线程异常。
fn finish_file_op(slot: &mut Option<Receiver<MaterialFileOutcome>>) -> Option<MaterialFileOutcome> {
    let receiver = slot.as_ref()?;
    match receiver.try_recv() {
        Ok(outcome) => {
            *slot = None;
            Some(outcome)
        }
        Err(TryRecvError::Empty) => None,
        Err(TryRecvError::Disconnected) => {
            tracing::warn!("素材文件操作线程异常断开");
            *slot = None;
            Some(MaterialFileOutcome::UnexpectedFailure(
                "后台线程异常断开".to_string(),
            ))
        }
    }
}

/// 尝试取一轮结果：空 → 继续等，断开 → 用 `fallback` 收尾。
fn take_result<T>(slot: &mut Option<Receiver<T>>, label: &str, fallback: T) -> Option<T> {
    let receiver = slot.as_ref()?;
    match receiver.try_recv() {
        Ok(value) => {
            *slot = None;
            Some(value)
        }
        Err(TryRecvError::Empty) => None,
        Err(TryRecvError::Disconnected) => {
            tracing::warn!("{label}线程异常断开，按默认结果收尾");
            *slot = None;
            Some(fallback)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{MaterialResults, MaterialService, POLL_INTERVAL};
    use lumino_ui::right_sidebar::{
        MaterialEntry, MaterialFileOp, MaterialFileOutcome, MaterialImportOutcome,
    };
    use std::path::PathBuf;
    use std::time::{Duration, Instant};

    /// 等待至少一轮结果（后台线程调度有延迟）。
    fn wait_results(service: &mut MaterialService) -> Option<MaterialResults> {
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            let results = service.try_finish();
            if results.is_some() || Instant::now() >= deadline {
                return results;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// 扫描结果回传后清空在飞状态。
    #[test]
    fn try_finish_collects_scan_entries() {
        let mut service = MaterialService::default();
        let (tx, rx) = std::sync::mpsc::channel();
        service.pending_scan = Some(rx);
        tx.send(vec![MaterialEntry::user(PathBuf::from("a.lmmaterial"))])
            .expect("发送扫描结果");

        let results = service.try_finish().expect("应收割到结果");
        assert_eq!(results.entries.expect("应有扫描结果").len(), 1);
        assert!(results.import.is_none());
        assert!(service.pending_scan.is_none());
        assert!(service.next_wake(Instant::now()).is_none());
    }

    /// 导入结果回传。
    #[test]
    fn try_finish_collects_import_outcome() {
        let mut service = MaterialService::default();
        let (tx, rx) = std::sync::mpsc::channel();
        service.pending_import = Some(rx);
        tx.send(MaterialImportOutcome::Imported)
            .expect("发送导入结果");

        let results = service.try_finish().expect("应收割到结果");
        assert!(matches!(
            results.import,
            Some(MaterialImportOutcome::Imported)
        ));
        assert!(service.pending_import.is_none());
    }

    /// 未就绪时继续等待，并按 50ms 唤醒。
    #[test]
    fn empty_channels_keep_waiting() {
        let mut service = MaterialService::default();
        let (_tx, rx) = std::sync::mpsc::channel();
        service.pending_scan = Some(rx);
        let now = Instant::now();

        assert!(service.try_finish().is_none());
        assert_eq!(service.next_wake(now), Some(now + POLL_INTERVAL));
    }

    /// 文件操作按队列串行执行：第一个完成后才启动第二个。
    #[test]
    fn file_ops_run_one_at_a_time() {
        let dir = std::env::temp_dir().join(format!(
            "lumino_material_svc_{}_{}",
            std::process::id(),
            Instant::now().elapsed().as_nanos()
        ));
        std::fs::create_dir_all(&dir).expect("创建临时目录");
        let first = dir.join("a.lmmaterial");
        let second = dir.join("b.lmmaterial");
        std::fs::write(&first, b"a").expect("写临时文件");
        std::fs::write(&second, b"b").expect("写临时文件");

        let mut service = MaterialService::default();
        service.enqueue_file_op(MaterialFileOp::Delete {
            path: first.clone(),
        });
        service.enqueue_file_op(MaterialFileOp::Delete {
            path: second.clone(),
        });
        service.start_next_file_op();

        let results = wait_results(&mut service).expect("第一个操作应完成");
        assert!(matches!(
            results.file_op,
            Some(MaterialFileOutcome::Deleted)
        ));
        assert!(!first.exists(), "第一个文件应已删除");
        assert!(second.exists(), "第二个操作应仍在排队，未执行");

        service.start_next_file_op();
        let results = wait_results(&mut service).expect("第二个操作应完成");
        assert!(matches!(
            results.file_op,
            Some(MaterialFileOutcome::Deleted)
        ));
        assert!(!second.exists(), "第二个文件应已删除");

        let _ = std::fs::remove_dir(&dir);
    }

    /// 线程断开：扫描按空列表、导入按取消收尾，不留在途状态。
    #[test]
    fn disconnected_threads_finish_with_fallback() {
        let mut service = MaterialService::default();
        let (scan_tx, scan_rx) = std::sync::mpsc::channel::<Vec<MaterialEntry>>();
        let (import_tx, import_rx) = std::sync::mpsc::channel::<MaterialImportOutcome>();
        service.pending_scan = Some(scan_rx);
        service.pending_import = Some(import_rx);
        drop(scan_tx);
        drop(import_tx);

        let results = service.try_finish().expect("断开也应收割");
        assert!(results.entries.expect("扫描应按空列表收尾").is_empty());
        assert!(matches!(
            results.import,
            Some(MaterialImportOutcome::Cancelled)
        ));
        assert!(service.next_wake(Instant::now()).is_none());
    }
}
