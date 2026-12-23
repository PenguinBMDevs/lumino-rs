//! Root 状态同步方法
//!
//! 云存储 UI 状态同步（主窗口 ↔ 对话框）、编辑器引用获取与非阻塞播放帧拉取。
//! 素材扫描请求已迁到 `root/material_tasks.rs`（H-D1c）。

use crate::editor;
use crate::root::Root;

impl Root {
    /// 从另一个 Root 同步云存储 UI 状态（用于对话框窗口同步主窗口状态）。
    ///
    /// 云存储的**唯一数据源**是主窗口 Root：连接快照/目录列表/结果提示均由
    /// runner 注入主窗口；对话框（连接/浏览/提醒/设置）打开时及状态变化后
    /// 通过本方法拉取最新快照，保证"已连接设备"在设置面板与文件浏览器中可见。
    pub fn sync_cloud_state_from(&mut self, other: &Root) {
        self.cloud = other.cloud.clone();
        // 设置面板云管理页（连接列表 + 断连提醒标志）
        self.settings.cloud.connections = other.settings.cloud.connections.clone();
        self.settings.cloud.alert = other.settings.cloud.alert.clone();
    }

    /// 从另一个 Root 同步云存储**共享快照**（运行期广播用）。
    ///
    /// 与 `sync_cloud_state_from`（完整拷贝，对话框首次打开时回显）不同，
    /// 本方法**排除连接表单字段**（协议/名称/地址/端口/用户名/密码/连接中/
    /// 错误）与本地编辑字段（新建文件夹输入），避免用户正在输入时被后台
    /// 状态广播覆盖。浏览数据（设备/导航/列表）由事件回传保持主窗口与
    /// 对话框一致后同步，保存模式切换目录不会弹回根目录。
    pub fn sync_cloud_snapshot_from(&mut self, other: &Root) {
        self.cloud.connections = other.cloud.connections.clone();
        self.cloud.alert_message = other.cloud.alert_message.clone();
        self.cloud.selected_id = other.cloud.selected_id.clone();
        self.cloud.current_path = other.cloud.current_path.clone();
        self.cloud.entries = other.cloud.entries.clone();
        self.cloud.busy = other.cloud.busy;
        self.cloud.notice = other.cloud.notice.clone();
        self.cloud.filter = other.cloud.filter.clone();
        self.cloud.save_mode = other.cloud.save_mode;
        // 设置面板云管理页（连接列表 + 断连提醒标志）
        self.settings.cloud.connections = other.settings.cloud.connections.clone();
        self.settings.cloud.alert = other.settings.cloud.alert.clone();
    }

    /// 从主窗口同步 MIDI 设备状态（设置对话框独立 Root 的输入 API 注入）。
    ///
    /// 设置窗没有自己的 `MidiManager`：不注入输入 API 就无法枚举设备，页面
    /// 永远显示「无可用设备」；不复制已扫描列表则主窗刚录过音的设备选择也会丢。
    /// 只同步设备相关字段，不覆盖对话框内其它正在编辑的设置。
    pub fn sync_midi_state_from(&mut self, other: &Root) {
        self.midi.api = other.midi.api.clone();
        self.settings.midi.devices = other.settings.midi.devices.clone();
        self.settings.midi.selected_device = other.settings.midi.selected_device;
        self.settings.midi.winmm_outputs = other.settings.midi.winmm_outputs.clone();
        self.settings.midi.selected_winmm_output = other.settings.midi.selected_winmm_output;
    }

    /// 获取编辑器引用
    pub fn editor_ref(&self) -> &editor::Editor {
        &self.editor
    }

    /// 更新播放状态（应在主循环中定期调用）
    ///
    /// 状态切换（Pause/Stop/自动停止）仍以播放线程快照 `last_frame` 为准；
    /// 播放位置则直接读取播放器实时时钟，避免被播放线程的重计算节奏拖慢。
    pub fn update_playback(&mut self) -> Option<f32> {
        if let Some(manager) = &self.playback.manager {
            // 读取 `last_frame` 缓存（而非消费有界通道 `try_recv_frame`）：
            // 播放中每秒推送上百帧，有界通道（容量 8）极易饱和，状态切换
            // （Pause/Stop/自动停止）帧在 `try_send` 满时会被丢弃，导致 UI 永远
            // 收不到「已暂停/已停止」信号、按钮卡在「播放中」。`last_frame` 缓存
            // 每次推送都会写入，永不丢帧，是播放状态唯一可靠的真相源。
            let frame = manager.last_frame()?;
            // 仅在此处做「自动停止」复位；Play/Pause/Stop 的意图状态由命令侧同步设置，
            // 不能用旧的 Playing 帧翻回 `is_playing`（见既有竞态说明）。
            if frame.state == crate::playback::PlaybackState::Stopped {
                self.toolbar.is_playing = false;
            }
            // 播放中/暂停中读取播放器实时时钟，而不是只读播放线程快照 `frame.tick`。
            //
            // 播放线程在密集 MIDI 下 `PlaybackEngine::update()` 可能单次耗时数百毫秒，
            // 快照帧速率随之降到几 Hz；若 UI 进度只跟快照，瀑布流/播放头 0.3s 才跳一次，
            // 观感卡顿（UI 本身仍 60fps）。`Playback::current_tick()` 按墙钟计算且只在
            // 读取起止短暂持锁，每帧读取即可得到连续平滑的播放位置。
            Some(manager.current_tick())
        } else {
            None
        }
    }
}
