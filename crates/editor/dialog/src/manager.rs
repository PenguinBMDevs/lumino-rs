//! 对话框管理器
//!
//! 负责创建、管理和销毁对话框窗口。

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use lumino_core::BrushConfig;
use lumino_ui::state::root_state::DialogType;
use winit::window::WindowId;

use crate::window::DialogWindow;

// 子模块（按职责拆分，零逻辑变更）：
// - `lifecycle`：创建、分帧初始化、关闭与每帧更新
// - `cancel`：取消「排队 / 初始化中 / 已就绪」的指定类型对话框
// - `queries`：存在性/引用查询与状态同步
// - `forwarding`：协作与视频导出事件转发
mod cancel;
mod forwarding;
mod lifecycle;
mod midi_devices;
mod path_dialogs;
mod queries;
mod reconnect;

/// 压缩包多文件选择请求（MIDI-LOADER-001）
///
/// 独立窗口打开时注入的初始快照：压缩包路径用于确认后解压，条目完整名列表
/// 直接来自扫描结果的解码值（DECODE-002），顺序即提取匹配顺序。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchiveMidiSelectRequest {
    /// 压缩包路径
    pub archive_path: PathBuf,
    /// 条目完整名列表（压缩包内路径）
    pub entries: Vec<String>,
}

/// 等待创建的对话框配置
#[derive(Debug, Clone)]
pub struct PendingDialog {
    /// 待创建对话框的类型
    pub dialog_type: DialogType,
    /// LoadConfirm 的 pending path
    pub pending_path: Option<String>,
    /// LoadConfirm 的待显示文件大小（MB）
    pub pending_size_mb: Option<f64>,
    /// ProjectSettings 的窗口标题
    pub pending_title: Option<String>,
    /// BrushSettings 的待注入画刷配置（打开时种入对话框草稿）
    pub pending_brush_config: Option<BrushConfig>,
    /// ShapeDrawer 的待注入形状库目录
    pub shapes_dir: Option<PathBuf>,
    /// AutosaveRecover 的候选文件修改时间（本地化文本）
    pub pending_modified_at: Option<String>,
    /// MaterialDelete 的待删除素材下标与显示名（DRAW-045）
    pub pending_material_delete: Option<(usize, String)>,
    /// TempoMaxBpm 的当前上限（输入框预填；DRAW-045）
    pub pending_tempo_max_bpm: Option<f64>,
    /// PortSoundfontsUnsupported 的后端显示名与已配置端口数（REND-005）
    pub pending_port_soundfonts_unsupported: Option<(String, usize)>,
    /// ArchiveMidiSelect 的压缩包路径与候选条目列表（MIDI-LOADER-001）
    pub pending_archive_midi: Option<ArchiveMidiSelectRequest>,
}

/// 对话框管理器
///
/// 负责创建、管理和销毁对话框窗口。
pub struct DialogManager {
    /// 活跃的对话框窗口
    dialogs: HashMap<WindowId, DialogWindow>,
    /// 等待初始化的对话框配置
    pending_dialogs: Vec<PendingDialog>,
    /// 正在分帧初始化的对话框（已创建窗口与 GFX，但 UI 尚未就绪）
    /// 元组保存对应的 PendingDialog，阶段 3 需要其中的配置数据。
    initializing: Vec<(DialogWindow, PendingDialog)>,
    /// 已放在主窗口内嵌层里的对话框类型（Android 无多窗口）。
    ///
    /// 真正的 UI 状态在主窗口 `Host` 内；这里只做存在性查询的镜像，
    /// 让 `has_dialog_type` / `is_open_or_pending` 的调用方无需改签名。
    embedded_dialogs: Vec<DialogType>,
    /// 内嵌对话框的关闭请求，由 Runner 在下一帧消费。
    embedded_close_requests: Vec<DialogType>,
    /// 窗口归属集合：**已创建**的对话框窗口 id（无论 UI 是否就绪）。
    ///
    /// REF-001 P0-1：事件分派必须按「窗口归属」判定，而不是按 `dialogs` 的
    /// 「UI 是否就绪」判定。阶段 1/2 期间窗口已存在但不在 `dialogs` 里，
    /// 若此时它的 `Resized`/`Moved`/`CloseRequested` 落到主窗口分支，会：
    /// - 把对话框的物理尺寸/位置写进主窗口持久化状态（`window_manager.rs`
    ///   的 `storage.ui_state.w/h/x/y`）⇒ 主窗口下次启动套用对话框的尺寸；
    /// - 把该窗口事件喂进主窗口的 上一代 事件队列（光标/命中串台）；
    /// - `CloseRequested` 被当成主窗口关闭请求 ⇒ 关一个还在初始化的对话框会让整个应用退出。
    ///
    /// 认领点在阶段 1 建窗成功后（[`DialogManager::claim_window`]），释放点在
    /// [`DialogManager::close_dialog`] 与初始化失败清理路径。
    claimed_windows: HashSet<WindowId>,
}

impl Default for DialogManager {
    fn default() -> Self {
        Self::new()
    }
}
