//! H-D1d：图片转 MIDI 的请求-注入路由。
//!
//! `Root` 只保存一个转换请求槽，本模块每帧取走、交给
//! [`I2mService`](crate::runner::i2m::I2mService) 起线程，完成后把
//! 「缓存键 + 转换结果 + 取消位」注入主窗，取消位由 Root 决定丢弃。素材/设备同一模板。

use super::RunnerInner;

impl RunnerInner {
    /// 每帧一步：先收割结果并注入，再取走新请求。
    pub(crate) fn step_i2m_conversion(&mut self) {
        if let Some((cache_key, result, cancel)) = self.i2m.try_finish() {
            self.window_state
                .window
                .ui_mut()
                .apply_i2m_result_if_current(cancel, cache_key, result);
        }

        if let Some(job) = self
            .window_state
            .window
            .ui_mut()
            .root_mut()
            .take_i2m_request()
        {
            self.i2m.start(job);
        }
    }
}
