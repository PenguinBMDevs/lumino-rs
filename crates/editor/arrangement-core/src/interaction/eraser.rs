//! Eraser 工具：拖拽矩形擦除音符

use lumino_message::arrangement_action::ArrangementAction;
use lumino_message::arrangement_event::{ArrangementEvent, ArrangementPointerButton};
use lumino_message::types::geometry::Point2;

use crate::interaction::auto_scroll::auto_scroll_on_drag;
use crate::interaction::geometry::{arrange_snapped_bounds, clamped_local, local_pos};
use crate::interaction::{
    ArrangementInteractionContext, ArrangementInteractionState, InteractionOutput,
};
use crate::viewport::ArrangementViewport;

/// Eraser 工具事件入口。
pub fn handle_eraser_event(
    state: &mut ArrangementInteractionState,
    viewport: &mut ArrangementViewport,
    ctx: &ArrangementInteractionContext<'_>,
) -> InteractionOutput {
    let mut output = InteractionOutput::new();

    match ctx.event {
        ArrangementEvent::ButtonPressed(ArrangementPointerButton::Left) => {
            state.primary_down = true;
            if let Some(pos) = ctx.cursor.position() {
                if !ctx.bounds.contains(pos) {
                    return output;
                }
                let local = local_pos(pos, ctx.bounds);
                let start_tick = viewport.x_to_tick(local.x + viewport.scroll_x);
                let start_track_f = (local.y + viewport.scroll_y) / viewport.lane_height();
                state.eraser_drag = Some(((start_tick, start_track_f), local));
            }
        }
        ArrangementEvent::CursorMoved => {
            if let Some((start_music, _)) = state.eraser_drag
                && let Some(pos) = ctx.cursor.position()
            {
                let local = clamped_local(pos, ctx.bounds);
                state.eraser_drag = Some((start_music, local));

                // 计算拖拽中的框选矩形（GPU 渲染用）
                let start_pixel = Point2::new(
                    viewport.tick_to_x(start_music.0) - viewport.scroll_x,
                    start_music.1 * viewport.lane_height() - viewport.scroll_y,
                );
                let dist = {
                    let v = local - start_pixel;
                    (v.x * v.x + v.y * v.y).sqrt()
                };
                if dist >= 3.0 {
                    let (_, _, _, _, t_start, t_end, track_lo, track_hi) = arrange_snapped_bounds(
                        start_pixel,
                        local,
                        viewport,
                        ctx.precision,
                        ctx.ppq,
                        ctx.time_signatures,
                    );
                    output.push(ArrangementAction::DragSelectionRect(Some((
                        t_start, t_end, track_lo, track_hi,
                    ))));
                } else {
                    output.push(ArrangementAction::DragSelectionRect(None));
                }

                auto_scroll_on_drag(
                    pos,
                    ctx.bounds,
                    viewport,
                    ctx.track_count,
                    &mut state.last_auto_scroll_time,
                    &mut output,
                );
            }
        }
        ArrangementEvent::ButtonReleased(ArrangementPointerButton::Left) => {
            state.primary_down = false;
            output.push(ArrangementAction::DragSelectionRect(None));
            if let Some((start_music, end_local)) = state.eraser_drag.take() {
                let start_pixel = Point2::new(
                    viewport.tick_to_x(start_music.0) - viewport.scroll_x,
                    start_music.1 * viewport.lane_height() - viewport.scroll_y,
                );
                let dist = {
                    let v = end_local - start_pixel;
                    (v.x * v.x + v.y * v.y).sqrt()
                };
                if dist >= 3.0 {
                    let (_, _, _, _, t_start, t_end, track_lo, track_hi) = arrange_snapped_bounds(
                        start_pixel,
                        end_local,
                        viewport,
                        ctx.precision,
                        ctx.ppq,
                        ctx.time_signatures,
                    );
                    output.push(ArrangementAction::Erase {
                        tick_start: t_start,
                        tick_end: t_end,
                        track_lo,
                        track_hi,
                    });
                }
            }
        }
        _ => {}
    }

    output
}

#[cfg(test)]
mod tests {
    use super::*;
    use lumino_core::{SnapSpec, Tool};
    use lumino_message::arrangement_event::ArrangementCursor;
    use lumino_message::types::geometry::Rect2;

