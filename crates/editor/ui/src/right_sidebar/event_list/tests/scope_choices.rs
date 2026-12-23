//! EVENTLIST-P1：作用域选项单槽缓存回归（页重建零重算、键变化失效）。

use super::*;

#[test]
fn test_scope_choices_reused_across_page_rebuilds() {
    let tracks = vec![make_track(0, "A", "A"), make_track(1, "B", "B")];
    let state = EventListState::new();
    let mut data = data_with_document(make_document(2));
    let first = state.panel_model(make_input(&data, &tracks, 0));
    // 模拟流式编辑：仅音符代次递增触发页重建，选项缓存键不变
    data.track_notes_gen += 1;
    let second = state.panel_model(make_input(&data, &tracks, 0));
    assert!(
        Arc::ptr_eq(&first.scope_choices, &second.scope_choices),
        "同键时选项表应零构建复用同一 Arc（流式编辑逐帧重建不重算标签）"
    );
}

#[test]
fn test_scope_choices_cache_invalidates_on_revision_and_language() {
    let tracks = vec![make_track(0, "A", "A"), make_track(1, "B", "B")];
    let state = EventListState::new();
    let data = data_with_document(make_document(2));
    let zh = state.panel_model(make_input(&data, &tracks, 0));

    // 修订代次变化（改名）→ 槽位失效重建，标签跟随新名
    let renamed = vec![make_track(0, "A", "A"), make_track(1, "Bee", "Bee")];
    let mut input = make_input(&data, &renamed, 0);
    input.tracks_revision = 1;
    let renamed_model = state.panel_model(input);
    assert!(!Arc::ptr_eq(
        &zh.scope_choices,
        &renamed_model.scope_choices
    ));
    assert!(
        renamed_model.scope_choices.iter().any(|c| c.label == "Bee"),
        "代次变化后标签应跟随新名"
    );

    // 语言切换 → 槽位失效重建（全局标签译为英文）
    let mut en_input = make_input(&data, &renamed, 0);
    en_input.tracks_revision = 1;
    en_input.language = Language::EnUs;
    let en = state.panel_model(en_input);
    assert!(!Arc::ptr_eq(
        &renamed_model.scope_choices,
        &en.scope_choices
    ));
    assert_eq!(en.scope_choices[0].label, "Global");
}
