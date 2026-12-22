//! 侧边栏测试辅助夹具 — 仅供 `#[cfg(test)]` 使用
//!
//! 统一构造仅含指定 id 音轨的 `Sidebar`，供音轨排序与音轨操作测试共用。
//!
//! 原两处副本各多设置了一个字段：排序侧设置 `selected_track`，操作侧设置
//! `next_track_id`。此处合并为同时设置两者；两侧测试均不读取对方字段，
//! 因此合并不改变任何既有断言语义。

use crate::sidebar::core::{Sidebar, Track, TrackList};

/// 构造仅含指定 id 音轨的 Sidebar（id=0 为 conductor）。
///
/// # 参数
/// * `ids` — 音轨 id 列表
///
/// # 返回值
/// 仅含指定音轨的 `Sidebar` 实例，`selected_track` 为首个 id，
/// `next_track_id` 为最大 id + 1。
pub(crate) fn sidebar_with_ids(ids: &[usize]) -> Sidebar {
    let mut s = Sidebar::new();
    s.tracks = TrackList::from(
        ids.iter()
            .map(|id| Track {
                id: *id,
                name: format!("Track{}", id),
                port: 0,
                channel: 0,
                display_label: "A01".to_string(),
                is_conductor: *id == 0,
                can_delete: *id != 0,
                is_muted: false,
                is_soloed: false,
                color: None,
            })
            .collect::<Vec<_>>(),
    );
    s.selected_track = ids.first().copied().unwrap_or(0);
    s.next_track_id = ids.iter().copied().max().unwrap_or(0) + 1;
    s
}
