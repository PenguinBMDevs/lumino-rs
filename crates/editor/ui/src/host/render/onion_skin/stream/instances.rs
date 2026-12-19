//! 单音轨 / 多音轨 `NoteInstance` 构建（小轨顺序 / 大轨 rayon 分片）。
//!
//! 从 `stream.rs` 拆出：全量会话、轨布局同步、事件级增量三条路径共用同一构建器，
//! 拆出后 `stream.rs` 保持 ≤600 行（AGENTS.md 文件长度红线）。

use lumino_editor_state::EditorData;
use lumino_gfx::NoteInstance;
use lumino_midi_model::{ChunkedList, MidiDocument, NoteEvent};

use super::super::{PARALLEL_BUILD_MIN, onion_border_width};

/// 每音符实例写入模板作为常量：`key_color` 低 8 位为 key，高位颜色只算一次；
/// border_width 的边框/轨道位同样只算一次，逐音符仅 OR 入力度位（bits 8..15）。
#[derive(Clone, Copy)]
struct InstanceTemplate {
    base_key_color: u32,
    border_base: u32,
}

impl InstanceTemplate {
    fn for_track(track_id: usize) -> Self {
        let color = lumino_extras::palette::current_track_color_f32(track_id);
        let border_base = onion_border_width(track_id, 0);
        // 低 8 位 key=0：得到可复用的高位颜色编码，逐音符只需按位或 key。
        let base_key_color = NoteInstance::new(0.0, 0, 0.0, color, border_base).key_color;
        Self {
            base_key_color,
            border_base,
        }
    }

    #[inline(always)]
    fn make(&self, note: &NoteEvent) -> NoteInstance {
        NoteInstance {
            start_length: [
                note.start_tick as f32,
                (note.end_tick - note.start_tick) as f32,
            ],
            key_color: self.base_key_color | note.key as u32,
            border_width: lumino_gfx::with_velocity(self.border_base, note.velocity),
        }
    }
}

/// 构建单音轨在全局窗口 `[lo, hi)` 内的实例分片。
fn build_range(
    notes: &ChunkedList<NoteEvent>,
    lo: usize,
    hi: usize,
    template: &InstanceTemplate,
) -> Vec<NoteInstance> {
    let mut out = Vec::with_capacity(hi.saturating_sub(lo));
    notes.for_each_window_slice(lo, hi, |slice| {
        for note in slice {
            out.push(template.make(note));
        }
    });
    out
}

/// 构建单音轨的完整 NoteInstance 列表（分片；数据源：`MidiDocument` 单一权威源）
///
/// 渲染侧 `TrackDelta` / 全量会话与基准消费共用同一实现，避免基准复刻映射漂移。
/// 2026-09 并行构建：大轨（≥ [`PARALLEL_BUILD_MIN`]）按索引区间切分，多线程
/// `for_each_window_slice` 顺序构建后**按序分片返回**（不做二次拼接拷贝）。
/// 小轨返回单分片（调用方语义不变）。
pub(crate) fn build_track_note_instances(
    document: &MidiDocument,
    track_id: usize,
) -> Vec<Vec<NoteInstance>> {
    let doc_notes = document.track_notes(track_id);
    let total = doc_notes.len();
    if total == 0 {
        return Vec::new();
    }
    let template = InstanceTemplate::for_track(track_id);

    if total < PARALLEL_BUILD_MIN {
        return vec![build_range(doc_notes, 0, total, &template)];
    }

    use rayon::prelude::*;
    let workers = rayon::current_num_threads().max(1);
    let part = total.div_ceil(workers);
    (0..workers)
        .into_par_iter()
        .map(|worker| {
            let lo = (worker * part).min(total);
            let hi = ((worker + 1) * part).min(total);
            build_range(doc_notes, lo, hi, &template)
        })
        .collect()
}

