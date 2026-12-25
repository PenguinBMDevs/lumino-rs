//! 事件列表面板模块根
//!
//! 右侧栏事件列表采用「按页 k 路归并 + 源游标缓存」模型，避免全量构建与排序：
//! - [`state`]：作用域、过滤条件、分页状态与缓存键；
//! - [`query`]：各事件源窗口读取、k 路归并、PC / 文本派生索引；
//! - [`format`]：小节位置、拍号、调号、文本等纯格式化逻辑；
//! - [`model`]：把查询结果组装为 `lumino-ui-egui` 可直接渲染的面板模型。

mod format;
mod model;
mod query;
mod shell;
mod state;

pub(crate) use shell::ShellRow;

#[cfg(test)]
mod tests;

pub use format::BarLookup;
pub use model::EventListModelInput;
pub use state::{EventListFilter, EventListFilterField, EventListScope, EventListState};

/// 事件列表每页行数（同时是归并时每个事件源的单页读取窗口大小）。
pub const EVENT_PAGE_SIZE: usize = 300;
