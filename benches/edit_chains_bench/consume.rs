//! 下一帧音符脏状态消费（UI 线程侧，基准按生产口径）。
//!
//! 生产渲染链路把文档变更的消费拆成两段：
//! - 文档提交（`EditorData` 写路径）：只改分块结构 / 记录增删事件 / 置脏标记；
//! - 下一帧消费（UI 线程 `update_note_data_for_wgpu_thread` +
//!   `stream_onion_skin_instances`）：取出增量事件、按需重建整轨 `NoteInstance`
//!   载荷（`TrackDelta`）、清空脏标记，再交给渲染线程上传/执行。
//!
//! 本模块只计时 UI 线程的消费（含重建实例与释放载荷），不含渲染线程的
//! GPU 上传/绘制；这样各链路的「文档提交 + 下一帧消费」合计即用户可感知的
//! UI 线程完整链路。渲染实例构建直接复用生产 `build_track_note_instances`，
//! 不在基准中复刻映射。

use std::time::Instant;

use lumino_ui::build_tracks_note_instances;
use lumino_ui::editor::Editor;

/// 下一帧消费结果（UI 线程 CPU 口径）。
pub struct ConsumeStats {
    /// 消费耗时（ms）
    pub ms: f64,
    /// 重建的 `NoteInstance` 总数
    pub instances: usize,
    /// 消费的 `NoteDeltaEvent` 条数
    pub events: usize,
    /// 取走的非当前轨区间删除项数
    pub remove_ranges: usize,
}

impl ConsumeStats {
    /// 单行明细（基准报告用）。
    pub fn detail(&self) -> String {
        format!(
            "重建实例 {} 条 | 增量事件 {} 条 | 区间删除 {} 项",
            self.instances, self.events, self.remove_ranges
        )
    }
}

/// 消费一次下一帧音符脏状态（对应生产 `update_note_data_for_wgpu_thread` +
/// `stream_onion_skin_instances` 的 UI 线程 CPU 部分；不含渲染线程 GPU 执行）。
///
/// - `note_delta_events`：主轨段内增量事件（生产 `apply_main_track_note_delta`）
/// - `note_delta_dirty`：未知变化全量兜底 → 重建全部音轨实例（Full 会话）
/// - `main_track_struct_dirty`：当前轨整段重建 → `TrackDelta` 实例载荷
/// - `onion_dirty_tracks` 中非当前轨：洋葱皮 `Delta` 整轨实例载荷
/// - `pending_track_remove_ranges` / CPU 洋葱皮脏区：取走清空（默认 GPU 后端为空）
pub fn consume_next_frame(editor: &mut Editor) -> ConsumeStats {
    let t0 = Instant::now();
    let data = &mut editor.editor_state.data;

    let events = data.take_note_delta_events();
    let event_count = events.len();
    let ranges = data.take_pending_track_remove_ranges();
    let remove_ranges = ranges.len();
    let cpu_onion_dirty = data.take_cpu_onion_dirty();
    let cpu_onion_direct = data.take_cpu_onion_direct_edits();

    let full_rebuild = data.note_delta_dirty;
    let struct_rebuild = data.main_track_struct_dirty;
    let current_track = data.current_track;
    let dirty_tracks: Vec<usize> = data
        .onion_dirty_tracks
        .as_ref()
        .map(|tracks| tracks.iter().copied().collect())
        .unwrap_or_default();
    data.note_delta_dirty = false;
    data.main_track_struct_dirty = false;
    data.onion_dirty_tracks = None;

    let mut instances = 0usize;
    if let Some(doc) = data.document.as_ref() {
        let track_count = doc.track_count();
        // 与生产 `stream_onion_skin_delta` 一致：多轨脏区一次并行构建全部分片，
        // 生成送渲染线程后载荷即释放（计时包含构建与释放成本）。
        let mut rebuild_tracks: Vec<usize> = Vec::new();
        if full_rebuild {
            rebuild_tracks.extend(0..track_count);
        } else {
            if struct_rebuild && current_track < track_count {
                rebuild_tracks.push(current_track);
            }
            for track_id in dirty_tracks {
                if track_id != current_track
                    && track_id < track_count
                    && !rebuild_tracks.contains(&track_id)
                {
                    rebuild_tracks.push(track_id);
                }
            }
        }
        if !rebuild_tracks.is_empty() {
            let built = build_tracks_note_instances(doc, &rebuild_tracks);
            for (_track_id, parts) in built {
                instances += parts.iter().map(Vec::len).sum::<usize>();
                drop(parts);
            }
        }
    }
    drop(events);
    drop(ranges);
    drop(cpu_onion_dirty);
    drop(cpu_onion_direct);
    ConsumeStats {
        ms: elapsed_ms(t0),
        instances,
        events: event_count,
        remove_ranges,
    }
}

fn elapsed_ms(t0: Instant) -> f64 {
    t0.elapsed().as_secs_f64() * 1000.0
}
