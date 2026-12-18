//! 音符创建操作日志推送（NoteCreate 增量、极简化）
//!
//! 拆分原因：`history.rs` 超 600 行限制，将 `push_note_create` 拆出到独立文件。
//! 本模块是 `history` 的子模块，可直接访问 `History` 的私有字段与方法。

use std::time::Instant;

use super::{CreateEntry, CreateOp, History, HistoryEntry};

impl History {
    /// 推入音符创建操作日志（NoteCreate 用，增量替代快照）
    ///
    /// 合并规则（与快照版 `push_mergeable` 一致）：
    /// 1. 栈顶是 Create + 在合并窗口内 + 未超 entry 上限 → 追加 ops，entry_count + 1
    /// 2. 栈顶是 Create + 在合并窗口内 + 超过上限 → 分割为新分组，parent_group_id 指向旧
    /// 3. 否则 → 新增分组
    ///
    /// 返回 `true` 表示合并到上一条，`false` 表示新增/分割。
    /// 每 op 仅 20 字节，与音符总量解耦——1600W 音符工程的铅笔绘制
    /// 不再克隆整轨快照（对比：快照合并时 `..top.clone()` 复制全快照）。
    /// 推入一个**独立**音符创建分组（不参与 300ms 合并窗口）。
    ///
    /// 用于 DRAW-041 Bake：一次 ✓ 必须恰好对应一个历史 group，否则连续快速确认
    /// 会把两次 Bake 合并，undo 一次会同时删掉两组音符、只能恢复最后一组的矢量。
    /// 返回新分组 ID。
    pub fn push_note_create_new_group(&mut self, ops: Vec<CreateOp>) -> u64 {
        let group_id = self.alloc_group_id();
        let entry = CreateEntry {
            ops,
            group_id: Some(group_id),
            parent_group_id: None,
            timestamp: Instant::now(),
            entry_count: 1,
        };
        self.push_internal(HistoryEntry::Create(entry));
        group_id
    }

    pub fn push_note_create(&mut self, ops: Vec<CreateOp>) -> bool {
        let now = Instant::now();

        // 先取合并判断所需标量，避免与下方 back_mut 的可变借用重叠。
        let top_state = match self.undo_stack.back() {
            Some(HistoryEntry::Create(top)) => Some((
                (now.duration_since(top.timestamp).as_millis() as u64) < self.merge_window_ms,
                top.entry_count < self.max_entries_per_group,
                top.group_id,
            )),
            _ => None,
        };

        if let Some((within_window, under_limit, parent_id)) = top_state {
            if within_window && under_limit {
                // 就地合并：直接向栈顶 `ops` 追加，避免每笔克隆整个 ops 列表
                // （连续绘制 1000 笔时旧实现为 O(n²) 拷贝）。时间戳刷新且
                // 清空 redo 栈，与旧「弹出后重建 push_internal」语义一致。
                if let Some(HistoryEntry::Create(top)) = self.undo_stack.back_mut() {
                    top.ops.extend(ops);
                    top.timestamp = now;
                    top.entry_count += 1;
                }
                self.redo_stack.clear();
                return true;
            }

            if within_window && !under_limit {
                // 超限分割：新分组，parent 指向旧组（逻辑撤销链）
                let split = CreateEntry {
                    ops,
                    group_id: Some(self.alloc_group_id()),
                    parent_group_id: parent_id,
                    timestamp: now,
                    entry_count: 1,
                };
                self.push_internal(HistoryEntry::Create(split));
                return false;
            }
        }

        // 无可合并项，新增分组
        let new_entry = CreateEntry {
            ops,
            group_id: Some(self.alloc_group_id()),
            parent_group_id: None,
            timestamp: now,
            entry_count: 1,
        };
        self.push_internal(HistoryEntry::Create(new_entry));
        false
    }
}
