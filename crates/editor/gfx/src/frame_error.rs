//! 帧错误统一收口（REND-019 PR-A §1.6；wgpu 30 迁移）。
//!
//! wgpu 30 移除了 `SurfaceError`：`Surface::get_current_texture` 改为返回
//! `CurrentSurfaceTexture` 枚举。本模块把「交换链取帧失败」收敛为本地
//! [`FrameErrorKind`]，分类表与恢复动作保持不变：
//!
//! | 类别 | 语义 | 动作 |
//! |---|---|---|
//! | `Outdated` | 交换链过期（尺寸 / 格式变化） | `Reconfigured`：已重配，安排一次重绘 |
//! | `Timeout` | GPU 忙，取帧超时 | `SkipFrame`：本帧放弃，下帧重试 |
//! | `Occluded` | 窗口被遮挡 / 最小化 | `SkipFrame`：本帧放弃，下帧重试 |
//! | `Validation` | 校验错误（error scope 已捕获） | `SkipFrame`：本帧放弃，重配无意义 |
//! | `Lost` | Surface 丢失（设备丢失 / 失效） | `Stop`：置停帧标志等重连，禁止盲重绘 |

/// 交换链取帧失败类别（wgpu 30 起由 `CurrentSurfaceTexture` 的非成功变体映射）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameErrorKind {
    /// 交换链过期（尺寸 / 格式变化）。
    Outdated,
    /// GPU 忙，取帧超时。
    Timeout,
    /// 窗口被遮挡 / 最小化。
    Occluded,
    /// 校验错误（由 error scope / uncaptured handler 记录）。
    Validation,
    /// Surface 丢失（设备丢失 / 失效）。
    Lost,
}

/// 帧错误处置动作（[`crate::Context::handle_frame_error`] 返回值）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameErrorAction {
    /// `Outdated`：已按当前配置重新 configure 交换链，安排一次重绘即可恢复。
    Reconfigured,
    /// `Timeout` / `Occluded` / `Validation`：本帧放弃；安排下一帧重试。
    SkipFrame,
    /// `Lost`：已置停帧标志（等重连）；禁止再盲重绘。
    Stop,
}

impl FrameErrorAction {
    /// 处置后是否应安排下一次重绘。
    ///
    /// `Stop`（设备丢失）置位停帧标志等待重连——此时 `request_redraw`
    /// 会形成「重绘 → 失败 → 重绘」的忙循环，必须禁止；
    /// 其余两种错误重绘一次即可恢复推进。
    #[must_use]
    pub fn should_redraw(self) -> bool {
        !matches!(self, Self::Stop)
    }
}

/// 纯分类函数（无 GPU 依赖）：[`FrameErrorKind`] → 处置动作。
#[must_use]
pub fn classify_frame_error(kind: FrameErrorKind) -> FrameErrorAction {
    match kind {
        FrameErrorKind::Outdated => FrameErrorAction::Reconfigured,
        FrameErrorKind::Timeout | FrameErrorKind::Occluded | FrameErrorKind::Validation => {
            FrameErrorAction::SkipFrame
        }
        FrameErrorKind::Lost => FrameErrorAction::Stop,
    }
}

/// R0：分类表驱动测试（独立文件，保持本文件 ≤600 行）。
#[cfg(test)]
#[path = "frame_error/tests.rs"]
mod tests;
