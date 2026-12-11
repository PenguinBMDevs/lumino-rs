//! 导出期风格运行时：按风格持有渲染器与统计状态。
//!
//! 与 `StyleRuntimeConfig` 一一对应；渲染器构造失败一律降级（内置点阵或
//! 不渲染），导出流程本身不因渲染器缺失而中断。

use super::super::{StyleKind, StyleRuntimeConfig};
use crate::video_export::{
    CounterFontRenderer, CounterRenderConfig, CounterStats, DataCurveRenderConfig,
    DataCurveRenderer, MidiConsoleRenderer,
};

/// 风格运行时的渲染器与统计状态。
pub(super) enum StyleRenderers {
    /// 渲染线程出图：导出线程不持有渲染器
    None,
    /// 计数器：统计 + 字体渲染器 + 可选 CSV
    Counter {
        stats: CounterStats,
        renderer: Option<CounterFontRenderer>,
        csv_writer: Option<std::io::BufWriter<std::fs::File>>,
    },
    /// 数据曲线：统计 + 渲染器
    DataCurve {
        stats: CounterStats,
        renderer: Option<DataCurveRenderer>,
    },
    /// MidiConsole：网格构建器（GPU 建网格 / CPU 栅格化共用）
    ///
    /// 渲染器内含 17×128 亮度与控制状态，按枚举最大值会撑大所有变体；装箱后
    /// 每次导出只多一次堆分配。
    MidiConsole(Box<MidiConsoleRenderer>),
}

impl StyleRenderers {
    /// 按风格运行时装配渲染器；计数器与数据曲线各自持有统计状态。
    pub(super) fn new(
        style: &StyleRuntimeConfig,
        document: &lumino_midi_loader::MidiDocument,
        fps_f64: f64,
    ) -> Self {
        match &style.kind {
            StyleKind::VideoFrame => Self::None,
            StyleKind::Counter(cfg) => Self::Counter {
                stats: initial_stats(document),
                renderer: init_counter_font(cfg),
                csv_writer: init_counter_csv(cfg),
            },
            StyleKind::DataCurve(cfg) => Self::DataCurve {
                stats: initial_stats(document),
                renderer: init_data_curve(cfg, fps_f64),
            },
            StyleKind::MidiConsole(cfg) => {
                Self::MidiConsole(Box::new(MidiConsoleRenderer::new(document, cfg)))
            }
        }
    }

    /// 收尾：刷新计数器 CSV（其他风格为空操作）。
    pub(super) fn flush_csv(&mut self) {
        let Self::Counter { csv_writer, .. } = self else {
            return;
        };
        if let Some(writer) = csv_writer.as_mut() {
            use std::io::Write;
            if let Err(e) = writer.flush() {
                tracing::warn!("计数器 CSV 收尾失败: {e}");
            }
        }
    }
}

/// 统计状态：计数器与数据曲线共用同一数据源，各自从零开始。
fn initial_stats(document: &lumino_midi_loader::MidiDocument) -> CounterStats {
    let mut stats = CounterStats::default();
    stats.reset(document);
    stats
}

/// 计数器字体渲染器：TTF 加载失败时回退内置点阵（导出流程不中断）。
fn init_counter_font(cfg: &CounterRenderConfig) -> Option<CounterFontRenderer> {
    match CounterFontRenderer::new(&cfg.font, cfg.font_size) {
        Ok(r) => {
            tracing::info!("计数器字体加载成功：{}", r.describe());
            Some(r)
        }
        Err(e) => {
            tracing::warn!("计数器字体加载失败（回退内置点阵）: {e}");
            match CounterFontRenderer::new(
                &lumino_message::events::window::video::CounterFont::Bitmap,
                cfg.font_size,
            ) {
                Ok(r) => Some(r),
                Err(fallback_e) => {
                    // 内置点阵理论上不会失败；若异常（资源/渲染初始化问题），
                    // 降级为不渲染计数器，避免导出任务崩溃。
                    tracing::error!("内置点阵字体渲染器也失败（计数器将不渲染）: {fallback_e}");
                    None
                }
            }
        }
    }
}

/// 计数器 CSV 写入器（仅在配置启用且路径非空时创建）。
fn init_counter_csv(cfg: &CounterRenderConfig) -> Option<std::io::BufWriter<std::fs::File>> {
    if !cfg.save_csv || cfg.csv_output.as_os_str().is_empty() {
        return None;
    }
    match std::fs::File::create(&cfg.csv_output) {
        Ok(f) => Some(std::io::BufWriter::new(f)),
        Err(e) => {
            tracing::warn!("计数器 CSV 文件创建失败: {e}");
            None
        }
    }
}

/// 数据曲线渲染器（窗口帧数由 fps 决定），失败同样回退内置点阵。
fn init_data_curve(cfg: &DataCurveRenderConfig, fps_f64: f64) -> Option<DataCurveRenderer> {
    let fps_u32 = fps_f64.max(1.0) as u32;
    match DataCurveRenderer::new(cfg, fps_u32) {
        Ok(r) => {
            tracing::info!("数据曲线渲染器就绪（窗口 {} 帧）", r.window_cap());
            Some(r)
        }
        Err(e) => {
            tracing::warn!("数据曲线字体加载失败（回退内置点阵）: {e}");
            let fallback = DataCurveRenderConfig {
                font: lumino_message::events::window::video::CounterFont::Bitmap,
                ..cfg.clone()
            };
            match DataCurveRenderer::new(&fallback, fps_u32) {
                Ok(r) => Some(r),
                Err(fallback_e) => {
                    // 内置点阵理论上不会失败；异常时降级为不渲染数据曲线。
                    tracing::error!(
                        "内置点阵数据曲线渲染器也失败（数据曲线将不渲染）: {fallback_e}"
                    );
                    None
                }
            }
        }
    }
}
