//! 后台任务的排队状态。
//!
//! 这一组字段的共同点：`Root` 只负责入队 / 取走，真正的执行在后台
//! Runner 线程。它们与文档、视图状态无关，因此从 `Root` 拆成独立类型，
//! 避免 `Root` 继续膨胀成「什么都装」的容器。

use super::{I2mConversionJob, MaterialRequests, MidiScanRequests, file_dialog};

/// 后台任务的排队状态。
#[derive(Default)]
pub(crate) struct BackgroundJobs {
    /// 待执行的图片转 MIDI 转换（H-D1d：Root 只排队，Runner 起线程）
    pub(crate) i2m_request: Option<I2mConversionJob>,
    /// 待执行的素材后台任务（H-D1c：Root 只置位，Runner 后台扫描/导入）
    pub(crate) material_requests: MaterialRequests,
    /// 待执行的素材文件操作队列（H-D1c2：重命名/删除，Runner 后台线程执行）
    pub(crate) material_file_ops: Vec<crate::right_sidebar::MaterialFileOp>,
    /// 待执行的 MIDI 设备枚举请求（H-D1a：Root 只置位，Runner 后台枚举）
    pub(crate) midi_scan_requests: MidiScanRequests,
    /// 后台文件对话框任务队列（H-D1b：Root 只排队，Runner 起线程并注入结果）
    pub(crate) pending_path_dialog_jobs: Vec<file_dialog::PathDialogJob>,
    /// 图片转 MIDI 转换前的工具，√ 写入成功后还原
    pub(crate) i2m_restore_tool: Option<lumino_message::Tool>,
}
