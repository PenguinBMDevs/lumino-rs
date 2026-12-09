//! 协作视图状态、远程光标与选择同步

use lumino_core::{tr, trf};

use crate::root::Root;
use crate::state::root_state::CollaborationViewState;

impl Root {
    /// 设置协作视图状态
    ///
    /// 返回视图状态是否发生变更（供 runner 决定是否广播），避免无谓的对话框刷新。
    pub fn set_collaboration_view_state(
        &mut self,
        state: CollaborationViewState,
        invite_code: Option<String>,
        room_name: Option<String>,
    ) -> bool {
        let changed = self.state.dialogs.collaboration_dialog.view_state != state;
        self.state.dialogs.collaboration_dialog.view_state = state;
        if let Some(code) = invite_code {
            self.state.dialogs.collaboration_dialog.invite_code = code;
        }
        if let Some(name) = &room_name {
            self.state.dialogs.collaboration_dialog.room_name = name.clone();
        }
        match state {
            CollaborationViewState::Connect => {
                // 连接失败时通过 room_name 参数透传具体原因（如"用户不存在"/"密码错误"）；
                // 否则保持默认"未连接"提示。
                self.state.dialogs.collaboration_dialog.connection_status =
                    room_name.unwrap_or_else(|| tr!("未连接").to_string());
            }
            CollaborationViewState::Connecting => {
                self.state.dialogs.collaboration_dialog.connection_status =
                    tr!("正在连接...").to_string();
            }
            CollaborationViewState::RoomActions => {
                self.state.dialogs.collaboration_dialog.connection_status =
                    tr!("已连接，请创建或加入房间").to_string();
            }
            CollaborationViewState::InRoom => {
                self.state.dialogs.collaboration_dialog.connection_status = trf!(
                    "房间: {room} | 邀请码: {code}",
                    room = self.state.dialogs.collaboration_dialog.room_name,
                    code = self.state.dialogs.collaboration_dialog.invite_code
                );
            }
        }
        tracing::info!("协作视图状态已更新: {:?}", state);
        changed
    }

    /// 更新远程光标位置
    pub fn update_remote_cursor(
        &mut self,
        user_id: u64,
        position: lumino_ui_core::geom::Point,
        color: [f32; 4],
        username: String,
    ) {
        // 将颜色数组转换为十六进制字符串
        let color_str = format!(
            "{:02X}{:02X}{:02X}",
            (color[0] * 255.0) as u8,
            (color[1] * 255.0) as u8,
            (color[2] * 255.0) as u8
        );
        self.editor.update_remote_cursor(
            user_id.to_string().into(),
            position.x,
            position.y,
            color_str.into(),
            username.into(),
        );
    }

    /// 应用远端用户的选择更新到本地编辑器（高亮 + 冲突判定）
    pub fn apply_remote_selection(&mut self, user_id: String, selection: String, color: String) {
        self.editor
            .transient
            .apply_remote_selection(&user_id, &selection, &color);
    }
}
