//! 后台任务的请求触发与结果注入（H-D1a / H-D1b）。
//!
//! 枚举与原生对话框由 Runner 的后台线程执行：`Root` 只置请求位 / 排队任务，
//! Runner 每帧读取主窗与所有对话框的请求，完成后调用本文件的 `apply_*` /
//! `complete_*` 注入本窗口。这里只剩「什么时候请求」与「结果写回后是否重绘」，
//! 不再持有线程与 `Receiver`。
//!
//! 事件循环是 `ControlFlow::Wait`：不安排定时重绘，扫描完成和 MIDI 输入都会停在
//! 「状态已变、画面没变」。结果注入由 Runner 的 `request_redraw` 唤醒，本文件只保留
//! 录制输入的轮询与设置页热插拔节流。

use std::time::{Duration, Instant};

use super::{Host, invalidate};

impl Host {
    /// 注入 MIDI 输入设备枚举结果（Runner 扫描完成后调用）。
    ///
    /// 写入本窗口 `Root` 的设备快照；值变化才置脏并请求重绘。
    pub fn apply_midi_devices(&mut self, devices: Vec<(u32, String)>) {
        if self.root.apply_midi_devices(devices) {
            invalidate(self);
        }
    }

    /// 注入 WinMM 播表（输出设备）枚举结果（Runner 扫描完成后调用）。
    ///
    /// 写入本窗口 `Root` 的播表快照；值变化才置脏并请求重绘。
    pub fn apply_winmm_outputs(&mut self, list: Vec<(u32, String)>) {
        if self.root.apply_winmm_outputs(list) {
            invalidate(self);
        }
    }

    /// 注入路径对话框结果（Runner 后台线程完成后调用）。
    ///
    /// `None` 表示用户取消或线程异常断开，保持原值；写回路径时置脏并请求重绘。
    pub fn complete_path_dialog(
        &mut self,
        task: crate::root::PathDialogTask,
        path: Option<std::path::PathBuf>,
    ) {
        if self.root.complete_path_dialog(task, path) {
            invalidate(self);
        }
    }

    /// 注入素材扫描结果（Runner 后台扫描完成后调用）。
    pub fn apply_material_entries(&mut self, entries: Vec<crate::right_sidebar::MaterialEntry>) {
        self.root.apply_material_entries(entries);
        invalidate(self);
    }

    /// 注入素材导入结果（Runner 后台流程完成后调用）。
    pub fn apply_material_import_outcome(
        &mut self,
        outcome: crate::right_sidebar::MaterialImportOutcome,
    ) {
        self.root.apply_material_import_outcome(outcome);
        invalidate(self);
    }

    /// 注入素材文件操作结果（重命名 / 删除，Runner 后台线程完成后调用）。
    pub fn apply_material_file_outcome(
        &mut self,
        outcome: crate::right_sidebar::MaterialFileOutcome,
    ) {
        self.root.apply_material_file_outcome(outcome);
        invalidate(self);
    }

    /// 注入图片转 MIDI 结果（Runner 后台转换完成后调用）。
    pub fn apply_i2m_result(
        &mut self,
        cache_key: Option<crate::right_sidebar::I2mCacheKey>,
        result: crate::right_sidebar::ConvertResult,
    ) {
        self.root.apply_i2m_result(cache_key, result);
        invalidate(self);
    }

    /// 注入图片转 MIDI 结果；任务已取消时由 Root 丢弃。
    pub fn apply_i2m_result_if_current(
        &mut self,
        cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
        cache_key: Option<crate::right_sidebar::I2mCacheKey>,
        result: crate::right_sidebar::ConvertResult,
    ) {
        self.root
            .apply_i2m_result_if_current(cancel, cache_key, result);
        invalidate(self);
    }

    /// 录制期主动消费 MIDI 输入并驱动重绘。
    ///
    /// 输入来自 midir 回调线程，不会产生窗口事件；不在这里持续调度，
    /// 用户不移动鼠标时音符就不会实时出现在卷帘上（原「点了录制没反应」根因之一）。
    pub(super) fn poll_recording_input(&mut self) {
        self.root.poll_midi_input();
        if self.root.recording.is_recording {
            self.schedule_redraw_at(Instant::now() + Duration::from_millis(16));
        }
    }

    /// 设置窗音频页的热插拔自动刷新（3 秒节流，仅设置窗口生效）。
    ///
    /// 用户插拔 MIDI 键盘不会产生窗口事件；这里在音频页可见期间周期发起枚举请求，
    /// 让「无可用设备」自动变成新设备。枚举由 Runner 在后台线程执行，本函数只置位；
    /// 只在该页可见时运行。
    pub(super) fn maintain_settings_device_scan(&mut self) {
        if self.root.state.dialogs.dialog_type != crate::state::root_state::DialogType::Settings
            || self.root.settings.selected_menu_index != crate::settings::MENU_INDEX_AUDIO
            || self.root.midi.api.is_none()
        {
            return;
        }
        const INTERVAL: Duration = Duration::from_secs(3);
        let now = Instant::now();
        if self.root.midi_scan_requests().inputs {
            self.last_midi_devices_scan = Some(now);
            self.schedule_redraw_at(now + Duration::from_millis(50));
            return;
        }
        let due = self
            .last_midi_devices_scan
            .is_none_or(|last| now.duration_since(last) >= INTERVAL);
        if due {
            self.last_midi_devices_scan = Some(now);
            self.root.request_midi_devices_scan();
            self.schedule_redraw_at(now + Duration::from_millis(100));
        } else if let Some(last) = self.last_midi_devices_scan {
            self.schedule_redraw_at(last + INTERVAL);
        }
    }
}
