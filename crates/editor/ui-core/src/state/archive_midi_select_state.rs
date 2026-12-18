//! 压缩包多文件选择对话框状态（MIDI-LOADER-001）
//!
//! 条目列表直接消费压缩包扫描结果（`ArchiveLoadResult::MultipleMidiFiles`，
//! 已由 DECODE-002 解码），顺序即提取匹配顺序。对话框只负责选择；实际解压与
//! 加载由 Runner 在收到确认结果后执行。
//!
//! 打开时**默认不选中**任何条目：确认按钮置灰，避免用户惯性按 Enter 重蹈
//! 「自动加载第一个」的覆辙。

/// 压缩包多文件选择对话框状态
#[derive(Debug, Clone, Default)]
pub struct ArchiveMidiSelectDialogState {
    /// 对话框是否打开
    pub is_open: bool,
    /// 可选条目完整名列表（顺序即压缩包扫描顺序）
    pub entries: Vec<String>,
    /// 当前选中下标（`None` 表示未选中）
    pub selected_index: Option<usize>,
}

impl ArchiveMidiSelectDialogState {
    /// 注入条目列表并打开：重置为未选中。
    pub fn open(&mut self, entries: Vec<String>) {
        self.is_open = true;
        self.entries = entries;
        self.selected_index = None;
    }

    /// 选中指定下标；越界返回 `false` 并保持原选中态。
    pub fn select(&mut self, index: usize) -> bool {
        if index < self.entries.len() {
            self.selected_index = Some(index);
            true
        } else {
            false
        }
    }

    /// 当前选中的完整条目名。
    pub fn selected_name(&self) -> Option<&str> {
        self.selected_index
            .and_then(|index| self.entries.get(index))
            .map(String::as_str)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_resets_to_no_selection() {
        let mut state = ArchiveMidiSelectDialogState::default();
        state.open(vec!["a.mid".to_owned(), "b.mid".to_owned()]);
        assert!(state.is_open);
        assert_eq!(state.entries, vec!["a.mid".to_owned(), "b.mid".to_owned()]);
        assert_eq!(state.selected_index, None, "打开时默认不选中");
        assert_eq!(state.selected_name(), None);
    }

    #[test]
    fn reopen_clears_previous_selection() {
        let mut state = ArchiveMidiSelectDialogState::default();
        state.open(vec!["a.mid".to_owned(), "b.mid".to_owned()]);
        assert!(state.select(1));
        assert_eq!(state.selected_name(), Some("b.mid"));

        state.open(vec!["c.mid".to_owned()]);
        assert_eq!(state.selected_index, None, "重新打开不得沿用上次选中");
        assert_eq!(state.selected_name(), None);
    }

    #[test]
    fn out_of_range_selection_is_rejected() {
        let mut state = ArchiveMidiSelectDialogState::default();
        state.open(vec!["only.mid".to_owned()]);
        assert!(state.select(0));
        assert!(!state.select(1), "越界下标必须被拒绝");
        assert_eq!(state.selected_name(), Some("only.mid"), "拒绝后保持原选中");
    }
}
