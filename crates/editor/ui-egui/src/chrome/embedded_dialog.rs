//! 主窗口内的内嵌对话框层（Android 无多窗口）。
//!
//! 视觉与独立 popup 完全一致：仍然由 [`super::dialog_layer`] 画 30px
//! 标题栏和内容；本模块只负责把面板放进指定 `rect`，并用 `egui::Modal`
//! 阻断背景输入。背景保持透明，不压暗主 UI。

use egui::{Color32, Id, Rect};

use crate::icons::IconCache;

use super::model::ChromeModel;

/// 在 `rect`（逻辑坐标）内绘制一个内嵌对话框。
///
/// `ctx` 必须是主窗口的 egui 上下文；同一个上下文里 `Modal` 会把背景层
/// 标记为不可交互，点击/滚轮不会漏到主 UI。
pub fn show(
    ctx: &egui::Context,
    model: &ChromeModel,
    icons: &mut IconCache,
    rect: Rect,
    index: usize,
    background: Color32,
) {
    if rect.width() <= 0.0 || rect.height() <= 0.0 {
        return;
    }

    // 首帧哨兵：确认内嵌层真的进入绘制路径（Android 日志直接可见）。
    static LOGGED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if !LOGGED.swap(true, std::sync::atomic::Ordering::Relaxed) {
        tracing::info!("绘制内嵌对话框: index={index} rect={rect:?}");
    }

    // 不能用 `Modal::default_area`：它以中心为锚点，`fixed_pos` 会把
    // rect.min 当成中心，第一帧偏移后再跳回。这里复刻默认属性，但把
    // pivot 设为左上角，保证面板精确落在 rect 内。
    let area = egui::Area::new(Id::unique(("lumino.embedded-dialog", index)))
        .kind(egui::UiKind::Modal)
        .sense(egui::Sense::hover())
        .pivot(egui::Align2::LEFT_TOP)
        .order(egui::Order::Foreground)
        .interactable(true)
        .fixed_pos(rect.min)
        .constrain_to(ctx.content_rect());
    let _ = egui::Modal {
        area,
        // 不改现有视觉：只阻断输入，不压暗背景。
        backdrop_color: Color32::TRANSPARENT,
        // 面板自己画底色，禁止 Modal 默认 popup 圆角/边框。
        frame: Some(egui::Frame::NONE),
    }
    .show(ctx, |ui| {
        // 让 Area 的尺寸就是面板尺寸；内容用受限子 Ui，保证所有
        // `ui.max_rect()` 与独立窗口里的“整窗”语义一致。
        ui.set_min_size(rect.size());
        let local = Rect::from_min_size(ui.cursor().min, rect.size());
        let mut panel = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(local)
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        panel.set_clip_rect(local);
        // 独立窗口有 surface clear color；内嵌面板必须自己画同源底色，
        // 否则主 UI 会从对话框内容的透明缝隙里透出来。
        panel.painter().rect_filled(local, 0, background);
        super::dialog_layer::show_in(&mut panel, model, icons, local);
    });
}
