use serde::{Deserialize, Serialize};

/// 协作同步音符（按值引用，含音轨索引）。
///
/// 身份即音乐内容 `(tick, key, length, velocity, channel)`；
/// 操作者标识由信封 `user_id + timestamp` 承载，不再使用音符级全局 ID。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncNote {
    /// 起始 tick
    pub tick: f32,
    /// 音高（键号）
    pub key: u16,
    /// 音符时值（长度）
    pub length: f32,
    /// 力度
    pub velocity: u8,
    /// 通道
    pub channel: u8,
    /// 音轨索引
    pub track_index: usize,
}

/// 音符批量操作
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NoteBatchOperation {
    /// 操作类型
    pub action: NoteAction,
    /// 参与操作的音乐符集合
    pub notes: Vec<SyncNote>,
    /// 源音轨索引（移动/复制时使用）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_track: Option<usize>,
    /// 目标音轨索引（移动/复制时使用）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_track: Option<usize>,
    /// tick 偏移量（移动时使用）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tick_offset: Option<f32>,
    /// 键号偏移量（移动时使用）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key_offset: Option<i16>,
    /// 操作时间戳
    pub timestamp: u64,
}

/// 音符操作类型
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NoteAction {
    /// 添加
    Add,
    /// 更新
    Update,
    /// 删除
    Delete,
    /// 移动
    Move,
    /// 复制
    Copy,
    /// 粘贴
    Paste,
}

#[cfg(test)]
mod tests {
    use super::{NoteAction, NoteBatchOperation, SyncNote};

    /// 构造一条字段完整、无歧义的同步音符，供各 wire 契约测试复用。
    fn sample_note() -> SyncNote {
        SyncNote {
            tick: 480.0,
            key: 60,
            length: 240.0,
            velocity: 96,
            channel: 9,
            track_index: 3,
        }
    }

    /// SyncNote 的 camelCase 字段（尤其 trackIndex）与 round-trip 一致性。
    #[test]
    fn test_sync_note_round_trip() {
        let note = sample_note();
        let value = serde_json::to_value(&note).expect("序列化 SyncNote 失败");
        assert_eq!(value["trackIndex"], 3, "track_index 必须以 trackIndex 上线");
        assert_eq!(value["tick"], 480.0);
        assert_eq!(value["key"], 60);
        assert_eq!(value["length"], 240.0);
        assert_eq!(value["velocity"], 96);
        assert_eq!(value["channel"], 9);

        let restored: SyncNote =
            serde_json::from_value(value.clone()).expect("反序列化 SyncNote 失败");
        let value_again = serde_json::to_value(&restored).expect("重新序列化 SyncNote 失败");
        assert_eq!(value, value_again, "SyncNote round-trip 后 wire 必须一致");
    }

    /// NoteBatchOperation round-trip：有值字段必须原样往返。
    #[test]
    fn test_note_batch_operation_round_trip() {
        let operation = NoteBatchOperation {
            action: NoteAction::Copy,
            notes: vec![sample_note()],
            source_track: Some(0),
            target_track: Some(1),
            tick_offset: Some(120.0),
            key_offset: Some(-3),
            timestamp: 123,
        };
        let value = serde_json::to_value(&operation).expect("序列化 NoteBatchOperation 失败");
        let restored: NoteBatchOperation =
            serde_json::from_value(value.clone()).expect("反序列化 NoteBatchOperation 失败");
        let value_again =
            serde_json::to_value(&restored).expect("重新序列化 NoteBatchOperation 失败");
        assert_eq!(value, value_again, "round-trip 后 wire 一致");
    }

    /// skip_serializing_if 契约：可选字段为 None 时不得出现在 wire 上。
    #[test]
    fn test_note_batch_operation_omits_none_fields() {
        let operation = NoteBatchOperation {
            action: NoteAction::Delete,
            notes: vec![sample_note()],
            source_track: None,
            target_track: None,
            tick_offset: None,
            key_offset: None,
            timestamp: 456,
        };
        let value = serde_json::to_value(&operation).expect("序列化 NoteBatchOperation 失败");
        let object = value
            .as_object()
            .expect("NoteBatchOperation 应序列化为对象");

        assert!(!object.contains_key("sourceTrack"), "None 时应省略");
        assert!(!object.contains_key("targetTrack"), "None 时应省略");
        assert!(!object.contains_key("tickOffset"), "None 时应省略");
        assert!(!object.contains_key("keyOffset"), "None 时应省略");
    }

    /// NoteAction 全部变体必须使用小写 wire 值，并可原样反序列化。
    #[test]
    fn test_note_action_lowercase_wire_values() {
        let cases = [
            (NoteAction::Add, "add"),
            (NoteAction::Update, "update"),
            (NoteAction::Delete, "delete"),
            (NoteAction::Move, "move"),
            (NoteAction::Copy, "copy"),
            (NoteAction::Paste, "paste"),
        ];
        for (action, expected) in cases {
            let value = serde_json::to_value(&action).expect("序列化 NoteAction 失败");
            assert_eq!(value.as_str(), Some(expected), "{expected} 应为 wire 值");
            let restored: NoteAction =
                serde_json::from_value(value).expect("反序列化 NoteAction 失败");
            assert_eq!(restored, action, "wire 值 {expected} 应还原为原变体");
        }
    }
}
