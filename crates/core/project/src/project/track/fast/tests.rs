use super::*;
use crate::project::TrackVisibilitySer;

fn meta(track_id: u16) -> TrackMeta {
    TrackMeta {
        track_id,
        name: "FastTrack".into(),
        channel: 3,
        port: 1,
        visibility: TrackVisibilitySer::Visible,
        solo: false,
        is_drum: false,
        max_tick: 10_000,
    }
}

fn canonical_notes() -> Vec<NoteEvent> {
    let mut notes = Vec::new();
    for i in 0..301u32 {
        let start = (i / 3) * 17 + (i % 2);
        let length = match i % 5 {
            0 => 0,
            1 => 1,
            2 => 127,
            3 => 2047,
            _ => 1 + (i * 13) % 1900,
        };
        notes.push(NoteEvent::new_with_release(
            start,
            start + length,
            (i % 128) as u8,
            ((i * 3) % 128) as u8,
            ((i * 7) % 128) as u8,
            (i % 16) as u8,
        ));
    }
    notes.sort_by_key(|note| note.start_tick);
    notes
}

#[test]
fn fast_single_roundtrip_preserves_every_field() {
    let notes = canonical_notes();
    let expected = notes.clone();
    let chunks = vec![
        notes[..101].to_vec(),
        notes[101..202].to_vec(),
        notes[202..].to_vec(),
    ];
    let list = ChunkedList::from_sorted_chunks(chunks);
    let data = LmtrackData::from_deferred(
        meta(4),
        list,
        expected.len() as u64 * 2,
        expected.len() as u64,
    );
    let bytes = encode_single(&data)
        .expect("编码快速单文件失败")
        .expect("规范音符应可快速编码");
    assert_eq!(&bytes[0..4], FAST_SINGLE_MAGIC);
    let decoded = decode_single(&bytes).expect("解码快速单文件失败");
    assert_eq!(decoded.meta.track_id, 4);
    assert_eq!(decoded.note_count, expected.len() as u64);
    assert_eq!(decoded.event_count, expected.len() as u64 * 2);
    let restored: Vec<NoteEvent> = decoded
        .note_events()
        .expect("快速解码应保持延迟音符")
        .iter()
        .copied()
        .collect();
    assert_eq!(restored, expected, "快速格式必须逐字段无损");
}

#[test]
fn noncanonical_notes_fall_back_to_legacy_losslessly() {
    let notes = vec![
        NoteEvent::new_with_release(0, 2048, 60, 100, 64, 1),
        NoteEvent::new_with_release(10, 20, 200, 128, 5, 0),
    ];
    let expected = notes.clone();
    let data = LmtrackData::from_deferred(meta(2), ChunkedList::from_sorted(notes), 4, 2);
    assert!(
        encode_single(&data).expect("快速编码失败").is_none(),
        "超长/越界字段应回退旧版"
    );
    let legacy_bytes = data.encode().expect("旧版回退编码失败");
    assert_eq!(&legacy_bytes[0..4], b"LMTR");
    let decoded = LmtrackData::decode(&legacy_bytes).expect("旧版回退解码失败");
    assert_eq!(decoded.note_count, 2);
    assert_eq!(decoded.event_count, 4);
    assert_eq!(decoded.meta.track_id, 2);
    let mut project = crate::LuminoProject::new("Fallback");
    project.add_track(decoded);
    let doc = project.to_midi_document().expect("回退音轨重建文档失败");
    let mut restored: Vec<NoteEvent> = doc.track_notes(2).iter().copied().collect();
    restored.sort_by_key(|note| note.start_tick);
    let mut expected_sorted = expected;
    expected_sorted.sort_by_key(|note| note.start_tick);
    assert_eq!(restored, expected_sorted, "旧版回退路径也必须无损");
}
