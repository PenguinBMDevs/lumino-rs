//! 图片转 MIDI 的后台任务请求与结果注入（H-D1d）。
//!
//! 转换 = 解码 + 调色板聚类 + 抖动，实测单张图 0.6~1.2s；线程从 `Root` 移到
//! Runner，Root 只保存一个请求槽与缓存键。结果回来时写缓存、进入框选阶段，
//! 失败则回滚转换态（与迁移前 `poll_pending_i2m` 逐字一致）。

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::right_sidebar::{ConvertResult, I2mCacheEntry, I2mCacheKey, I2mConfig};
use crate::root::Root;

/// 一次待执行的图片转 MIDI 转换。
#[derive(Debug, Clone)]
pub struct I2mConversionJob {
    /// 源图片路径
    pub path: PathBuf,
    /// 转换参数快照（用户点下按钮时的面板值）
    pub config: I2mConfig,
    /// 缓存键（读取图片元信息失败时为 `None`，不写缓存）
    pub cache_key: Option<I2mCacheKey>,
    /// 取消位；后台线程与 UI 共享，置 true 后线程尽快返回。
    pub cancel: Arc<AtomicBool>,
}

impl Root {
    /// 取走待执行的转换请求（Runner 每帧调用一次）。
    pub fn take_i2m_request(&mut self) -> Option<I2mConversionJob> {
        self.jobs.i2m_request.take()
    }

    /// Runner 注入结果：任务已取消时丢弃结果，不写缓存、不改编辑状态。
    pub fn apply_i2m_result_if_current(
        &mut self,
        cancel: Arc<AtomicBool>,
        cache_key: Option<I2mCacheKey>,
        result: ConvertResult,
    ) {
        if cancel.load(Ordering::Relaxed) {
            tracing::info!("图片转 MIDI 结果已因取消丢弃");
            return;
        }
        self.apply_i2m_result(cache_key, result);
    }

    /// 取消当前图片转 MIDI 转换：置位、清请求、退出转换态并还原工具。
    pub(crate) fn cancel_i2m_conversion(&mut self) {
        if !self.right_sidebar.converting && self.jobs.i2m_request.is_none() {
            return;
        }
        self.right_sidebar.i2m_cancel.store(true, Ordering::Relaxed);
        self.jobs.i2m_request = None;
        self.right_sidebar.converting = false;
        self.editor.editor_state.image_to_midi.cancel();
        if let Some(tool) = self.jobs.i2m_restore_tool.take() {
            self.toolbar.current_tool = tool;
            self.editor.set_tool(tool);
        }
        tracing::info!("图片转 MIDI 转换已取消");
    }

    /// 注入转换结果（Runner 后台线程完成后调用）。
    ///
    /// 成功：写入单条缓存（同一图片 + 参数再转换可跳过解码/聚类/抖动）
    /// 并进入框选阶段；失败：退出转换态、还原工具。
    pub fn apply_i2m_result(&mut self, cache_key: Option<I2mCacheKey>, result: ConvertResult) {
        match result {
            Ok(preview) => {
                if let Some(key) = cache_key {
                    self.right_sidebar.i2m_cache = Some(I2mCacheEntry {
                        key,
                        preview: preview.clone(),
                    });
                }
                self.finish_i2m_conversion(preview);
            }
            Err(err) => {
                self.editor.editor_state.image_to_midi.cancel();
                self.right_sidebar.converting = false;
                // 转换失败：流程结束，清除原工具记录
                self.jobs.i2m_restore_tool = None;
                tracing::error!("图片转 MIDI 转换失败: {err}");
            }
        }
    }
}

#[cfg(test)]
mod tests;
