//! 事件列表行渲染单元测试（自 rows.rs 拆出，控制主文件长度）。

use super::*;

use crate::chrome::model::EventListRowAnchorModel;

#[test]
fn test_row_selection_range_normalizes_direction() {
    let down = RowSelection {
        anchor: 1,
        focus: 4,
    };
    assert_eq!(down.range().collect::<Vec<_>>(), vec![1, 2, 3, 4]);
    let up = RowSelection {
        anchor: 4,
        focus: 1,
    };
    assert_eq!(up.range().collect::<Vec<_>>(), vec![1, 2, 3, 4]);
    assert_eq!(RowSelection::new(2).range().collect::<Vec<_>>(), vec![2]);
}

#[test]
fn test_row_index_at_uses_scroll_offset_and_clamps() {
    let rect = Rect::from_min_size(Pos2::new(10.0, 100.0), Vec2::new(200.0, 100.0));
    // 视口滚动 22px 后，视口顶部对应第 1 行。
    let top_row = row_index_at(Pos2::new(20.0, 100.0), rect, 8, 22.0);
    assert_eq!(top_row, Some(1));
    let middle = row_index_at(Pos2::new(20.0, 134.0), rect, 8, 22.0);
    assert_eq!(middle, Some(2));
    // 拖出上下边界时钳制到首 / 末可见行，不选中未显示行。
    assert_eq!(row_index_at(Pos2::new(20.0, 50.0), rect, 8, 22.0), Some(1));
    assert_eq!(row_index_at(Pos2::new(20.0, 300.0), rect, 8, 22.0), Some(5));
    assert_eq!(row_index_at(Pos2::new(20.0, 100.0), rect, 0, 0.0), None);
}

#[test]
fn test_selection_notes_skips_non_note_rows_and_orders_from_anchor() {
    use crate::chrome::model::EventListNoteRef;

    let row = |tick: u32, key: u8, has_note: bool| EventListRowModel {
        position: String::new(),
        kind: String::new(),
        cells: Vec::new(),
        editable_kind: None,
        allow_bend: true,
        row_ref: EventListRowRef::Other,
        anchor: EventListRowAnchorModel::default(),
        tick,
        track: Some(1),
        note: has_note.then_some(EventListNoteRef {
            start_tick: tick,
            end_tick: tick + 10,
            key,
            velocity: 100,
            release_velocity: 0,
            channel: 0,
        }),
        selected: false,
    };
    let rows = vec![row(0, 60, true), row(10, 61, false), row(20, 62, true)];
    let selection = RowSelection {
        anchor: 2,
        focus: 0,
    };
    let notes = selection_notes(&rows, selection);
    assert_eq!(
        notes.iter().map(|note| note.note.key).collect::<Vec<_>>(),
        vec![62, 60],
        "向上拖拽应按锚点到焦点顺序收集，并跳过非音符行"
    );
    assert!(notes.iter().all(|note| note.track == Some(1)));
}

#[test]
fn test_selection_state_clears_when_view_key_changes() {
    let ctx = Context::default();
    let (state, dirty) = load_selection(&ctx, 7, 0, 3);
    assert!(dirty, "首次写入应标记脏");
    assert!(state.selection.is_none());
    let mut state = state;
    state.selection = Some(RowSelection {
        anchor: 0,
        focus: 1,
    });
    state.dragging = true;
    save_selection(&ctx, &state);
    assert_eq!(selected_rows(&ctx), vec![0, 1]);
    let (reset, dirty) = load_selection(&ctx, 8, 0, 3);
    assert!(dirty, "内容版本变化应清空选中");
    assert!(reset.selection.is_none());
    assert!(!reset.dragging);
    save_selection(&ctx, &reset);
    assert!(selected_rows(&ctx).is_empty());
}

#[test]
fn test_selection_state_clears_when_selection_epoch_changes() {
    let ctx = Context::default();
    let (state, _) = load_selection(&ctx, 7, 0, 4);
    let mut state = state;
    state.selection = Some(RowSelection {
        anchor: 1,
        focus: 2,
    });
    state.dragging = true;
    save_selection(&ctx, &state);
    // 同版内容、卷帘外部选区代次变化：临时区间作废，改信生产侧行标记
    let (reset, dirty) = load_selection(&ctx, 7, 1, 4);
    assert!(dirty, "代次变化应标记脏");
    assert!(reset.selection.is_none(), "代次变化应清空临时选中区间");
    assert!(!reset.dragging);
    assert_eq!(reset.selection_epoch, Some(1));
    save_selection(&ctx, &reset);
    // 代次不变时再次读取不清空（列表自身拖拽不递增代次，区间可保留）
    let mut again = reset;
    again.selection = Some(RowSelection::new(0));
    save_selection(&ctx, &again);
    let (kept, dirty) = load_selection(&ctx, 7, 1, 4);
    assert!(!dirty, "同代次读取不应标记脏");
    assert_eq!(kept.selection, Some(RowSelection::new(0)));
}

fn ctx_row(tick: u32, key: u8, has_note: bool, selected: bool) -> EventListRowModel {
    use crate::chrome::model::EventListNoteRef;

    EventListRowModel {
        position: String::new(),
        kind: String::new(),
        cells: Vec::new(),
        editable_kind: None,
        allow_bend: true,
        row_ref: EventListRowRef::Other,
        anchor: EventListRowAnchorModel::default(),
        tick,
        track: Some(1),
        note: has_note.then_some(EventListNoteRef {
            start_tick: tick,
            end_tick: tick + 10,
            key,
            velocity: 100,
            release_velocity: 0,
            channel: 0,
        }),
        selected,
    }
}

#[test]
fn test_context_menu_notes_inside_temp_range_returns_range() {
    let rows = vec![
        ctx_row(0, 60, true, false),
        ctx_row(10, 61, false, false),
        ctx_row(20, 62, true, false),
    ];
    let selection = RowSelection {
        anchor: 0,
        focus: 2,
    };
    let notes = context_menu_notes(&rows, Some(selection), 2);
    assert_eq!(
        notes.iter().map(|note| note.note.key).collect::<Vec<_>>(),
        vec![60, 62],
        "右键行在临时选区内应返回整段选区音符（跳过非音符行）"
    );
}

#[test]
fn test_context_menu_notes_outside_range_and_marker_only() {
    let rows = vec![
        ctx_row(0, 60, true, false),
        ctx_row(10, 61, true, true),
        ctx_row(20, 62, false, false),
    ];
    // 行外：返回右键行自身音符
    let single = context_menu_notes(&rows, None, 0);
    assert_eq!(single.len(), 1, "未选中行应单选其自身音符");
    assert_eq!(single[0].note.key, 60);
    // 仅卷帘标记选中（无临时区间）：保持生产侧选区，载荷为空
    let kept = context_menu_notes(&rows, None, 1);
    assert!(kept.is_empty(), "标记选中行应保持既有选区不变");
    // 非音符行在选区外：载荷为空，菜单操作作用于既有选区
    let non_note = context_menu_notes(&rows, None, 2);
    assert!(non_note.is_empty(), "非音符行不应产生音符载荷");
}
