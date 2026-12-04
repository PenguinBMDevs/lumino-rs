//! 日志系统初始化
//!
//! 桌面输出到 stderr；Android 输出到 logcat（真机上 stdout 等于黑洞）。
//! 两端都支持异步非阻塞文件日志写盘。
//!
//! # 文件日志
//!
//! - 日志文件存储在 `{config_dir}/logs/lumino_{YYYYMMDD_HHMMSS}.log`
//! - 使用后台线程 + mpsc channel 实现异步非阻塞写入
//! - 支持自动轮转，默认保留最近 10 份日志文件
//! - 安装 panic hook 捕获 Rust 崩溃信息并写入日志
//!
//! # Android
//!
//! `tracing` 事件由 `logcat` 模块的 Layer 按真实级别直写 liblog；第三方 crate 的
//! `log` 记录经 `tracing_log::LogTracer` 汇入同一条过滤链。日志级别在**编译期**
//! 固化（Android 应用进程没有可用环境变量）：`RUST_LOG=debug ./scripts/build-android.sh`。

use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::sync::{Once, OnceLock};
use std::{fs, thread};

use tracing::Level;
use tracing_subscriber::{
    EnvFilter, filter::filter_fn, fmt, layer::SubscriberExt, util::SubscriberInitExt,
};

/// Android logcat 出口（纯逻辑部分在桌面测试下也会编译，见模块文档）。
#[cfg(any(test, target_os = "android"))]
mod logcat;

/// 全局日志文件发送器（用于 ChannelWriter 异步写文件）
static LOG_SENDER: OnceLock<mpsc::Sender<String>> = OnceLock::new();

/// 日志文件目录（用于 panic hook 直接写入）
static LOG_DIR: OnceLock<PathBuf> = OnceLock::new();

/// 日志保留份数（运行时动态更新，实际清理在下一次启动时生效）
static LOG_RETENTION: AtomicUsize = AtomicUsize::new(10);

/// 将日志消息写入文件后台线程的通道写适配器
///
/// 实现 `io::Write`，每次调用将消息通过 mpsc 发送到后台线程，
/// 由后台线程写入日志文件，实现异步非阻塞写入。
struct ChannelWriter;

impl Write for ChannelWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if let Some(sender) = LOG_SENDER.get() {
            let s = String::from_utf8_lossy(buf);
            let _ = sender.send(s.to_string());
        }
        // 即使未初始化也返回成功（此时消息仅输出到 stderr）
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// 初始化日志系统
///
/// 桌面输出到 stderr，Android 输出到 logcat；两端都挂文件日志层（层先安装，
/// 真正落盘要等 [`start_file_logging`]）。同时安装 panic hook 捕获崩溃信息。
///
/// # 幂等
///
/// Android 的 `android_main` 必须在**最早**处初始化日志（否则「数据目录」那行
/// info 会丢），随后 `run()` 还会调用一次。重复调用直接返回，不会 panic。
pub fn init() {
    static INIT: Once = Once::new();
    INIT.call_once(init_subscriber);
}

/// 安装 tracing subscriber 与 panic hook（进程内只执行一次）。
fn init_subscriber() {
    let env_filter = default_env_filter();

    let level_filter = filter_fn(|metadata| {
        if metadata.target().starts_with("lumino") {
            // 交由 env_filter 接管控制
            true
        } else if metadata.target().starts_with("cryoglyph") {
            // 诊断放行（文本图集 trim/失效等内部日志）：实际档位仍由 RUST_LOG 控制
            // （默认 "info" 时其 debug/trace 不会输出，无日常噪音）
            true
        } else {
            // 对于框架和第三方库，默认只看 WARN 和 ERROR，避免 INFO 刷屏
            metadata.level() < &Level::INFO
        }
    });

    // 文件日志层（通过 ChannelWriter 异步写入，启动时暂不激活，等待 start_file_logging）。
    // Android 同样启用：logcat 是环形缓冲，会被后续日志冲掉，落盘文件才是回溯长问题的凭据。
    let file_layer = fmt::layer()
        .with_writer(|| ChannelWriter)
        .with_ansi(false)
        .compact();

    // Android：logcat 是唯一可见出口（真机上 stdout 是黑洞）。
    // `log` 门面交给 LogTracer（第三方 crate → tracing），tracing 事件由 LogcatLayer
    // 直写 liblog；两条链路在 logcat 汇合，且不会成环（原因见 logcat.rs 模块文档）。
    #[cfg(target_os = "android")]
    {
        tracing_subscriber::registry()
            .with(level_filter)
            .with(env_filter)
            .with(logcat::LogcatLayer)
            .with(file_layer)
            .init();

        // `log` → `tracing` 桥：捕获 wgpu / winit 等的 log 记录（EnvFilter 控制档位）
        tracing_log::LogTracer::init().ok();
    }

    // 桌面：控制台输出层（Android 分支不用它——真机 stdout 是黑洞，且未使用的
    // `fmt::layer()` 会让类型推断失败 E0282）
    #[cfg(not(target_os = "android"))]
    {
        let stdout_layer = fmt::layer().compact();

        tracing_subscriber::registry()
            .with(level_filter)
            .with(env_filter)
            .with(stdout_layer)
            .with(file_layer)
            .init();

        // `log` → `tracing` 桥：捕获 wgpu 等依赖的 log 记录（RUST_LOG 控制档位）
        tracing_log::LogTracer::init().ok();
    }

    // 安装 panic hook
    install_panic_hook();
}