    /// 构造橡皮擦交互上下文（测试专用）。
    fn ctx<'a>(
        event: &'a ArrangementEvent,
        cursor_pos: Point2,
        bounds: Rect2,
    ) -> ArrangementInteractionContext<'a> {
        ArrangementInteractionContext {
            event,
            bounds,
            cursor: ArrangementCursor::available(cursor_pos),
            current_tool: Tool::Eraser,
            track_count: 4,
            arr_sel_rect: None,
            selected_notes: &[],
            ppq: 480,
            precision: SnapSpec::QUARTER,
            time_signatures: &[],
            ctrl_pressed: false,
            shift_pressed: false,
        }
    }

    /// 画布内按下开始拖拽，且本身不产出动作。
    #[test]
    fn press_inside_starts_drag() {
        let mut state = ArrangementInteractionState::default();
        let mut viewport = ArrangementViewport::default();
        let event = ArrangementEvent::ButtonPressed(ArrangementPointerButton::Left);
        let context = ctx(
            &event,
            Point2::new(100.0, 100.0),
            Rect2::new(0.0, 0.0, 800.0, 600.0),
        );

        let output = handle_eraser_event(&mut state, &mut viewport, &context);

        assert!(state.eraser_drag.is_some(), "画布内按下应开始橡皮拖拽");
        assert!(output.is_empty(), "按下本身不应产出动作");
    }

    /// 画布外按下不开始拖拽。
    #[test]
    fn press_outside_does_not_start() {
        let mut state = ArrangementInteractionState::default();
        let mut viewport = ArrangementViewport::default();
        let event = ArrangementEvent::ButtonPressed(ArrangementPointerButton::Left);
        let context = ctx(
            &event,
            Point2::new(900.0, 100.0),
            Rect2::new(0.0, 0.0, 800.0, 600.0),
        );

        let output = handle_eraser_event(&mut state, &mut viewport, &context);

        assert!(state.eraser_drag.is_none(), "界外按下不应开始拖拽");
        assert!(output.is_empty());
    }

    /// 拖拽过程中发布实时框选矩形。
    #[test]
    fn drag_emits_selection_rect() {
        let bounds = Rect2::new(0.0, 0.0, 800.0, 600.0);
        let mut state = ArrangementInteractionState::default();
        let mut viewport = ArrangementViewport::default();
        let press = ArrangementEvent::ButtonPressed(ArrangementPointerButton::Left);
        let press_ctx = ctx(&press, Point2::new(100.0, 100.0), bounds);
        handle_eraser_event(&mut state, &mut viewport, &press_ctx);

        let move_event = ArrangementEvent::CursorMoved;
        let move_ctx = ctx(&move_event, Point2::new(200.0, 200.0), bounds);
        let output = handle_eraser_event(&mut state, &mut viewport, &move_ctx);

        assert!(
            output
                .iter()
                .any(|action| matches!(action, ArrangementAction::DragSelectionRect(Some(_)))),
            "拖拽应产出实时框选矩形"
        );
    }

    /// 足够长的拖拽在释放时产出 Erase，并清空拖拽与主键状态。
    #[test]
    fn release_emits_erase_and_clears() {
        let bounds = Rect2::new(0.0, 0.0, 800.0, 600.0);
        let mut state = ArrangementInteractionState::default();
        let mut viewport = ArrangementViewport::default();
        let press = ArrangementEvent::ButtonPressed(ArrangementPointerButton::Left);
        let press_ctx = ctx(&press, Point2::new(100.0, 100.0), bounds);
        handle_eraser_event(&mut state, &mut viewport, &press_ctx);

        let move_event = ArrangementEvent::CursorMoved;
        let move_ctx = ctx(&move_event, Point2::new(200.0, 200.0), bounds);
        handle_eraser_event(&mut state, &mut viewport, &move_ctx);

        let release = ArrangementEvent::ButtonReleased(ArrangementPointerButton::Left);
        let release_ctx = ctx(&release, Point2::new(200.0, 200.0), bounds);
        let output = handle_eraser_event(&mut state, &mut viewport, &release_ctx);

        assert!(
            output
                .iter()
                .any(|action| matches!(action, ArrangementAction::DragSelectionRect(None))),
            "释放应清除拖拽预览"
        );
        assert!(
            output
                .iter()
                .any(|action| matches!(action, ArrangementAction::Erase { .. })),
            "足够长的拖拽释放应产出 Erase"
        );
        assert!(state.eraser_drag.is_none(), "释放后拖拽状态应清空");
        assert!(!state.primary_down, "释放后主键状态应复位");
    }

    /// 小于 3px 的微小拖拽不产出 Erase。
    #[test]
    fn tiny_drag_does_not_erase() {
        let bounds = Rect2::new(0.0, 0.0, 800.0, 600.0);
        let mut state = ArrangementInteractionState::default();
        let mut viewport = ArrangementViewport::default();
        let press = ArrangementEvent::ButtonPressed(ArrangementPointerButton::Left);
        let press_ctx = ctx(&press, Point2::new(100.0, 100.0), bounds);
        handle_eraser_event(&mut state, &mut viewport, &press_ctx);

        let release = ArrangementEvent::ButtonReleased(ArrangementPointerButton::Left);
        let release_ctx = ctx(&release, Point2::new(101.0, 101.0), bounds);
        let output = handle_eraser_event(&mut state, &mut viewport, &release_ctx);

        assert!(
            !output
                .iter()
                .any(|action| matches!(action, ArrangementAction::Erase { .. })),
            "小于 3px 的拖拽不应擦除"
        );
    }
}
