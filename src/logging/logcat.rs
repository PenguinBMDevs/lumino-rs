//! Android logcat 出口：把 tracing 事件按**真实级别**写进 logcat。
//!
//! # 为什么链路要绕一圈
//!
//! `log` 门面全进程只能有一个 logger，而本项目有两条日志源：
//!
//! - 第三方 crate（wgpu / winit / ...）走 `log`，经 `tracing_log::LogTracer` 进入 tracing；
//! - 本项目走 `tracing`。
//!
//! 两条源都要经过 `EnvFilter` 与 `level_filter` 的统一过滤，因此出口只能放在 tracing
//! 的 `Layer` 上，并且**直接调 liblog 的 `__android_log_write`**：
//!
//! - 若出口写 `log::info!(...)`，而 `log` 门面又被 `LogTracer` 占着，就形成
//!   log→tracing→log 死循环；
//! - 若改由 `android_logger` 占住 `log` 门面，tracing 事件只能借道 `log` 落地，
//!   级别会被压成统一的 I（`adb logcat -s lumino:W` 过滤不到告警）。
//!
//! 直写 liblog 后两个问题同时消失：`log` 门面归 `LogTracer`，tracing 出口走原生调用，
//! logcat 里 ERROR/WARN/INFO/DEBUG/VERBOSE 与 tracing 级别一一对应。
//!
//! # 模块可见性
//!
//! 整个模块仅在 Android 或测试时编译。`Priority` / `priority_of` / `chunks` 是纯逻辑，
//! 不碰 FFI，因此桌面 `cargo nextest` 也能覆盖切段与级别映射；真正写设备的
//! `imp` 子模块 只在 `target_os = "android"` 下参与编译。

use tracing::Level;

/// logcat 单条 payload 上限为 4068 字节（liblog 常量），留余量给切段。
const MAX_MESSAGE_BYTES: usize = 3500;

/// logcat 优先级数值（`android/log.h`，ABI 稳定，2..=6）。
///
/// 不直接复用 `android_log_sys::LogPriority`：纯逻辑部分要在桌面测试里编译，
/// 而 `android_log-sys` 只在 Android 目标下才是依赖。
#[repr(i32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Priority {
    Verbose = 2,
    Debug = 3,
    Info = 4,
    Warn = 5,
    Error = 6,
}

/// tracing 级别 → logcat 优先级。
fn priority_of(level: &Level) -> Priority {
    match *level {
        Level::ERROR => Priority::Error,
        Level::WARN => Priority::Warn,
        Level::INFO => Priority::Info,
        Level::DEBUG => Priority::Debug,
        Level::TRACE => Priority::Verbose,
    }
}

/// 把一条消息切成若干段，保证每段都是合法 UTF-8 且不超过 [`MAX_MESSAGE_BYTES`]。
///
/// 先按行切（logcat 把换行当新一条记录，混在一起会破坏检索），再按字节上限切，
/// 且只在字符边界下刀。空行不产出（避免 logcat 里出现无信息空记录）。
fn chunks(message: &str) -> Vec<&str> {
    let mut segments = Vec::new();
    for line in message.split('\n') {
        let mut rest = line;
        while rest.len() > MAX_MESSAGE_BYTES {
            let mut cut = MAX_MESSAGE_BYTES;
            while !rest.is_char_boundary(cut) {
                cut -= 1;
            }
            segments.push(&rest[..cut]);
            rest = &rest[cut..];
        }
        if !rest.is_empty() {
            segments.push(rest);
        }
    }
    segments
}

/// Android 实装：Layer 与 liblog 调用。
#[cfg(target_os = "android")]
mod imp {
    use std::fmt::Write as _;

    use tracing::field::{Field, Visit};
    use tracing::{Event, Subscriber};
    use tracing_subscriber::layer::{Context, Layer};

    use super::{Priority, chunks, priority_of};

    /// logcat tag：`adb logcat -s lumino` 只看本项目自己的记录。
    const TAG: &std::ffi::CStr = c"lumino";

    /// tracing → logcat 的桥接层。
    pub(crate) struct LogcatLayer;

    impl<S: Subscriber> Layer<S> for LogcatLayer {
        fn on_event(&self, event: &Event<'_>, _ctx: Context<'_, S>) {
            let metadata = event.metadata();
            let mut message = String::with_capacity(160);
            message.push_str(metadata.target());
            message.push_str(": ");
            event.record(&mut FieldVisitor(&mut message));
            write_message(priority_of(metadata.level()), &message);
        }
    }

    /// 把事件字段拼成一行：`message` 原样输出，其余字段写成 ` key=value`。
    struct FieldVisitor<'a>(&'a mut String);

    impl Visit for FieldVisitor<'_> {
        fn record_str(&mut self, field: &Field, value: &str) {
            if field.name() == "message" {
                self.0.push_str(value);
            } else {
                let _ = write!(self.0, " {}={value}", field.name());
            }
        }

        fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
            if field.name() == "message" {
                let _ = write!(self.0, "{value:?}");
            } else {
                let _ = write!(self.0, " {}={value:?}", field.name());
            }
        }
    }

    /// 写入 logcat；超长或含换行的消息按载荷上限切段。
    fn write_message(priority: Priority, message: &str) {
        for chunk in chunks(message) {
            let Ok(text) = std::ffi::CString::new(chunk) else {
                // 消息里含 NUL：liblog 只接受 C 字符串，丢掉这段而不是让日志路径 panic
                continue;
            };
            // SAFETY: `TAG` 与 `text` 都是 NUL 结尾的 C 字符串且在调用期间存活；
            // `__android_log_write` 只读取内容，不保存指针。
            unsafe {
                android_log_sys::__android_log_write(priority as i32, TAG.as_ptr(), text.as_ptr());
            }
        }
    }
}

/// `imp` 的对外唯一出口（桌面测试构建不编译该子模块，故重导出同样按目标门控）。
#[cfg(target_os = "android")]
pub(crate) use imp::LogcatLayer;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_priority_maps_every_tracing_level() {
        assert_eq!(priority_of(&Level::ERROR), Priority::Error);
        assert_eq!(priority_of(&Level::WARN), Priority::Warn);
        assert_eq!(priority_of(&Level::INFO), Priority::Info);
        assert_eq!(priority_of(&Level::DEBUG), Priority::Debug);
        assert_eq!(priority_of(&Level::TRACE), Priority::Verbose);
    }

    #[test]
    fn test_chunks_keeps_short_message_whole() {
        assert_eq!(chunks("启动完成"), vec!["启动完成"]);
        assert!(chunks("").is_empty(), "空消息不产出空记录");
    }

    #[test]
    fn test_chunks_splits_lines() {
        assert_eq!(
            chunks("第一行\n第二行\n\n第三行"),
            vec!["第一行", "第二行", "第三行"]
        );
    }

    #[test]
    fn test_chunks_respects_byte_limit_and_char_boundary() {
        // 3 字节一个汉字：长度取在汉字中间也必须退到字符边界，不得 panic
        let line = "汉".repeat(MAX_MESSAGE_BYTES);
        let parts = chunks(&line);
        assert!(parts.len() > 1, "超长消息必须切段");
        for part in &parts {
            assert!(part.len() <= MAX_MESSAGE_BYTES, "每段不得超过载荷上限");
        }
        assert_eq!(parts.concat(), line, "切段不得丢字或改字");
    }
}
