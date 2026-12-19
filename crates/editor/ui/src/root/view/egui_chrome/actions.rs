//! 外壳动作层：动作计划与工具栏 / 菜单翻译。
//!
//! 只做 `lumino_ui_egui` 动作 → 生产 `Message` 的翻译；绘制顺序与几何
//! 仍在 band 侧。`apply_actions` 的公开方法由 `Host` 调用，路径不变。

pub(crate) mod apply_actions;
pub(crate) mod menu;
pub(crate) mod toolbar;
