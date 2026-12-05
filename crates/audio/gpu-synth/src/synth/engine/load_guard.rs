//! REF-LGS-020：音源加载前的粗粒度内存预算。
//!
//! 这是用户侧防 OOM 的护栏，不替代 `xsynth-soundfonts` 的流式解析修复：
//! 解析器保证峰值约为稳态的 1.1–1.2 倍，本模块保证在 16 GB 机器上装载
//! GB 级音源时能给出明确错误，而不是交给系统 OOM killer。

use crate::error::SynthError;

/// 流式解析后的加载峰值约为最终 f32 采样的 1.1–1.2 倍，
/// 而最终采样约为 SF2 文件大小的 2.2 倍（16-bit → f32 + 44.1k→48k）。
/// 取 2.8 留安全边界；旧实现峰值约为 5.2 倍，已不再使用。
const SF2_LOAD_PEAK_FACTOR: f64 = 2.8;

/// 加载前按文件大小预估峰值，超过可用内存上限时给出明确错误。
///
/// 基准/测试可设 `LUMINO_SKIP_LOAD_MEMORY_GUARD=1` 跳过；SFZ 跳过
/// （采样分散在多个文件，单个 `.sfz` 大小不能代表加载量）。
pub(super) fn check_soundfont_memory(path: &std::path::Path) -> Result<(), SynthError> {
    if std::env::var_os("LUMINO_SKIP_LOAD_MEMORY_GUARD").is_some() {
        return Ok(());
    }
    if path
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("sfz"))
    {
        return Ok(());
    }
    let Ok(metadata) = std::fs::metadata(path) else {
        return Ok(());
    };
    let estimate = (metadata.len() as f64 * SF2_LOAD_PEAK_FACTOR) as u64;
    let monitor = lumino_diagnostics::MemoryMonitor::global();
    let limit = monitor.soft_limit();
    if limit > 0 && estimate > limit {
        const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
        return Err(SynthError::Config(format!(
            "音源加载峰值预估 {:.1} GiB（文件 {:.2} GiB × {:.1}），超过可用内存上限 {:.1} GiB；\
             请换用较小音源，或设置 LUMINO_SKIP_LOAD_MEMORY_GUARD=1 跳过检查",
            estimate as f64 / GIB,
            metadata.len() as f64 / GIB,
            SF2_LOAD_PEAK_FACTOR,
            limit as f64 / GIB
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::check_soundfont_memory;

    #[test]
    fn missing_file_is_ignored() {
        // 文件不存在时交给后续加载报错，不在预算阶段提前失败。
        check_soundfont_memory(std::path::Path::new("__missing__.sf2"))
            .expect("missing file should not fail the budget check");
    }

    #[test]
    fn sfz_is_skipped() {
        check_soundfont_memory(std::path::Path::new("__missing__.sfz"))
            .expect("sfz should be skipped");
    }
}
