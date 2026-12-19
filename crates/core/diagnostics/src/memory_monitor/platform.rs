//! **DRI（单人负责）**: lumino-core 内存诊断模块负责人。跨平台 `unsafe` 系统 API 调用须经其 review。
//!
//! 平台专属内存信息获取函数（跨平台）
//!
//! 支持 Linux、macOS、Windows、Android 四平台，分别使用对应平台 API：
//! - **Linux**:   `/proc/meminfo`（总内存）、`/proc/self/status`（RSS）
//! - **macOS**:  `sysctl HW_MEMSIZE`（总内存）、`task_info`（RSS）
//! - **Windows**: `GlobalMemoryStatusEx`（总内存）、`GetProcessMemoryInfo`（RSS）
//! - **Android**: 与 Linux 同源——`/proc/meminfo`、`/proc/self/status`、`getrusage`
//!   对普通 App 均可用（App 读自己的 `/proc/self/*` 无需额外权限）。
//!
//! 提取为独立子模块，供 MemoryMonitor 和看门狗共用。

/// 检测失败时的兜底总内存（8 GB）
const FALLBACK_TOTAL_MEMORY: u64 = 8 * 1024 * 1024 * 1024;

// =============================================================================
// 获取总物理内存
// =============================================================================

#[cfg(any(target_os = "linux", target_os = "android"))]
/// 获取系统总物理内存大小（字节）。
///
/// 通过读取 `/proc/meminfo` 的 `MemTotal` 字段获得；读取失败或未找到该字段时
/// 记录告警并返回兜底值 [`FALLBACK_TOTAL_MEMORY`]。
///
/// # 返回值
/// 系统总物理内存（字节）；异常时返回兜底值（8 GB）
pub fn get_total_physical_memory() -> u64 {
    let content = match std::fs::read_to_string("/proc/meminfo") {
        Ok(c) => c,
        Err(e) => {
            tracing::warn!("MemoryMonitor: 无法读取 /proc/meminfo ({}), 使用兜底值", e);
            return FALLBACK_TOTAL_MEMORY;
        }
    };

    for line in content.lines() {
        if let Some(rest) = line.strip_prefix("MemTotal:") {
            let parts: Vec<&str> = rest.split_whitespace().collect();
            if parts.len() >= 2
                && let Ok(kb) = parts[0].parse::<u64>()
            {
                return kb * 1024;
            }
        }
    }

    tracing::warn!("MemoryMonitor: /proc/meminfo 中未找到 MemTotal, 使用兜底值");
    FALLBACK_TOTAL_MEMORY
}

#[cfg(target_os = "macos")]
/// 获取系统总物理内存大小（字节）。
///
/// 通过 `sysctl` 读取 `HW_MEMSIZE` 获得；调用失败时记录告警并返回兜底值。
///
/// # 返回值
/// 系统总物理内存（字节）；异常时返回兜底值（8 GB）
pub fn get_total_physical_memory() -> u64 {
    let mut mib: [libc::c_int; 2] = [libc::CTL_HW, libc::HW_MEMSIZE];
    let mut size: u64 = 0;
    let mut len = std::mem::size_of::<u64>() as libc::size_t;

    // SAFETY: `mib` 是长度 2 的合法 MIB（CTL_HW/HW_MEMSIZE）；`size` 为 u64，
    // `len` 初始化为其字节大小；`sysctl` 只在该缓冲区内写入，返回值已检查。
    let sysctl_result = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            2,
            &mut size as *mut u64 as *mut libc::c_void,
            &mut len,
            std::ptr::null_mut(),
            0,
        )
    };

    if sysctl_result == 0 && len == std::mem::size_of::<u64>() {
        size
    } else {
        tracing::warn!("MemoryMonitor: sysctl HW_MEMSIZE 失败 (ret={sysctl_result}), 使用兜底值");
        FALLBACK_TOTAL_MEMORY
    }
}

#[cfg(target_os = "windows")]
/// 获取系统总物理内存大小（字节）。
///
/// 通过 WinAPI `GlobalMemoryStatusEx` 获得；调用失败时记录告警并返回兜底值。
///
/// # 返回值
/// 系统总物理内存（字节）；异常时返回兜底值（8 GB）
pub fn get_total_physical_memory() -> u64 {
    // SAFETY: `MEMORYSTATUSEX` 全零是合法 POD 初始态，`dwLength` 按实际大小写入；
    // `GlobalMemoryStatusEx` 只写该结构体，返回值已检查。
    unsafe {
        let mut statex: winapi::um::sysinfoapi::MEMORYSTATUSEX = std::mem::zeroed();
        statex.dwLength = std::mem::size_of::<winapi::um::sysinfoapi::MEMORYSTATUSEX>() as u32;
        if winapi::um::sysinfoapi::GlobalMemoryStatusEx(&mut statex) != 0 {
            statex.ullTotalPhys
        } else {
            tracing::warn!("MemoryMonitor: GlobalMemoryStatusEx 失败, 使用兜底值");
            FALLBACK_TOTAL_MEMORY
        }
    }
}

