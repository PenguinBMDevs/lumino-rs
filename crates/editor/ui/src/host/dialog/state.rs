//! Host 对话框门面 — 只剩窗口宿主自己的状态与消息路由
//!
//! H-B1 把纯转发、查询和带逻辑的状态变更按「状态与行为归属」迁到 `Root`；
//! 这里仅保留无法下沉的两类：
//! - 设置对话框打开时的热插拔节流时刻（`last_midi_devices_scan` 是 Host 字段）；
//! - BPM 上限 / 进度这类必须走消息路由的入口。

use crate::host::Host;
use crate::message;

impl Host {
    /// 设置设置对话框是否打开（用于独立对话框窗口）
    pub fn set_settings_dialog_open(&mut self, open: bool) {
        self.root
            .set_dialog_open(crate::state::root_state::DialogType::Settings, open);
        if open {
            // 打开时已主动扫描一次；从这一刻起算热插拔自动刷新的节流窗口。
            self.last_midi_devices_scan = Some(std::time::Instant::now());
        }
        self.ui_dirty = true;
        self.window_ctx.window.request_redraw();
    }

    /// 应用自定义 BPM 上限（路由到设置处理器：更新面板生效值与 Tempo 面板上限）
    pub fn apply_tempo_max_bpm(&mut self, bpm: f64) {
        self.route_message(message::Message::Settings(
            crate::settings::Event::TempoMaxBpmChanged(bpm),
        ));
        self.ui_dirty = true;
        self.window_ctx.window.request_redraw();
    }

    /// 更新进度
    pub fn update_progress(&mut self, progress: Option<(String, f64)>) {
        self.route_message(message::Message::Progress(progress));
        self.ui_dirty = true;
        self.window_ctx.window.request_redraw();
    }
}
