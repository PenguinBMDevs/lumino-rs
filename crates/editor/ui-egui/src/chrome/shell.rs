//! 外壳层：标题栏、状态栏、菜单、对话框接管与叠层。
//!
//! 这些模块只依赖 `chrome` 的公开 re-export 与同组模块；band 编排、
//! `ctx.data` 通道与侧栏留在 `chrome` 根。标题栏 / 状态栏 / 菜单的
//! 模块路径由 `chrome.rs` 原样 re-export，外部调用点不变。

pub(crate) mod dialog_layer;
pub mod egg;
pub mod first_screen;
pub(crate) mod floating;
pub mod menu;
pub(crate) mod overlays;
pub mod popup_titlebar;
pub mod statusbar;
pub mod titlebar;
pub mod toast;