// =============================================================================
// 获取当前 RSS
// =============================================================================

#[cfg(any(target_os = "linux", target_os = "android"))]
/// 获取当前进程的 RSS（常驻内存集，字节）。
///
/// 通过解析 `/proc/self/status` 的 `VmRSS` 字段获得；读取失败时记录告警并返回 0。
///
/// # 返回值
/// 当前进程 RSS（字节）；读取失败时返回 0
pub fn get_current_rss() -> u64 {
    let content = match std::fs::read_to_string("/proc/self/status") {
        Ok(c) => c,
        Err(e) => {
            tracing::warn!("MemoryMonitor: 无法读取 /proc/self/status ({e}), 跳过检查");
            return 0;
        }
    };

    for line in content.lines() {
        if let Some(rest) = line.strip_prefix("VmRSS:") {
            let parts: Vec<&str> = rest.split_whitespace().collect();
            if parts.len() >= 2
                && let Ok(kb) = parts[0].parse::<u64>()
            {
                return kb * 1024;
            }
        }
    }

    tracing::warn!("MemoryMonitor: /proc/self/status 中未找到 VmRSS");
    0
}

/// macOS `task_basic_info_64` 结构体（与系统 ABI 一致，48 字节）。
///
/// 必须完整保留全部字段：XNU 的 `task_info_internal` 要求调用方提供
/// `TASK_BASIC_INFO_64_COUNT`（12 个字）大小的缓冲区，否则直接返回
/// `KERN_INSUFFICIENT_SPACE` 且不写入任何数据。libc crate 未导出该类型，
/// 故按 XNU `mach/task_info.h` 手写。
#[cfg(target_os = "macos")]
#[repr(C)]
struct TaskBasicInfo64 {
    virtual_size: u64,      // 偏移 0
    resident_size: u64,     // 偏移 8 —— 即 RSS
    resident_size_max: u64, // 偏移 16
    user_time_seconds: i32, // time_value_t
    user_time_microseconds: i32,
    system_time_seconds: i32,
    system_time_microseconds: i32,
    policy: i32,
    suspend_count: i32,
}

#[cfg(target_os = "macos")]
/// 获取当前进程的 RSS（常驻内存集，字节）。
///
/// 通过 Mach `task_info` `MACH_TASK_BASIC_INFO` 获得；读取失败时记录告警并返回 0。
///
/// # 返回值
/// 当前进程 RSS（字节）；读取失败时返回 0
pub fn get_current_rss() -> u64 {
    const MACH_TASK_BASIC_INFO_64: u32 = 33;
    const TASK_BASIC_INFO_64_COUNT: u32 = 12;
    const KERN_SUCCESS: i32 = 0;

    let mut info = std::mem::MaybeUninit::<TaskBasicInfo64>::uninit();
    let mut count = TASK_BASIC_INFO_64_COUNT;

    // `libc::mach_task_self` 已被 libc crate 标记为 deprecated（建议改用 mach2 crate），
    // 但为单个调用引入 mach2 依赖不值，且 `mach_task_self` 是 XNU 的标准惯例用法，
    // 长期稳定。此处按需压制该 lint。
    // SAFETY: `info` 是 `MaybeUninit`，`count` 等于 XNU 要求的 12 个字；
    // `task_info` 成功时完整写入该缓冲区（见 `TaskBasicInfo64` 的 ABI 说明），
    // 失败时不读取内容。
    #[allow(deprecated)]
    let task_result = unsafe {
        libc::task_info(
            libc::mach_task_self(),
            MACH_TASK_BASIC_INFO_64,
            info.as_mut_ptr() as libc::task_info_t,
            &mut count,
        )
    };

    if task_result == KERN_SUCCESS {
        // SAFETY: 成功返回意味着 `task_info` 已按 `count` 写入完整的
        // `TaskBasicInfo64`；只读取其中已初始化的 `resident_size`。
        unsafe { (*info.as_ptr()).resident_size }
    } else {
        tracing::warn!("MemoryMonitor: task_info 失败 (result={task_result}), 跳过检查");
        0
    }
}

/// 回归测试：`TaskBasicInfo64` 必须与系统 ABI 完全一致，
/// 否则 `task_info` 会返回 `KERN_INSUFFICIENT_SPACE` 或读到错位字段。
#[cfg(target_os = "macos")]
#[test]
fn test_macos_task_basic_info_layout() {
    assert_eq!(
        std::mem::size_of::<TaskBasicInfo64>(),
        48,
        "应为 48 字节（12 个字）"
    );
    assert_eq!(
        std::mem::offset_of!(TaskBasicInfo64, resident_size),
        8,
        "resident_size 应位于偏移 8"
    );
    assert_eq!(
        std::mem::offset_of!(TaskBasicInfo64, virtual_size),
        0,
        "virtual_size 应位于偏移 0"
    );
}

