//! MemoryMonitor 单元测试

use super::*;

#[test]
fn test_memory_monitor_defaults() {
    let monitor = MemoryMonitor::new();
    assert!(monitor.total_physical() > 0);
    assert!(monitor.soft_limit() > 0);
    // CI/测试可用 LUMINO_MEMORY_SOFT_LIMIT_MB 覆盖软限（见 `soft_limit_override`），
    // 有覆盖时以覆盖值为准；无覆盖时必须是 total - reserve。
    assert_eq!(
        monitor.soft_limit(),
        soft_limit_override().unwrap_or_else(|| monitor
            .total_physical()
            .saturating_sub(DEFAULT_RESERVE_BYTES)),
        "软限应为 total - reserve；设置了 LUMINO_MEMORY_SOFT_LIMIT_MB 时应等于覆盖值"
    );
    assert_eq!(
        monitor
            .rss_fail_count
            .load(std::sync::atomic::Ordering::Relaxed),
        0
    );
}

/// macOS 上跳过：部分受限环境（CI/沙箱）下 `task_info` 调用失败返回 0，
/// 导致 RSS 断言必然失败。macOS 的 RSS 读取已由
/// [`platform::test_macos_task_basic_info_layout`] 覆盖结构体布局正确性，
/// 运行时取值在 macOS 上按「失败返回 0 → 容错跳过」处理。
#[cfg(not(target_os = "macos"))]
#[test]
fn test_current_rss_returns_nonzero() {
    let rss = platform::get_current_rss();
    assert!(
        rss > 0,
        "RSS 应该 > 0（Linux: /proc/self/status, macOS: task_info, Windows: GetProcessMemoryInfo）"
    );
}

/// macOS 上跳过：依赖 [`MemoryMonitor::current_rss()`]，RSS 为 0 时
/// `usage_ratio()` 返回 0.0，必然不满足 (0, 1) 区间断言，原因同上。
#[cfg(not(target_os = "macos"))]
#[test]
fn test_usage_ratio() {
    let monitor = MemoryMonitor::new();
    let ratio = monitor.usage_ratio();
    assert!(
        ratio > 0.0 && ratio < 1.0,
        "内存使用率应该在 0~1 之间，实际值为 {}",
        ratio
    );
}

#[test]
fn test_global_is_singleton() {
    let instance_a = MemoryMonitor::global() as *const MemoryMonitor;
    let instance_b = MemoryMonitor::global() as *const MemoryMonitor;
    assert_eq!(instance_a, instance_b, "global() 应该返回相同实例");
}

#[test]
fn test_check_inner_normal() {
    let monitor = MemoryMonitor::new();
    let check_result = monitor.check_inner("test: ");
    assert_eq!(
        check_result,
        Some(false),
        "正常状态不应超限（若 RSS 读取失败也可能是 None，但不会是 Some(true)）"
    );
}

#[test]
fn test_parse_soft_limit_override_valid() {
    let result = parse_soft_limit_override(Some("512"));
    assert!(
        result == Some(512 * 1024 * 1024),
        "合法 MB 值应换算为字节，实际结果为 {result:?}"
    );
    let zero_result = parse_soft_limit_override(Some("0"));
    assert!(
        zero_result == Some(0),
        "零应解析为 Some(0)，实际结果为 {zero_result:?}"
    );
}

#[test]
fn test_parse_soft_limit_override_invalid_and_none() {
    assert!(
        parse_soft_limit_override(None).is_none(),
        "None 应返回 None"
    );
    assert!(
        parse_soft_limit_override(Some("")).is_none(),
        "空串应返回 None"
    );
    assert!(
        parse_soft_limit_override(Some("abc")).is_none(),
        "非法数字应返回 None"
    );
    assert!(
        parse_soft_limit_override(Some("-1")).is_none(),
        "负数应返回 None（u64 不接受符号）"
    );
    assert!(
        parse_soft_limit_override(Some("1.5")).is_none(),
        "小数应返回 None"
    );
}

#[test]
fn test_parse_soft_limit_override_saturates_on_overflow() {
    let result = parse_soft_limit_override(Some("18446744073709551615"));
    assert!(
        result == Some(u64::MAX),
        "超大 MB 值应饱和到 u64::MAX，实际结果为 {result:?}"
    );
}

#[test]
fn test_classify_memory_ratio_boundaries() {
    assert!(
        classify_memory_ratio(0.0) == MemoryLevel::Safe,
        "0.0 应为 Safe"
    );
    assert!(
        classify_memory_ratio(0.7499) == MemoryLevel::Safe,
        "0.7499 应为 Safe"
    );
    assert!(
        classify_memory_ratio(0.75) == MemoryLevel::Warning,
        "0.75 应为 Warning"
    );
    assert!(
        classify_memory_ratio(0.8999) == MemoryLevel::Warning,
        "0.8999 应为 Warning"
    );
    assert!(
        classify_memory_ratio(0.90) == MemoryLevel::Critical,
        "0.90 应为 Critical"
    );
    assert!(
        classify_memory_ratio(0.9499) == MemoryLevel::Critical,
        "0.9499 应为 Critical"
    );
    assert!(
        classify_memory_ratio(0.95) == MemoryLevel::Abort,
        "0.95 应为 Abort"
    );
    assert!(
        classify_memory_ratio(1.0) == MemoryLevel::Abort,
        "1.0 应为 Abort"
    );
    assert!(
        classify_memory_ratio(f64::INFINITY) == MemoryLevel::Abort,
        "INFINITY 应为 Abort"
    );
    assert!(
        classify_memory_ratio(f64::NAN) == MemoryLevel::Safe,
        "NaN 应为 Safe（不满足任何 >= 比较）"
    );
}