/// 构造环境过滤指令（桌面：运行期 `RUST_LOG`，缺省 `info`）。
#[cfg(not(target_os = "android"))]
fn default_env_filter() -> EnvFilter {
    // 当环境变量 'RUST_LOG' 未指定时，默认为 INFO+
    EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"))
}

/// 构造环境过滤指令（Android）。
///
/// Android 应用进程拿不到可用的 `RUST_LOG`，改为**编译期固化**：
/// `RUST_LOG=debug ./scripts/build-android.sh` 会把指令烘进二进制。未指定时
/// debug 构建给 `debug`、release 给 `info`。
#[cfg(target_os = "android")]
fn default_env_filter() -> EnvFilter {
    let baked = option_env!("RUST_LOG");
    EnvFilter::new(baked.unwrap_or(if cfg!(debug_assertions) {
        "debug"
    } else {
        "info"
    }))
}

/// 启动文件日志
///
/// 在 `{log_dir}/` 下创建日志文件，启动后台线程异步写入。
/// 清理超过保留份数的旧日志文件。
///
/// 必须在 `init()` 之后调用，因为需要 tracing subscriber 已初始化。
pub fn start_file_logging(log_dir: PathBuf, retention: usize) {
    LOG_RETENTION.store(retention, Ordering::Relaxed);

    // 确保日志目录存在
    if let Err(e) = fs::create_dir_all(&log_dir) {
        tracing::warn!("创建日志目录失败: {}", e);
        return;
    }

    // 清理旧日志文件
    cleanup_old_logs(&log_dir, retention);

    // 保存日志目录路径（供 panic hook 直接写入）
    let _ = LOG_DIR.set(log_dir.clone());

    // 创建 mpsc 通道
    let (sender, receiver) = mpsc::channel::<String>();
    let (_shutdown_tx, shutdown_rx) = mpsc::channel::<()>();

    let _ = LOG_SENDER.set(sender);

    // 启动后台写入线程
    let log_dir_for_thread = log_dir.clone();
    thread::Builder::new()
        .name("lumino-log-writer".into())
        .spawn(move || {
            let timestamp = chrono::Local::now().format("%Y%m%d_%H%M%S");
            let log_path = log_dir_for_thread.join(format!("lumino_{}.log", timestamp));

            let mut file = match fs::File::create(&log_path) {
                Ok(f) => f,
                Err(e) => {
                    eprintln!("[lumino] 无法创建日志文件 {}: {}", log_path.display(), e);
                    return;
                }
            };

            // 写入日志文件头
            let _ = writeln!(file, "--- Lumino Log Start: {} ---", chrono::Local::now());

            // 接收日志消息并写入文件
            loop {
                // 使用 select 风格：优先处理日志消息，检查关闭信号
                if shutdown_rx.try_recv().is_ok() {
                    // 收到关闭信号，写入最后一条消息后退出
                    let _ = writeln!(file, "--- Lumino Log End: {} ---", chrono::Local::now());
                    let _ = file.flush();
                    break;
                }

                // 阻塞接收日志消息
                match receiver.recv() {
                    Ok(msg) => {
                        if let Err(e) = write!(file, "{}", msg) {
                            eprintln!("[lumino] 写入日志失败: {}", e);
                            break;
                        }
                        if let Err(e) = file.flush() {
                            eprintln!("[lumino] 刷新日志失败: {}", e);
                            break;
                        }
                    }
                    Err(_) => {
                        // 发送端已断开，退出
                        break;
                    }
                }
            }
        })
        .ok();

    tracing::info!("文件日志已启动，存储目录: {}", log_dir.display());
}

/// 更新日志保留份数
///
/// 实际清理在下次启动时执行。
#[allow(dead_code)]
pub fn update_retention(retention: usize) {
    LOG_RETENTION.store(retention, Ordering::Relaxed);
}

/// 获取当前日志保留份数
#[allow(dead_code)]
pub fn retention_count() -> usize {
    LOG_RETENTION.load(Ordering::Relaxed)
}

