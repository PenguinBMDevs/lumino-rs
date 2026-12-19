//! 主线程 UI 任务状态：找回音轨条目、抽屉回填与混音台开窗请求。
//!
//! 这三个状态都是「请求已发出、目标窗口尚未就绪」的短期缓冲，只在主线程
//! 迁移，生命周期跟随一次对话框 / 一次窗口操作。

use lumino_core::shape::DrawerInsert;
use lumino_ui::event::window::track::RecoverTrackEntryPayload;

/// 主线程 UI 任务状态。
#[derive(Debug, Default)]
pub(crate) struct UiTaskState {
    /// 找回删除音轨对话框的待填充条目
    ///
    /// 用户请求打开对话框时先扫描缓存目录得到条目列表存于此字段，
    /// 在 `about_to_wait` 中检测对话框 UI 就绪后填充并清空。对话框分帧
    /// 初始化（窗口 → GFX → UI）导致打开请求与 UI 就绪之间有数帧延迟，
    /// 此字段作为缓冲。
    recover_track_entries: Option<Vec<RecoverTrackEntryPayload>>,
    /// 「退回抽屉」待回填的数据（DEBT-14）
    ///
    /// 主窗口只把 payload 放进自己的 `RootState`；Runner 每帧取走，抽屉窗口
    /// 未打开时先暂存在这里并触发打开，窗口就绪后推给它。
    drawer_return: Option<DrawerInsert>,
    /// 混音台打开请求已发出（等待窗口就绪）
    ///
    /// 窗口初始化失败或被外部销毁时不逐帧重建：只有用户关掉再打开
    /// （`mixer_open` 回落）才复位重试。
    mixer_open_requested: bool,
}

impl UiTaskState {
    /// 暂存找回音轨对话框的待填充条目。
    pub(crate) fn set_recover_track_entries(&mut self, entries: Vec<RecoverTrackEntryPayload>) {
        self.recover_track_entries = Some(entries);
    }

    /// 取走待填充条目（对话框就绪后消费）。
    pub(crate) fn take_recover_track_entries(&mut self) -> Option<Vec<RecoverTrackEntryPayload>> {
        self.recover_track_entries.take()
    }

    /// 丢弃待填充条目（对话框关闭时防止残留）。
    pub(crate) fn clear_recover_track_entries(&mut self) {
        self.recover_track_entries = None;
    }

    /// 是否有待回填的抽屉数据。
    pub(crate) fn is_drawer_return_pending(&self) -> bool {
        self.drawer_return.is_some()
    }

    /// 暂存一份待回填的抽屉数据。
    pub(crate) fn set_drawer_return(&mut self, payload: DrawerInsert) {
        self.drawer_return = Some(payload);
    }

    /// 取走待回填的抽屉数据（推送给抽屉窗口后消费）。
    pub(crate) fn take_drawer_return(&mut self) -> Option<DrawerInsert> {
        self.drawer_return.take()
    }

    /// 混音台开窗请求是否已发出。
    pub(crate) fn is_mixer_open_requested(&self) -> bool {
        self.mixer_open_requested
    }

    /// 记录混音台开窗请求已发出。
    pub(crate) fn mark_mixer_open_requested(&mut self) {
        self.mixer_open_requested = true;
    }

    /// 复位混音台开窗请求（窗口关闭或用户取消后允许重试）。
    pub(crate) fn clear_mixer_open_requested(&mut self) {
        self.mixer_open_requested = false;
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use lumino_core::shape::DrawerInsert;
    use lumino_ui::event::window::track::RecoverTrackEntryPayload;

    use super::UiTaskState;

    /// 构造一个找回音轨条目
    fn recover_entry() -> RecoverTrackEntryPayload {
        RecoverTrackEntryPayload {
            path: PathBuf::from("cache/track-1.lmdeltrack"),
            filename: "track-1.lmdeltrack".to_string(),
            track_id: 1,
            track_name: "音轨 1".to_string(),
            port: 0,
            channel: 0,
            note_count: 3,
            deleted_at: "ts:0".to_string(),
            original_index: 0,
        }
    }

    /// 找回音轨条目可取走、可丢弃
    #[test]
    fn test_recover_track_entries_roundtrip() {
        let mut state = UiTaskState::default();
        state.set_recover_track_entries(vec![recover_entry()]);

        let entries = state.take_recover_track_entries().expect("应取到条目");
        assert_eq!(entries.len(), 1);
        assert!(
            state.take_recover_track_entries().is_none(),
            "取走后不得残留"
        );

        state.set_recover_track_entries(vec![recover_entry()]);
        state.clear_recover_track_entries();
        assert!(
            state.take_recover_track_entries().is_none(),
            "丢弃后不得残留"
        );
    }

    /// 抽屉回填数据可暂存并取走，待回填标志随之变化
    #[test]
    fn test_drawer_return_roundtrip() {
        let mut state = UiTaskState::default();
        assert!(!state.is_drawer_return_pending());

        state.set_drawer_return(DrawerInsert::new(
            lumino_core::shape::ShapeDrawing::new("demo", "示例"),
            lumino_core::shape::ShapeInsertSpec::new(
                4.0,
                12.0,
                true,
                lumino_core::shape::ShapeRect::normalized(0.0, 0.0, 480.0, 96.0),
            ),
        ));
        assert!(state.is_drawer_return_pending());

        assert!(state.take_drawer_return().is_some(), "应取到待回填数据");
        assert!(!state.is_drawer_return_pending(), "取走后不再待回填");
    }

    /// 混音台开窗请求只在显式复位后允许重试
    #[test]
    fn test_mixer_open_request_lifecycle() {
        let mut state = UiTaskState::default();
        assert!(!state.is_mixer_open_requested());

        state.mark_mixer_open_requested();
        assert!(state.is_mixer_open_requested());

        state.clear_mixer_open_requested();
        assert!(!state.is_mixer_open_requested());
    }
}
