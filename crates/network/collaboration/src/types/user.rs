use serde::{Deserialize, Serialize};

use super::alias::{InviteCode, RoomId, UserColor, UserId};

/// 用户信息
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UserInfo {
    /// 用户 ID
    pub id: UserId,
    /// 用户名
    pub username: String,
    /// 用户头衔颜色
    pub color: UserColor,
    /// 是否为房主
    pub is_host: bool,
}

/// 房间信息
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoomInfo {
    /// 房间 ID
    pub id: RoomId,
    /// 房间邀请码
    pub invite_code: InviteCode,
    /// 房间名称
    pub name: String,
    /// 工程名称（用于协作房间工程文件同步；由 host 上传时携带）
    #[serde(default)]
    pub project_name: String,
    /// 工程哈希（lmpj 字节的哈希，hex 编码；用于判断 joiner 与 host 是否为同一工程）
    #[serde(default)]
    pub project_hash: String,
    /// 房主用户 ID
    pub host_id: UserId,
    /// 当前用户数量
    pub user_count: usize,
    /// 最大用户数量
    pub max_users: usize,
}

/// 用户数据（认证响应中的 user 字段）
#[derive(Debug, Clone, serde::Deserialize)]
pub struct UserData {
    /// 用户 ID
    pub id: String,
    /// 用户名
    pub username: String,
    /// 附加字段（透传的其它用户数据）
    #[serde(flatten)]
    pub extra: std::collections::HashMap<String, serde_json::Value>,
}

#[cfg(test)]
mod tests {
    use super::RoomInfo;

    /// 兼容旧服务端：缺少 projectName/projectHash 的房间信息必须仍能解析为缺省空串，
    /// 否则 RoomJoined/RoomCreated 整条消息会被判为格式错误（兼容性风险最高的字段）。
    #[test]
    fn test_room_info_omits_project_fields_tolerated() {
        let json = r#"{"id":"r1","inviteCode":"code","name":"测试房间","hostId":"u1","userCount":1,"maxUsers":8}"#;
        let room: RoomInfo =
            serde_json::from_str(json).expect("缺少项目字段的 RoomInfo 必须可解析");

        assert_eq!(room.project_name, "", "projectName 缺省应为空串");
        assert_eq!(room.project_hash, "", "projectHash 缺省应为空串");
        assert_eq!(room.name, "测试房间");
    }
}