/// 清理旧日志文件，仅保留最新的 `retention` 份
fn cleanup_old_logs(log_dir: &PathBuf, retention: usize) {
    if retention == 0 {
        return;
    }

    let dir = match fs::read_dir(log_dir) {
        Ok(d) => d,
        Err(_) => return,
    };

    let mut entries: Vec<_> = dir
        .filter_map(|e| e.ok())
        .filter(|e| {
            let name = e.file_name();
            let name_str = name.to_string_lossy();
            name_str.starts_with("lumino_") && name_str.ends_with(".log")
        })
        .collect();

    if entries.len() <= retention {
        return;
    }

    // 按修改时间排序（最旧的在前）
    entries.sort_by_key(|e| e.metadata().ok().and_then(|m| m.modified().ok()));

    // 删除超出保留份数的旧文件
    for entry in entries.iter().take(entries.len() - retention) {
        if let Err(e) = fs::remove_file(entry.path()) {
            eprintln!(
                "[lumino] 删除旧日志文件失败 {}: {}",
                entry.path().display(),
                e
            );
        }
    }
}

/// 扫描尚未归档的崩溃日志（`crash_*.log`），按文件名（时间）升序。
pub fn pending_crash_logs(log_dir: &Path) -> Vec<PathBuf> {
    let Ok(dir) = fs::read_dir(log_dir) else {
        return Vec::new();
    };
    let mut paths: Vec<PathBuf> = dir
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .filter(|path| {
            path.is_file()
                && path
                    .file_name()
                    .map(|name| {
                        let name = name.to_string_lossy();
                        name.starts_with("crash_") && name.ends_with(".log")
                    })
                    .unwrap_or(false)
        })
        .collect();
    paths.sort();
    paths
}

/// 把崩溃日志移入 `logs/crash-archive/`，返回归档目录。
///
/// 归档即“已告知”标记：下次启动扫描根目录时不会再看到它们，因此不会重复提示。
pub fn archive_crash_logs(log_dir: &Path, paths: &[PathBuf]) -> io::Result<PathBuf> {
    let archive_dir = log_dir.join("crash-archive");
    fs::create_dir_all(&archive_dir)?;

    for path in paths {
        if !path.is_file() {
            continue;
        }
        let Some(name) = path.file_name() else {
            continue;
        };
        let mut candidate = archive_dir.join(name);
        let stem = path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "crash".to_string());
        let mut index = 1;
        while candidate.exists() {
            candidate = archive_dir.join(format!("{stem}-{index}.log"));
            index += 1;
        }
        fs::rename(path, candidate)?;
    }

    Ok(archive_dir)
}

/// 打开日志目录（平台原生文件管理器）。
pub fn open_log_dir(log_dir: &Path) -> io::Result<()> {
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("explorer")
            .arg(log_dir)
            .spawn()?;
        return Ok(());
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open").arg(log_dir).spawn()?;
        return Ok(());
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::process::Command::new("xdg-open")
            .arg(log_dir)
            .spawn()?;
        return Ok(());
    }
    #[allow(unreachable_code)]
    {
        let _ = log_dir;
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "当前平台不支持打开日志目录",
        ))
    }
}

/// 安装 panic hook，捕获 Rust 崩溃信息并写入日志
fn install_panic_hook() {
    let prev_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |panic_info| {
        let location = panic_info
            .location()
            .map(|l| format!("{}:{}", l.file(), l.line()))
            .unwrap_or_else(|| "<unknown location>".to_string());

        let payload = if let Some(s) = panic_info.payload().downcast_ref::<&str>() {
            s.to_string()
        } else if let Some(s) = panic_info.payload().downcast_ref::<String>() {
            s.clone()
        } else {
            "Unknown panic payload".to_string()
        };

        // 通过 tracing 写入日志（会同时输出到 stderr 和文件）
        tracing::error!("========== PANIC ==========");
        tracing::error!("Panic at: {}", location);
        tracing::error!("Message: {}", payload);
        tracing::error!("===========================");

        // 同时也尝试直接写入日志文件（确保即使 tracing 不可用也能记录）
        if let Some(log_dir) = LOG_DIR.get() {
            let timestamp = chrono::Local::now().format("%Y%m%d_%H%M%S");
            let crash_log_path = log_dir.join(format!("crash_{}.log", timestamp));
            if let Ok(mut f) = fs::File::create(&crash_log_path) {
                let backtrace = std::backtrace::Backtrace::force_capture();
                let _ = writeln!(f, "========== PANIC ==========");
                let _ = writeln!(f, "Timestamp: {}", chrono::Local::now());
                let _ = writeln!(f, "Panic at: {}", location);
                let _ = writeln!(f, "Message: {}", payload);
                let _ = writeln!(f, "Backtrace:\n{backtrace}");
                let _ = writeln!(f, "===========================");
            }
        }

        // 调用原始 hook（stderr 输出 + backtrace）
        prev_hook(panic_info);
    }));
}
#[cfg(test)]
mod tests;