/// 统一构建多条音轨的完整 NoteInstance 分片（每轨内部保持分片升序）。
///
/// 所有 (轨, 分片) 任务一次提交 rayon 并行迭代，避免逐轨调用各自的同步屏障；
/// 单轨输入仍走 [`build_track_note_instances`]。空轨返回空分片列表，保持调用方
/// 仍可对每个请求轨道发送占位 `TrackDelta`。
pub(crate) fn build_tracks_note_instances(
    document: &MidiDocument,
    track_ids: &[usize],
) -> Vec<(usize, Vec<Vec<NoteInstance>>)> {
    if track_ids.len() <= 1 {
        return track_ids
            .iter()
            .map(|&track_id| (track_id, build_track_note_instances(document, track_id)))
            .collect();
    }

    struct PartTask<'a> {
        out_track: usize,
        notes: &'a ChunkedList<NoteEvent>,
        lo: usize,
        hi: usize,
        template: InstanceTemplate,
    }

    let workers = rayon::current_num_threads().max(1);
    let mut tasks: Vec<PartTask<'_>> = Vec::new();
    let mut part_counts: Vec<usize> = Vec::with_capacity(track_ids.len());
    for (out_track, &track_id) in track_ids.iter().enumerate() {
        let notes = document.track_notes(track_id);
        let total = notes.len();
        if total == 0 {
            part_counts.push(0);
            continue;
        }
        let template = InstanceTemplate::for_track(track_id);
        if total < PARALLEL_BUILD_MIN {
            part_counts.push(1);
            tasks.push(PartTask {
                out_track,
                notes,
                lo: 0,
                hi: total,
                template,
            });
            continue;
        }
        // 每条大轨按可用线程数切分（4 轨×12 分片 = 12 线程 4 波，负载均衡）。
        let track_parts = workers;
        part_counts.push(track_parts);
        let part = total.div_ceil(track_parts);
        for worker in 0..track_parts {
            let lo = (worker * part).min(total);
            let hi = ((worker + 1) * part).min(total);
            if lo >= hi {
                continue;
            }
            tasks.push(PartTask {
                out_track,
                notes,
                lo,
                hi,
                template,
            });
        }
    }

    use rayon::prelude::*;
    let built: Vec<Vec<NoteInstance>> = tasks
        .par_iter()
        .map(|task| build_range(task.notes, task.lo, task.hi, &task.template))
        .collect();
    let mut per_track: Vec<Vec<Vec<NoteInstance>>> = part_counts
        .iter()
        .map(|&count| Vec::with_capacity(count))
        .collect();
    for (task, part) in tasks.iter().zip(built) {
        per_track[task.out_track].push(part);
    }
    track_ids
        .iter()
        .enumerate()
        .map(|(out_track, &track_id)| (track_id, std::mem::take(&mut per_track[out_track])))
        .collect()
}

/// 从编辑器数据构建单音轨实例分片（无文档返回空列表）。
pub(super) fn build_track_instance_parts(
    data: &EditorData,
    track_id: usize,
) -> Vec<Vec<NoteInstance>> {
    data.document
        .as_ref()
        .map_or_else(Vec::new, |doc| build_track_note_instances(doc, track_id))
}

/// 从编辑器数据构建多条音轨实例分片（无文档时各轨为空分片）。
pub(super) fn build_tracks_instance_parts(
    data: &EditorData,
    track_ids: &[usize],
) -> Vec<(usize, Vec<Vec<NoteInstance>>)> {
    match data.document.as_ref() {
        Some(doc) => build_tracks_note_instances(doc, track_ids),
        None => track_ids
            .iter()
            .map(|&track_id| (track_id, Vec::new()))
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lumino_gfx::{border_px, note_velocity, track_enc};

    /// 模板构建必须把每条音符的力度写进 border_width bits 8..15（轨道/边框位不变）。
    #[test]
    fn test_instance_template_encodes_note_velocity() {
        let mut document = MidiDocument::empty_with_tracks(2, 480);
        document.insert_note(1, NoteEvent::new(0, 240, 60, 77, 0));

        let parts = build_track_note_instances(&document, 1);
        assert_eq!(parts.len(), 1, "小轨应返回单分片");
        assert_eq!(parts[0].len(), 1);
        let instance = parts[0][0];
        assert_eq!(instance.start_length, [0.0, 240.0]);
        assert_eq!(border_px(instance.border_width), 1);
        assert_eq!(note_velocity(instance.border_width), 77);
        assert_eq!(track_enc(instance.border_width), 2);
    }
}
