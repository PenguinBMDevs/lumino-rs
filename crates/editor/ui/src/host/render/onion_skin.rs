//! 洋葱皮渲染 — 全量流式分块 + 事件级增量上传（UI 线程 → WGPU 线程）
//!
//! 架构（2026-08-05 两轮优化：流式分块 + 事件级增量）：
//! - UI 线程：`stream_onion_skin_instances` 每帧由 `decide_action` 三态决策
//!   - `Full`：全量流式会话（首次 / 音轨进出洋葱皮 / mute / 调色板）——
//!     分块构建 NoteInstance（每块 ≤ 800 万实例 = 128 MB），逐块 send，
//!     每轨末尾强制 flush（空块 = 段表占位），最后 send `Done`
//!   - `Delta`：事件级增量（编辑洋葱皮音轨）——只构建被编辑音轨，send `TrackDelta`
//!   - `None`：无操作（只改当前/静音音轨 → 豁免）
//! - WGPU 线程：render loop 每帧 drain streaming channel
//!   - `Chunk` 流构建音轨段表（track_id → offset/len），`Done` 触发
//!     finish_streaming_upload（更新 cull info）
//!   - `TrackDelta`：等长 → 段内音符级替换；变长 → GPU 内部搬移后续段
//!     （无 CPU 镜像，黑乐谱单音轨海量音符场景不再全量重传）
//!
//! 渲染顺序：洋葱皮（不透明 alpha=1.0）→ 主音轨（不透明）→ UI
//! 深度测试：区域化位空间映射——预览 0.0 < 主音轨区 < 洋葱皮区（当前轨恒优先）；
//! 区内按 PFA 画家序倒序映射 start_tick（后起更靠前），同起点由渲染线程按源索引
//! 升序有序直绘（`draw_direct` / `draw_points` + `cull_ranges` 候选区间）的
//! 「后画覆盖」决胜：同起点高轨 / 同轨后事件序胜出，消除 cull 随机槽位闪烁。
//! 编码方式：border_width 低 8 位 = 边框像素宽，bits 8..15 = 力度，
//! 高 16 位 = track_idx+1。
//!
//! # Q3 B：CPU 模式下 GPU 只保留当前轨
//!
//! `OnionSkinState::set_cpu_current_only(true)` 后（后端 = `OnionSkinBackend::Cpu`），
//! GPU 洋葱皮 buffer **只驻留当前轨**（非当前轨/静音轨由 CPU 叠加层负责），因此：
//! - CPU 决策分支只产出 `Full` / `None`，**不产出** `Delta`（无多段可增量）；
//! - 全量会话走 `stream_onion_skin_full(..., Some(current_track))` 单轨会话；
//! - 非当前轨的 `pending_track_remove_ranges` 直接丢弃（GPU 无该轨数据）。
//!
//! 例外：洋葱皮全局开关（工具栏）变化在**两种后端下**都产出 `ViewState`
//!（见 `decide.rs`）——CPU 后端显存里虽然没有洋葱皮实例，开关位仍必须与工具栏
//! 同步，否则切回 GPU 后端时状态错位。
//!
//! 子模块组织（保持每个文件 ≤600 行）：
//! - `state`：`OnionSkinState` 状态缓存（指纹、降级节流、CPU 单轨开关）
//! - `fingerprint`：指纹收集与静音集合哈希
//! - `decide`：`OnionSkinAction` 与三态决策（GPU / CPU 两条分支）
//! - `stream`：全量会话 / 轨布局 / 事件级增量上传
//! - `instance_stream`：`Host::stream_onion_skin_instances` 每帧调度
//! - `tests`：状态机决策测试

mod cull_plan;
mod decide;
mod fingerprint;
mod instance_stream;
mod range;
mod state;
mod stream;

use crate::host::Host;

pub(crate) use cull_plan::{
    OnionCullCamera, OnionCullVisibility, build_cull_plan_with_visible, build_onion_cull_plan,
    note_length_upper,
};
pub(crate) use decide::OnionSkinAction;
pub(crate) use fingerprint::OnionSkinFingerprint;
pub(crate) use fingerprint::mute_fingerprint_of;
pub(crate) use range::onion_track_range;
pub(crate) use state::OnionSkinState;
pub(crate) use stream::{build_track_note_instances, build_tracks_note_instances};

