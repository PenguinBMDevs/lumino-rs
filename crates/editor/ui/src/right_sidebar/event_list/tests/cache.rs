//! 事件列表页缓存边界用例（自 tests.rs 拆出，控制测试文件行数）。

use super::*;

#[test]
fn test_page_model_cache_is_bounded_and_evicted_pages_rebuild() {
    let mut document = make_document(1);
    let notes: Vec<NoteEvent> = (0..(EVENT_PAGE_SIZE as u32 * 30))
        .map(|index| NoteEvent::new(index, index + 1, 60, 100, 0))
        .collect();
    document.notes[0] = ChunkedList::from_sorted(notes);
    let data = data_with_document(document);
    let tracks = [make_track(0, "Piano", "A01")];
    let mut state = EventListState::new();
    state.set_filter_field(EventListFilterField::Notes, true);
    let first = state.panel_model(make_input(&data, &tracks, 0));
    assert_eq!(first.total_pages, 30);
    for _ in 1..30 {
        state.move_page(1);
        let _ = state.panel_model(make_input(&data, &tracks, 0));
    }
    let model_count = state
        .cache_borrow()
        .pages
        .values()
        .filter(|page| page.model.is_some())
        .count();
    assert!(
        model_count <= super::super::model::MAX_CACHED_PAGE_MODELS,
        "页面模型缓存应有界，实际 {model_count}"
    );
    assert_eq!(state.page(), 29);
    state.set_scope(EventListScope::Track(0));
    let rebuilt_first = state.panel_model(make_input(&data, &tracks, 0));
    assert_eq!(rebuilt_first.page, 0);
    assert_eq!(rebuilt_first.rows.len(), EVENT_PAGE_SIZE);
    assert_eq!(rebuilt_first.rows[0].tick, 0);
}
