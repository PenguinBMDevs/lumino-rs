use serde::{Deserialize, Serialize};

/// 项目更新类型
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectUpdate {
    /// 更新类型
    pub update_type: ProjectUpdateType,
    /// 更新数据
    pub data: serde_json::Value,
    /// 更新时间戳
    pub timestamp: u64,
}

/// 项目更新类型
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ProjectUpdateType {
    /// 视图状态变化
    ViewState,
    /// 音轨变化
    Track,
    /// 速度变化
    Tempo,
    /// 拍号变化
    TimeSignature,
    /// 元数据变化
    Metadata,
    /// 全量更新
    Full,
}

// 2026-10-20（审计 §十一）：删除 `ProjectState`。
// 它是服务端下发的「房间全量状态快照」（含 `notes: Vec<NoteBatchOperation>` 与
// `#[serde(flatten)] extra`），挂在 `ServerMessage::{RoomJoined, FullSync}` 上，
// 但两处消费端都以 `..` 丢弃、`extra` 也从未被读取——即「反序列化后即丢弃」的
// 死负载，且构成房间里第二份音符数据（权威是各端 `MidiDocument`）。
// 字段已在消息类型中移除；服务端继续下发 `projectState` 会被 serde 忽略。

#[cfg(test)]
mod tests {
    use super::{ProjectUpdate, ProjectUpdateType};

    /// ProjectUpdateType 的 camelCase wire 值守卫（含两段式 timeSignature）。
    #[test]
    fn test_project_update_type_camel_case_wire_values() {
        let cases = [
            (ProjectUpdateType::ViewState, "viewState"),
            (ProjectUpdateType::Track, "track"),
            (ProjectUpdateType::Tempo, "tempo"),
            (ProjectUpdateType::TimeSignature, "timeSignature"),
            (ProjectUpdateType::Metadata, "metadata"),
            (ProjectUpdateType::Full, "full"),
        ];
        for (update_type, expected) in cases {
            let value = serde_json::to_value(&update_type).expect("序列化 ProjectUpdateType 失败");
            assert_eq!(value.as_str(), Some(expected), "{expected} 应为 wire 值");
            let restored: ProjectUpdateType =
                serde_json::from_value(value).expect("反序列化 ProjectUpdateType 失败");
            let value_again =
                serde_json::to_value(&restored).expect("重新序列化 ProjectUpdateType 失败");
            assert_eq!(value_again.as_str(), Some(expected), "应原样往返");
        }
    }

    /// ProjectUpdate 的 updateType 标签与 data/timestamp 往返一致。
    #[test]
    fn test_project_update_round_trip() {
        let update = ProjectUpdate {
            update_type: ProjectUpdateType::ViewState,
            data: serde_json::json!({"scrollX": 1.5, "zoomX": 2.0}),
            timestamp: 789,
        };
        let value = serde_json::to_value(&update).expect("序列化 ProjectUpdate 失败");
        assert_eq!(value["updateType"], "viewState", "updateType 必填");
        assert_eq!(value["timestamp"], 789);

        let restored: ProjectUpdate =
            serde_json::from_value(value.clone()).expect("反序列化 ProjectUpdate 失败");
        let value_again = serde_json::to_value(&restored).expect("重新序列化 ProjectUpdate 失败");
        assert_eq!(value, value_again, "round-trip 后 wire 一致");
    }
}