/// 洋葱皮描边宽度（固定 1 像素，与主音轨一致）
const ONION_SKIN_BORDER_WIDTH: u32 = 1;

/// 编码洋葱皮实例的 border_width：低 8 位 = 边框像素宽，bits 8..15 = 力度，
/// 高 16 位 = track_idx+1（VS 据此判定主轨与 PFA 深度区：当前轨恒优先，其余
/// 轨道按反向 start_tick 深度 + 有序源索引绘制决胜）。
#[inline]
fn onion_border_width(track_idx: usize, velocity: u8) -> u32 {
    lumino_gfx::encode_border_width(ONION_SKIN_BORDER_WIDTH, (track_idx as u32) + 1, velocity)
}

impl Host {
    /// 洋葱皮全局开关是否可见（工具栏按钮，默认关闭）。
    ///
    /// **唯一真源** = `Toolbar::onion_skin_enabled`。三条绘制路径都从这里取值，
    /// 任何一侧自行读 `Toolbar` 字段都会立刻变成第二真源：
    /// - GPU 实例层：`SetViewState.onion_visible` → shader 只画主音轨（数据不卸载）；
    /// - CPU 光栅层：`update_cpu_onion_frame` 返回 `None`（帧挂起、脏区保留）；
    /// - hires 贴图层：`RenderParams::onion.visible` 跳过叠加层（贴图不卸载）。
    pub(crate) fn onion_skin_visible(&self) -> bool {
        self.root.toolbar.onion_skin_enabled
    }

    /// 洋葱皮显示范围模式（工具栏下拉；默认「全部音轨」）
    ///
    /// 与开关注入同一条链路：范围在指纹里解析成 enc 区间 → `SetViewState` 下发，
    /// 数据零重传。**不要**在别处再读一次 `Toolbar` 字段（会变成第二真源）。
    pub fn onion_skin_mode(&self) -> lumino_ui_core::onion_skin_mode::OnionSkinMode {
        self.root.toolbar.onion_skin_mode
    }

    /// 应用工程文件里保存的洋葱皮显示范围（加载 `.lmpj` 后由 runner 调用）
    ///
    /// 只改工具栏状态：渲染侧下一帧经指纹比对自动走 `ViewState`（零重传）。
    /// 未接入的模式（`SpecificTrack`）**忽略**——工程可能来自更新的版本，
    /// 宁可不改也不要留下一个"显示不出东西"的状态。
    /// 注意：这里只恢复**范围**，不打开总开关（用户硬约束：洋葱皮默认关闭）。
    pub fn set_onion_skin_mode(&mut self, mode: lumino_ui_core::onion_skin_mode::OnionSkinMode) {
        if !mode.is_implemented() {
            tracing::debug!("[onion-skin] 忽略未接入的显示范围模式 {:?}", mode);
            return;
        }
        if self.root.toolbar.onion_skin_mode != mode {
            self.root.toolbar.onion_skin_mode = mode;
            self.mark_dirty();
        }
    }
}

/// 流式上传分块大小（每块 ≤ 800 万实例 = 128 MB，大块减少传输次数）
const STREAMING_CHUNK_SIZE: usize = 8_000_000;

/// 并行实例构建的最小音符数（低于此规模顺序构建更快，避免线程调度开销）
const PARALLEL_BUILD_MIN: usize = 1_000_000;

/// 洋葱皮降级重试节流间隔（REND-019 PR-A：渲染线程被 GPU 拖住时通道持续满，
/// 避免每帧全量重建风暴）
const DEGRADE_RETRY_INTERVAL: std::time::Duration = std::time::Duration::from_millis(500);

/// 洋葱皮降级告警聚合间隔（REND-019 PR-A：日志节流，避免刷屏）
const DEGRADE_WARN_INTERVAL: std::time::Duration = std::time::Duration::from_secs(1);

/// 洋葱皮测试（`tests/` 子模块，T-40b）
#[cfg(test)]
mod tests;
