//! 洋葱皮指纹 — 每帧比较的输入快照（音符代次 / 静音集合 / 当前轨 / 调色板 / 轨数）。

use crate::host::Host;
use crate::host::render::onion_skin::OnionSkinState;

/// 洋葱皮指纹信息（用于 needs_rebuild 比较）
pub(crate) struct OnionSkinFingerprint {
    /// 文档音符代次（`track_notes_gen`）
    pub(super) track_gen: u64,
    /// 静音集合指纹（顺序无关的 id 哈希）
    pub(super) mute_fp: u64,
    /// 当前音轨（主音轨，洋葱皮不显示）
    pub(super) current_track: usize,
    /// 当前调色板索引（实例颜色固化，切换需重传）
    pub(super) palette_idx: u8,
    /// 本次 `track_gen` 变化明确影响的音轨集合（`None` = 未知→保守全量重建）
    ///
    /// 增量优化（2026-08-05）：编辑操作（如 `mark_current_track_changed`）记录
    /// 精确影响的音轨。洋葱皮不显示当前音轨与静音音轨——当变化音轨全部落在
    /// 该集合内时，洋葱皮 GPU 数据实际未变，可豁免每帧全量重建上传。
    pub(super) onion_dirty_tracks: Option<std::collections::HashSet<usize>>,
    /// 当前静音音轨集合（洋葱皮跳过，参与豁免判断）
    pub(super) muted_tracks: Vec<usize>,
    /// 当前轨结构性变化（批量插入/删除、undo 整轨替换）→ 需要主轨段重建
    ///
    /// 无段内增量事件可对账的大变化：以单轨 `TrackDelta` 重建当前轨段，
    /// 替代全量会话重建（大工程下 CPU/GPU 成本差 ~5x）。
    pub(super) main_track_struct_dirty: bool,
    /// 文档当前音轨总数（段表长度基准；变化 → `TrackLayout` 增量同步）
    pub(super) track_count: usize,
    /// 洋葱皮全局开关（工具栏按钮；`false` = 只画主音轨，数据仍常驻）
    ///
    /// 变化只切显示语义 → `ViewState` uniform 零重传（不重建会话、不卸载数据）。
    pub(super) onion_visible: bool,
    /// 洋葱皮显示范围模式（工具栏下拉：全部 / 上一个 / 下一个 / 指定）
    ///
    /// 与 `onion_visible` 正交：开关管显不显，模式管显哪些轨。模式变化同样只切
    /// 显示语义（`ViewState`），所以指纹里必须带上它，否则切了模式画面不动。
    pub(super) onion_mode: lumino_ui_core::onion_skin_mode::OnionSkinMode,
}

impl OnionSkinFingerprint {
    /// 解析当前显示范围（track_enc 闭区间；`first > last` = 空区间）
    ///
    /// 单一解析点：GPU 下发与决策比较都用它，避免两处算出不同区间。
    pub(super) fn onion_range(&self) -> (u32, u32) {
        super::onion_track_range(
            self.onion_mode,
            self.current_track,
            self.track_count,
            self.onion_visible,
        )
    }
}

impl OnionSkinState {
    /// 收集完整指纹（GPU 模式 / CPU 模式出现动作帧时使用）。
    pub(crate) fn collect_fingerprint(host: &Host) -> OnionSkinFingerprint {
        Self::collect_fingerprint_with_mute(host, true)
    }

    /// 收集指纹；`with_mute = false` 时跳过静音集合查询。
    ///
    /// CPU 单轨模式（`cpu_current_only`）的决策 `decide_action_cpu` 完全不读
    /// 静音集合：稳态帧（`None`）不需要它们；只有真正产出 `Full` / `ViewState`
    /// 的帧才补发 `SetViewState` 所需的静音列表，由调用方在动作帧重新收集完整
    /// 指纹。
    pub(super) fn collect_fingerprint_with_mute(
        host: &Host,
        with_mute: bool,
    ) -> OnionSkinFingerprint {
        let data = &host.root.editor.editor_state.data;
        // 静音集来自 Sidebar 的按代次缓存（TrackList 不可变时不重复遍历 25k 轨）。
        let mut muted_tracks: Vec<usize> = if with_mute {
            host.root.sidebar.muted_track_ids_cached()
        } else {
            Vec::new()
        };
        let mute_fp = if with_mute {
            mute_fingerprint_of(&mut muted_tracks)
        } else {
            0
        };
        OnionSkinFingerprint {
            track_gen: data.track_notes_gen,
            mute_fp,
            current_track: data.current_track,
            palette_idx: lumino_extras::palette::current_palette_idx(),
            onion_dirty_tracks: data.onion_dirty_tracks.clone(),
            muted_tracks,
            main_track_struct_dirty: data.main_track_struct_dirty,
            track_count: data
                .document
                .as_ref()
                .map(|doc| doc.track_count())
                .unwrap_or(0),
            onion_visible: host.onion_skin_visible(),
            onion_mode: host.onion_skin_mode(),
        }
    }
}

/// 计算静音音轨集合的指纹（顺序无关）
///
/// 排序后哈希：同一集合无论侧边栏排列顺序如何，指纹一致。
/// 音轨拖拽排序因此不会触发洋葱皮全量重建。
pub(crate) fn mute_fingerprint_of(muted_ids: &mut [usize]) -> u64 {
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};

    muted_ids.sort_unstable();
    let mut hasher = DefaultHasher::new();
    for id in muted_ids.iter() {
        id.hash(&mut hasher);
    }
    hasher.finish()
}
