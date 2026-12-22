//! Tracy 性能剖析插桩（`tracy` feature；未启用时零开销）。
//!
//! 与根 crate / `lumino-gfx` / `lumino-ui-editor` 同一套宏语义（`macro_rules!`
//! 无法跨 crate 复用，保持小份重复优于引入公共 crate）。
//!
//! 使用约定：块级宏不要直接放进 `if` / `while` 条件——未启用 `tracy` feature
//! 时展开为块表达式，会触发 `clippy::blocks_in_conditions`；先绑定到变量再判断。

/// 块级 zone：`$body` 的执行耗时计入同名 Tracy zone，并原样返回其值。
#[cfg(feature = "tracy")]
macro_rules! tracy_zone {
    ($name:literal, $body:block) => {{
        let _tracy_span = tracy_client::Client::running()
            .map(|client| client.span(tracy_client::span_location!($name), 0));
        $body
    }};
}

/// 未启用 Tracy：原样执行 `$body`。
#[cfg(not(feature = "tracy"))]
macro_rules! tracy_zone {
    ($name:literal, $body:block) => {
        $body
    };
}

/// 语句级 zone：当前作用域 RAII，离开作用域时结束。
#[cfg(feature = "tracy")]
macro_rules! tracy_span {
    ($name:literal) => {
        let _tracy_span = tracy_client::Client::running()
            .map(|client| client.span(tracy_client::span_location!($name), 0));
    };
}

/// 未启用 Tracy：空语句。
#[cfg(not(feature = "tracy"))]
macro_rules! tracy_span {
    ($name:literal) => {};
}

/// 标量曲线（Tracy Plot）：`$value` 为任意可转 `f64` 的数值。
#[cfg(feature = "tracy")]
macro_rules! tracy_plot {
    ($name:literal, $value:expr) => {
        if let Some(client) = tracy_client::Client::running() {
            client.plot(tracy_client::plot_name!($name), ($value) as f64);
        }
    };
}

/// 未启用 Tracy：只对表达式求值一次（保持副作用语义，避免行为差异）。
#[cfg(not(feature = "tracy"))]
macro_rules! tracy_plot {
    ($name:literal, $value:expr) => {{
        let _ = &$value;
    }};
}

pub(crate) use tracy_plot;
pub(crate) use tracy_span;
pub(crate) use tracy_zone;
