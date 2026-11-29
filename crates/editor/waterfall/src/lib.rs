//! waterfall —— 贴图瀑布流渲染库
//!
//! 把 MIDI 文档渲染成瀑布流贴图瓦片，按视口流式加载并做 LRU 淘汰。
//! 本 crate 不含音频渲染与播放：音频侧在 `lumino-gpu-synth`，MIDI 解析与模型在
//! `lumino-midi-loader` / `lumino-midi-model`。
//!
//! 当前功能模块：
//! - [`texture_waterfall`]：贴图瀑布流 —— 按时间组/音轨组生成贴图、
//!   视口驱动流式加载与 LRU 淘汰的高性能贴图渲染系统。

pub mod texture_waterfall;
