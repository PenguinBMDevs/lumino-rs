//! winit 坐标与光标图标的最小转换。
//!
//! 只保留仍在使用的两条：
//! - 物理坐标 → 逻辑坐标（`CursorMoved` / `Touch`）；
//! - 上一代 的 `mouse::Interaction` → egui 光标图标（画布 hover `Response`，
//!   由 `egui-winit` 写系统光标）。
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

/// 上一代 鼠标交互 → egui 光标图标。
///
/// 这是画布光标的唯一映射：宿主不再直接写 `set_cursor`，而是把结果放进
/// 画布 hover `Response`，由 `egui_winit::State::handle_platform_output` 落地。
/// `Hidden` 映射到 [`egui::CursorIcon::None`]：`egui-winit` 收到它会隐藏系统光标。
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
    use super::interaction_to_egui;
    use lumino_ui_core::geom::mouse::Interaction;

    /// 画布光标的语义表：`Hidden` 是唯一隐藏光标的取值，对角缩放的方向不能反。
    ///
    /// 宿主不再有第二份 winit 映射；这张表就是唯一真相，改表必须改测试。
    #[test]
    fn interaction_maps_to_egui_cursor() {
        use egui::CursorIcon;

        let cases = [
            (Interaction::Hidden, CursorIcon::None),
            (Interaction::None, CursorIcon::Default),
            (Interaction::Idle, CursorIcon::Default),
            (Interaction::Pointer, CursorIcon::PointingHand),
            (Interaction::Text, CursorIcon::Text),
            (Interaction::Crosshair, CursorIcon::Crosshair),
            (Interaction::Grab, CursorIcon::Grab),
            (Interaction::Grabbing, CursorIcon::Grabbing),
            (Interaction::NotAllowed, CursorIcon::NotAllowed),
            (Interaction::AllScroll, CursorIcon::AllScroll),
            (
                Interaction::ResizingHorizontally,
                CursorIcon::ResizeHorizontal,
            ),
            (Interaction::ResizingVertically, CursorIcon::ResizeVertical),
            (Interaction::ResizingDiagonallyUp, CursorIcon::ResizeNeSw),
            (Interaction::ResizingDiagonallyDown, CursorIcon::ResizeNwSe),
            (Interaction::ResizingColumn, CursorIcon::ResizeColumn),
            (Interaction::ResizingRow, CursorIcon::ResizeRow),
            (Interaction::ZoomIn, CursorIcon::ZoomIn),
            (Interaction::ZoomOut, CursorIcon::ZoomOut),
        ];

        for (interaction, expected) in cases {
            assert_eq!(
                interaction_to_egui(interaction),
                expected,
                "{interaction:?}"
            );
        }
    }
}
