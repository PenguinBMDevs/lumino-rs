//! 皮肤安装：主题 + 字体。
//!
//! 主题与字体是 egui 绘制的前置条件，集中到一处，避免各面板只装其一而漂移。

use crate::{fonts, theme};

/// 安装主题与字体；绘制入口每帧调用一次。
pub(crate) fn prepare(ui: &egui::Ui) {
    theme::apply(ui.ctx());
    fonts::install(ui.ctx());
}
