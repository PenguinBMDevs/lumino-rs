//! winit 坐标与光标图标的最小转换。
//!
//! 只保留仍在使用的三条：
//! - 物理坐标 → 逻辑坐标（`CursorMoved` / `Touch`）；
//! - 上一代 的 `mouse::Interaction` → winit 光标图标（画布光标反馈）；
//! - 同一份 `Interaction` → egui 光标图标（画布 hover `Response`，egui 负责落地）。
//!
//! 映射表与 旧版 0.14 `winit/src/conversion.rs` 逐项一致，避免图标语义漂移。

use lumino_ui_core::geom::mouse::Interaction;

/// 物理坐标 → 逻辑坐标。
pub(crate) fn cursor_position(
    position: winit::dpi::PhysicalPosition<f64>,
    scale: f32,
) -> lumino_ui_core::geom::Point {
    lumino_ui_core::geom::Point::new(
        (position.x / f64::from(scale)) as f32,
        (position.y / f64::from(scale)) as f32,
    )
}

/// 上一代 鼠标交互 → winit 光标图标（`None` = 隐藏光标）。
pub(crate) fn mouse_interaction(interaction: Interaction) -> Option<winit::window::CursorIcon> {
    use winit::window::CursorIcon;

    let icon = match interaction {
        Interaction::Hidden => return None,
        Interaction::None | Interaction::Idle => CursorIcon::Default,
        Interaction::ContextMenu => CursorIcon::ContextMenu,
        Interaction::Help => CursorIcon::Help,
        Interaction::Pointer => CursorIcon::Pointer,
        Interaction::Progress => CursorIcon::Progress,
        Interaction::Wait => CursorIcon::Wait,
        Interaction::Cell => CursorIcon::Cell,
        Interaction::Crosshair => CursorIcon::Crosshair,
        Interaction::Text => CursorIcon::Text,
        Interaction::Alias => CursorIcon::Alias,
        Interaction::Copy => CursorIcon::Copy,
        Interaction::Move => CursorIcon::Move,
        Interaction::NoDrop => CursorIcon::NoDrop,
        Interaction::NotAllowed => CursorIcon::NotAllowed,
        Interaction::Grab => CursorIcon::Grab,
        Interaction::Grabbing => CursorIcon::Grabbing,
        Interaction::ResizingHorizontally => CursorIcon::EwResize,
        Interaction::ResizingVertically => CursorIcon::NsResize,
        Interaction::ResizingDiagonallyUp => CursorIcon::NeswResize,
        Interaction::ResizingDiagonallyDown => CursorIcon::NwseResize,
        Interaction::ResizingColumn => CursorIcon::ColResize,
        Interaction::ResizingRow => CursorIcon::RowResize,
        Interaction::AllScroll => CursorIcon::AllScroll,
        Interaction::ZoomIn => CursorIcon::ZoomIn,
        Interaction::ZoomOut => CursorIcon::ZoomOut,
    };

    Some(icon)
}

/// 上一代 鼠标交互 → egui 光标图标。
///
/// 与 [`mouse_interaction`] 是同一份语义的两个目标类型，必须逐项对齐：
/// winit 负责「宿主直接写窗口光标」，egui 负责「画布 hover `Response` 落地」。
/// `Hidden` 映射到 [`egui::CursorIcon::None`]：egui-winit 收到它会隐藏系统光标。
pub(crate) fn interaction_to_egui(interaction: Interaction) -> egui::CursorIcon {
    use egui::CursorIcon;

    match interaction {
        Interaction::Hidden => CursorIcon::None,
        Interaction::None | Interaction::Idle => CursorIcon::Default,
        Interaction::ContextMenu => CursorIcon::ContextMenu,
        Interaction::Help => CursorIcon::Help,
        Interaction::Pointer => CursorIcon::PointingHand,
        Interaction::Progress => CursorIcon::Progress,
        Interaction::Wait => CursorIcon::Wait,
        Interaction::Cell => CursorIcon::Cell,
        Interaction::Crosshair => CursorIcon::Crosshair,
        Interaction::Text => CursorIcon::Text,
        Interaction::Alias => CursorIcon::Alias,
        Interaction::Copy => CursorIcon::Copy,
        Interaction::Move => CursorIcon::Move,
        Interaction::NoDrop => CursorIcon::NoDrop,
        Interaction::NotAllowed => CursorIcon::NotAllowed,
        Interaction::Grab => CursorIcon::Grab,
        Interaction::Grabbing => CursorIcon::Grabbing,
        Interaction::ResizingHorizontally => CursorIcon::ResizeHorizontal,
        Interaction::ResizingVertically => CursorIcon::ResizeVertical,
        Interaction::ResizingDiagonallyUp => CursorIcon::ResizeNeSw,
        Interaction::ResizingDiagonallyDown => CursorIcon::ResizeNwSe,
        Interaction::ResizingColumn => CursorIcon::ResizeColumn,
        Interaction::ResizingRow => CursorIcon::ResizeRow,
        Interaction::AllScroll => CursorIcon::AllScroll,
        Interaction::ZoomIn => CursorIcon::ZoomIn,
        Interaction::ZoomOut => CursorIcon::ZoomOut,
    }
}

#[cfg(test)]
mod tests {
    use super::{interaction_to_egui, mouse_interaction};
    use lumino_ui_core::geom::mouse::Interaction;

    /// 两份映射必须对「隐藏光标」给出一致语义：
    /// winit 侧是 `None`（调用方据此 `set_cursor_visible(false)`），
    /// egui 侧是 `CursorIcon::None`（`egui-winit` 据此隐藏光标）。
    #[test]
    fn hidden_maps_to_none_in_both_targets() {
        assert_eq!(mouse_interaction(Interaction::Hidden), None);
        assert_eq!(
            interaction_to_egui(Interaction::Hidden),
            egui::CursorIcon::None
        );
    }

    /// egui 没有 `ContextMenu` 以外的歧义项：逐项对照关键几项，防止手工改表时漏一处。
    #[test]
    fn common_icons_match_winit_semantics() {
        use egui::CursorIcon;
        use winit::window::CursorIcon as WinitIcon;

        let pairs = [
            (
                Interaction::Pointer,
                WinitIcon::Pointer,
                CursorIcon::PointingHand,
            ),
            (
                Interaction::ResizingHorizontally,
                WinitIcon::EwResize,
                CursorIcon::ResizeHorizontal,
            ),
            (
                Interaction::ResizingVertically,
                WinitIcon::NsResize,
                CursorIcon::ResizeVertical,
            ),
            (
                Interaction::ResizingDiagonallyUp,
                WinitIcon::NeswResize,
                CursorIcon::ResizeNeSw,
            ),
            (
                Interaction::ResizingDiagonallyDown,
                WinitIcon::NwseResize,
                CursorIcon::ResizeNwSe,
            ),
            (Interaction::Text, WinitIcon::Text, CursorIcon::Text),
            (Interaction::Grab, WinitIcon::Grab, CursorIcon::Grab),
        ];

        for (interaction, winit, egui) in pairs {
            assert_eq!(
                mouse_interaction(interaction),
                Some(winit),
                "{interaction:?}"
            );
            assert_eq!(interaction_to_egui(interaction), egui, "{interaction:?}");
        }
    }
}