#[cfg(target_os = "windows")]
/// 获取当前进程的 RSS（常驻内存集，字节）。
///
/// 通过 WinAPI `GetProcessMemoryInfo` 的 `PrivateUsage` 字段获得；
/// 该值不包含跨进程共享页面，与任务管理器读数更一致。
///
/// # 返回值
/// 当前进程 RSS（字节）；查询失败时返回 0
pub fn get_current_rss() -> u64 {
    // SAFETY: `PROCESS_MEMORY_COUNTERS_EX` 全零是合法 POD 初始态，`cb` 按实际
    // 大小写入；`GetProcessMemoryInfo` 写入该缓冲区（以 `cb` 为界）；
    // `GetCurrentProcess` 是伪句柄，无需关闭。
    unsafe {
        // 使用 PROCESS_MEMORY_COUNTERS_EX 获取 PrivateUsage（私有工作集 = 任务管理器显示的"内存"值）。
        // PrivateUsage 不包含跨进程共享的页面，与任务管理器读数更一致。
        let mut pmc: winapi::um::psapi::PROCESS_MEMORY_COUNTERS_EX = std::mem::zeroed();
        pmc.cb = std::mem::size_of::<winapi::um::psapi::PROCESS_MEMORY_COUNTERS_EX>() as u32;
        if winapi::um::psapi::GetProcessMemoryInfo(
            winapi::um::processthreadsapi::GetCurrentProcess(),
            &mut pmc as *mut _ as *mut winapi::um::psapi::PROCESS_MEMORY_COUNTERS,
            pmc.cb,
        ) != 0
        {
            pmc.PrivateUsage as u64
        } else {
            0
        }
    }
}

// =============================================================================
// 获取进程 CPU 时间（微秒）
// =============================================================================

/// 获取当前进程已消耗的 CPU 时间总和（用户态 + 内核态，单位微秒）。
///
/// 用于计算 CPU 使用率：(delta_cpu / delta_wall) * 100%
#[cfg(any(target_os = "linux", target_os = "android", target_os = "macos"))]
pub fn get_process_cpu_time_us() -> u64 {
    let mut usage = std::mem::MaybeUninit::<libc::rusage>::uninit();
    // SAFETY: `usage` 是 `MaybeUninit<rusage>`；`getrusage` 成功时完整写入，
    // 失败时不读取。`RUSAGE_SELF` 是合法 who 值。
    let rusage_result = unsafe { libc::getrusage(libc::RUSAGE_SELF, usage.as_mut_ptr()) };
    if rusage_result == 0 {
        // SAFETY: 返回 0 表示 `rusage` 已完整初始化。
        let usage = unsafe { usage.assume_init() };
        let user_us = usage.ru_utime.tv_sec as u64 * 1_000_000 + usage.ru_utime.tv_usec as u64;
        let sys_us = usage.ru_stime.tv_sec as u64 * 1_000_000 + usage.ru_stime.tv_usec as u64;
        user_us + sys_us
    } else {
        0
    }
}

/// 获取当前进程已消耗的 CPU 时间总和（用户态 + 内核态，单位微秒）。
#[cfg(target_os = "windows")]
pub fn get_process_cpu_time_us() -> u64 {
    #[repr(C)]
    struct FileTime {
        dw_low_date_time: u32,
        dw_high_date_time: u32,
    }

    // SAFETY: 两个符号由 kernel32 在链接期提供，签名与 Win32 头文件一致；
    // 参数均为本函数栈上变量的指针，生命周期覆盖调用。
    unsafe extern "system" {
        fn GetCurrentProcess() -> *mut std::ffi::c_void;
        fn GetProcessTimes(
            h_process: *mut std::ffi::c_void,
            lp_creation_time: *mut FileTime,
            lp_exit_time: *mut FileTime,
            lp_kernel_time: *mut FileTime,
            lp_user_time: *mut FileTime,
        ) -> i32;
    }

    // SAFETY: 四个 `FileTime` 都是全零初始化的 POD；`GetProcessTimes` 按指针
    // 写入这四个结构体；`GetCurrentProcess` 返回伪句柄，无需关闭。
    unsafe {
        let mut creation = FileTime {
            dw_low_date_time: 0,
            dw_high_date_time: 0,
        };
        let mut exit = FileTime {
            dw_low_date_time: 0,
            dw_high_date_time: 0,
        };
        let mut kernel = FileTime {
            dw_low_date_time: 0,
            dw_high_date_time: 0,
        };
        let mut user = FileTime {
            dw_low_date_time: 0,
            dw_high_date_time: 0,
        };

        if GetProcessTimes(
            GetCurrentProcess(),
            &mut creation,
            &mut exit,
            &mut kernel,
            &mut user,
        ) != 0
        {
            let kernel_100ns =
                ((kernel.dw_high_date_time as u64) << 32) | kernel.dw_low_date_time as u64;
            let user_100ns = ((user.dw_high_date_time as u64) << 32) | user.dw_low_date_time as u64;
            // FILETIME units are 100-nanosecond intervals
            (kernel_100ns + user_100ns) / 10
        } else {
            0
        }
    }
}
