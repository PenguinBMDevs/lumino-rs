//! 音符深度编码验证：PFA 反向深度契约（CPU 孪生）与有序绘制证据。
//!
//! 背景：Piano From Above 画家序按 `(start_tick, 轨下标, 轨内事件序)` 升序绘制、
//! 后画者覆盖 ⇒ 后起音符胜出、同起点高轨胜出、同轨同起点后事件序胜出。
//! 2026-12 起钢琴卷帘音符层改为：
//!   预览 0.0 < 主音轨区 `MAIN_DEPTH_REGION_BITS` < 洋葱皮区 `ONION_DEPTH_REGION_BITS`
//!   （当前轨道恒优先）；区内 **PFA 反向深度**：`bits = 区起点 + (槽数 - 1 - start_tick)`
//!   ⇒ start_tick 越大深度越小（后起更靠前）；同 start_tick 深度相同，由渲染线程
//!   按源索引升序发出绘制（`draw_direct` / `draw_points`，`cull_ranges` 只裁剪候选
//!   区间），`LessEqual` 下「后画覆盖」自然得到更高轨下标 / 更晚事件序胜出。
//!
//! 本模块给出两类证据：
//!   1. 精度契约（CPU 孪生，无需 GPU）：区内随 start_tick 严格递减、区间不别名、
//!      不越远平面、饱和有界；
//!   2. 像素证据（GPU）：同一场景按**源索引升序**连续 64 帧渲染必须逐位一致；
//!      另有 PFA 起点/轨/事件顺序与预览层级断言。
//!
//! 已知边界：预览哨兵恒为 0.0（同批次多个哨兵仍共享深度，实际路径单哨兵）；
//! start_tick 超过 5.2 亿后饱和到区底（确定性，项目规模远低于该上限）。
//!
//! 适配器能力门控：PFA 反向深度依赖 float32 深度语义；软件光栅器（CI ubuntu 的
//! Mesa 软渲染）会把亚 2^-24 深度压平（[0,1]→NDC 变换 / 定点深度实现），
//! 细粒度深度断言在该适配器上不可判定——两个像素测试先用
//! `adapter_resolves_region_depth` 探针判定能力，不满足时打印原因跳过；
//! 真实 GPU / WARP / Metal 路径全量断言，管线或 bind group 的真实错误仍以
//! wgpu 校验 panic 暴露（探针不会吞错）。

use super::super::NoteRenderer;
use super::super::types::{CameraUniform, CullUniform, DrawIndirectArgs};
use crate::constants::rendering::DEPTH_FORMAT;

// ═══ 1. 区域化位空间深度：CPU 孪生与精度契约 ════════════════════════════════
//
// 下列常量/函数必须与 4 个音符 shader 拼装源码（note / note_vertical / onion_note /
// onion_note_vertical，声明来自 `shaders/common/note_contract.wgsl`）中的同名定义
// 逐字对应——`shader_sources_share_depth_contract` 测试守住这份契约。

/// 主音轨区起点位模式（2^-126）——对应 shader `MAIN_DEPTH_REGION_BITS`
const MAIN_DEPTH_REGION_BITS: u32 = 0x0080_0000;
/// 洋葱皮区起点位模式——对应 shader `ONION_DEPTH_REGION_BITS`
const ONION_DEPTH_REGION_BITS: u32 = 0x1F80_0000;
/// 每区槽位数（5.2 亿）——对应 shader `DEPTH_REGION_SLOTS`
const DEPTH_REGION_SLOTS: u32 = 0x1F00_0000;

/// shader `pfa_region_depth` 的 CPU 孪生：PFA 反向深度（start_tick 越大越靠前，
/// 超过槽位饱和到区底）。
fn pfa_region_depth(region_bits: u32, start_tick: u32) -> f32 {
    let slot = start_tick.min(DEPTH_REGION_SLOTS - 1);
    f32::from_bits(region_bits + (DEPTH_REGION_SLOTS - 1 - slot))
}

/// 主音轨区深度（主轨身份由 ViewState 判定；同起点由有序源序绘制决胜）
fn main_region_depth(start_tick: u32) -> f32 {
    pfa_region_depth(MAIN_DEPTH_REGION_BITS, start_tick)
}

/// 洋葱皮区深度（区序 = PFA 起点倒序；同起点由有序源序绘制决胜）
fn onion_region_depth(start_tick: u32) -> f32 {
    pfa_region_depth(ONION_DEPTH_REGION_BITS, start_tick)
}

/// 项目规模 / 黑乐谱规模 / 区槽边界采样起点（严格递减性契约用）。
const SCALE_PROBE_INDICES: [u32; 12] = [
    0,
    1,
    4096,
    2_097_151,
    6_291_455,
    8_388_608,
    12_582_912,
    19_360_995,
    100_000_000,
    290_000_000,
    DEPTH_REGION_SLOTS - 2,
    DEPTH_REGION_SLOTS - 1,
];

mod contract;
mod gpu;
mod gpu_common;
