//! 形状工具确认/取消：待确认图形 → 批量生成音符（√ / × 按钮）
//!
//! **描边（轮廓，`filled = false`）与曲线工具的轮廓同源**：形状边界先导出为闭合折线
//! （[`shape_outline_path`]），再交给曲线工具那一套蜘蛛网（Spiderweb）式逐音高行解析
//! （[`paths::path_notes`]）——每个音高行一条音符、起点 = 进入该行的 tick、终点 =
//! 下一条音符的起点 → **无缝连奏、长度自然变化**，全程不使用吸附精度；闭合环从最左点
//! 重启、竖直段原本各占 1 tick（写入时按最小长度下限补齐到至少 128 分音符，见
//! [`paths::min_note_length_ticks`]），与 `line_tool/paths.rs` 的轮廓口径完全一致。
//! 解析结果还要按**全局绘制粗细**沿线段法线加粗
//! （[`stroke_band::outline_notes`]，与曲线轮廓共用同一入口）。
//!
//! **填充（`filled = true`）不走这条路**：仍是「按 snap 网格枚举格点、每格一条定长
//! 音符」，开启「x 分音符」切分档位（共享的模式设置，权威在 `line_tool`）时先按行合并
//! 连续格点，再用与曲线填充同源的 [`chop_span`] 按全局网格切分——与曲线工具里「切分
//! 只作用于填充区间、轮廓走 `path_notes`」完全同构。切分档位对描边不生效。
//!
//! 写入按规模分流（见 `interaction::batch_insert`）：小规模逐音符插入（保留 GPU 段内
//! 增量事件），超过 `BATCH_INSERT_THRESHOLD` 走批量归并——逐音符写入会为每个音符产生
//! 一条 `InsertAt` 渲染事件，万级音符时在 GPU 内造成超线性实例搬移（见
//! `ui_fill_confirm_bench`）。
//!
//! 从 `shape_tool.rs` 拆出（文件长度纪律 REF-001：单文件 ≤ 600 行，含测试不豁免）。

use std::collections::{BTreeMap, HashMap, HashSet};

use crate::interaction::bake::BakePending;
use lumino_core::shape::{ShapeModel, ShapeOp};
use lumino_editor_state::shape_tool::{ShapeSpec, shape_cells, shape_outline_path};
use lumino_editor_state::{DrawnShapeSource, PendingComposed, ShapeNote};
use lumino_ui_core::constants::editor::DEFAULT_NOTE_VELOCITY;

use crate::interaction::line_tool::fill::spans::{chop_span, division_step};
use crate::interaction::line_tool::{paths, stroke_band};
use crate::{Editor, Note};

/// `collect_shape_notes` 的返回：描边 / 定长填充 / 切分填充（均带来源图形索引）。
type ShapeNoteBuckets = (
    Vec<(f32, u16, f32, usize)>,
    Vec<(f32, u16, usize)>,
    Vec<(f32, u16, f32, usize)>,
);

/// 按音高行把格点合并成连续区间，再按 x 分音符的全局网格切分。
///
/// 输入格点来自 `shape_cells`：tick = snap 整数倍、key 为整数行。同行的格点
/// 间隔恰为 `snap` 时视为连续（同一段覆盖），合并成区间 `[首, 末 + snap)`
/// （末格自身占一份长度，与曲线的"区间右端"语义一致）。
///
/// 切分复用曲线工具填充的 [`chop_span`]：内部切点落在全局网格线上、首尾残段
/// 保留 → 覆盖严格等于原格点覆盖，且与曲线工具的切分结果同口径。
///
/// `pub(super)`：仅形状工具（含其测试）使用——填充腿的实现细节。
pub(super) fn chop_cells(cells: &[(f32, u16)], snap: f32, step: f32) -> Vec<(f32, u16, f32)> {
    let snap = snap.max(1.0);
    // 按音高行分组（BTreeMap 保证输出按 key 有序，便于测试断言）
    let mut by_key: BTreeMap<u16, Vec<f32>> = BTreeMap::new();
    for &(tick, key) in cells {
        by_key.entry(key).or_default().push(tick);
    }

    let mut out = Vec::new();
    for (key, mut ticks) in by_key {
        ticks.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        ticks.dedup();

        let mut start: Option<f32> = None;
        let mut prev: Option<f32> = None;
        let flush = |start: Option<f32>, prev: Option<f32>, out: &mut Vec<_>| {
            if let (Some(s), Some(p)) = (start, prev) {
                for (a, b) in chop_span(s, p + snap, step) {
                    out.push((a, key, b - a));
                }
            }
        };
        for t in ticks {
            let contiguous = prev.is_some_and(|p| t - p <= snap * 1.001);
            if !contiguous {
                flush(start, prev, &mut out);
                start = Some(t);
            }
            prev = Some(t);
        }
        flush(start, prev, &mut out);
    }
    out
}

/// 形状**描边**（轮廓）→ 音符：与曲线工具轮廓**同源**的蜘蛛网式逐音高行解析。
///
/// 形状边界先导出为闭合折线（[`shape_outline_path`]，含屏幕空间 Shift 正图形约束），
/// 再交给 [`paths::path_notes`]——与 `confirm_line_tool` 的「路径轮廓 → 音符」逐行
/// 完全一致（闭合环从最左点重启、不做首尾拉伸、同起点同行只留最长）。
/// **全程不使用吸附精度**：起点/终点由边界与音高行边界（key ± 0.5）的解析交点决定。
///
/// `thickness` = **全局绘制粗细**（纵向 key 层数）：解析结果交给曲线工具同一套
/// 加粗几何 [`stroke_band::outline_notes`]——**沿线段法线**加粗（水平段纵向、竖直段
/// 横向、斜段沿法线），**拐角用相邻两段偏移向量张成的平行四边形补外角**（否则矩形的
/// 右上角会缺一块方格——预览的 Miter 拐角是实心的），越界层由下面的 `key < key_count`
/// 过滤裁掉。
///
/// 长度按 `min_ticks`（[`paths::min_note_length_ticks`]，默认 128 分音符）兜底补齐——
/// 矩形/三角形的竖直边逐音高行原本只有 1 tick，与本文件同一根因（轮廓竖直段），
/// 一并修掉；填充腿（[`chop_cells`] / 格点）不补齐，见 [`Editor::confirm_shape_tool`] 说明。
///
/// `key_count` 为渲染音高行上限：越界行裁掉（与曲线工具 `confirm` 同口径，
/// 边界折线的首尾拉伸可能把端点推到行边界外）。
pub(super) fn outline_notes(
    spec: ShapeSpec,
    px_per_tick: f32,
    px_per_key: f32,
    key_count: i32,
    min_ticks: f32,
    thickness: u8,
) -> Vec<(f32, u16, f32)> {
    stroke_band::outline_blocks(
        &shape_poly(spec, px_per_tick, px_per_key),
        thickness,
        px_per_tick,
        px_per_key,
        key_count,
        min_ticks,
    )
    .into_iter()
    .map(|(start, end, key)| (start, key, end - start))
    .collect()
}

/// 形状边界 → 闭合折线（逻辑坐标 `(tick, key)`，`f64`）
///
/// 描边的**生成**与**预览**都从这条折线出发（[`stroke_band::outline_blocks`]），
/// 保证「看到的带」与「√ 生成的音符」是同一份几何。
fn shape_poly(spec: ShapeSpec, px_per_tick: f32, px_per_key: f32) -> Vec<(f64, f64)> {
    shape_outline_path(spec, px_per_tick, px_per_key)
        .into_iter()
        .map(|(t, k)| (t as f64, k as f64))
        .collect()
}

/// 三类音符整体去重：描边按精确整 tick，定长/切分按 `snap_key` 网格取整。
fn dedup_shape_notes(
    outline: &mut Vec<(f32, u16, f32, usize)>,
    points: &mut Vec<(f32, u16, usize)>,
    chopped: &mut Vec<(f32, u16, f32, usize)>,
    snap_key: f32,
) {
    let mut seen_outline: HashSet<(i64, u16)> = HashSet::new();
    outline.retain(|p| seen_outline.insert((p.0.round() as i64, p.1)));
    let mut seen: HashSet<(i64, u16)> = HashSet::new();
    points.retain(|p| seen.insert(((p.0 / snap_key).round() as i64, p.1)));
    // 同一 (tick, key) 只保留最长的一条：重叠图形的短残段可能先出现，
    // 按「先到先得」会把后面的长音符吞掉，导致生成覆盖小于预览。
    let mut best_chopped: HashMap<(i64, u16), usize> = HashMap::new();
    for (index, note) in chopped.iter().enumerate() {
        let key = ((note.0 / snap_key).round() as i64, note.1);
        match best_chopped.get(&key) {
            Some(&best) if chopped[best].2 >= note.2 => {}
            _ => {
                best_chopped.insert(key, index);
            }
        }
    }
    let keep: HashSet<usize> = best_chopped.into_values().collect();
    let mut index = 0;
    chopped.retain(|_| {
        let keep_this = keep.contains(&index);
        index += 1;
        keep_this
    });
}

/// 把组合结果展开成普通音符追加到 `payload`（velocity / channel 原样保留）。
fn push_composed_notes(payload: &mut Vec<Note>, composed: &[PendingComposed]) {
    payload.extend(composed.iter().flat_map(|group| {
        group.results.iter().flat_map(|part| {
            part.notes.iter().map(|shape_note| {
                let mut note = Note::new(shape_note.tick, shape_note.key, shape_note.length);
                note.velocity = shape_note.velocity;
                note.channel = shape_note.channel;
                note
            })
        })
    }));
}

impl Editor {
    /// 一个**描边**图形的**预览音符块**（逻辑坐标 `(起 tick, 止 tick, key)`）。
    ///
    /// 与 [`Self::confirm_shape_tool`] 的描边腿**同源**——同一个
    /// [`stroke_band::outline_blocks`]、同一组 zoom / 全局粗细 / 长度下限。画布预览
    /// 直接画这些块，于是"看到的宽度"就是"√ 后生成的宽度"：此前的预览是**居中**描边
    /// （宽度 = N × 单 key 高），而产物是**单侧向外**铺 `N-1` 层——两者在竖直边上
    /// 差到 2 倍（粗细 2 时预览 2 层 vs 产物 1 层），就是用户报的"宽度显示 X2"缺陷。
    ///
    /// 填充图形（`filled == true`）返回空：填充腿不生成描边、也不吃粗细，给它画一条
    /// 随粗细变宽的边框等于显示一个根本不会生成的产物。这条规则放在**唯一权威源**里
    /// （而不是渲染侧各自 `if`），避免又多一处会忘记的口径。
    pub fn shape_outline_blocks(&self, spec: ShapeSpec, filled: bool) -> Vec<(f32, f32, u16)> {
        if filled {
            return Vec::new();
        }
        let px_per_tick = self.editor_state.view.zoom_x;
        let px_per_key = self.editor_state.view.zoom_y;
        let key_count = self.editor_state.view.key_count as i32;
        let min_ticks = paths::min_note_length_ticks(
            self.editor_state.line_tool.min_note_division,
            self.editor_state.view.ppq,
        );
        stroke_band::outline_blocks(
            &shape_poly(spec, px_per_tick, px_per_key),
            self.draw_thickness(),
            px_per_tick,
            px_per_key,
            key_count,
            min_ticks,
        )
    }

    /// 收集待确认图形的三类音符（描边 / 填充定长 / 填充切分），**未去重**。
    ///
    /// 返回 `(描边, 定长, 切分)`，每项带来源图形索引 `idx`，供逐图形登记音符归属。
    fn collect_shape_notes(&self, snap: f32, step: Option<f32>) -> ShapeNoteBuckets {
        // 屏幕空间约束所需的像素尺度（tick/key 每单位像素数）
        let px_per_tick = self.editor_state.view.zoom_x;
        let px_per_key = self.editor_state.view.zoom_y;
        let key_count = self.editor_state.view.key_count as i32;
        // 描边音符的最小长度下限（与曲线工具同一接口/默认值：128 分音符）
        let min_ticks = paths::min_note_length_ticks(
            self.editor_state.line_tool.min_note_division,
            self.editor_state.view.ppq,
        );

        // 描边音符：(起始 tick, key, 长度, 来源图形索引)——起点/长度由几何解析决定
        let mut outline: Vec<(f32, u16, f32, usize)> = Vec::new();
        // 定长（snap）音符：填充图形 + 未开切分
        // （第三项 = 来源图形索引，供逐图形登记音符归属）
        let mut points: Vec<(f32, u16, usize)> = Vec::new();
        // 切分音符：(起始 tick, key, 长度, 来源图形索引)
        let mut chopped: Vec<(f32, u16, f32, usize)> = Vec::new();
        for (idx, shape) in self.editor_state.shape_tool.shapes.iter().enumerate() {
            // ① 描边：连续几何 → 逐音高行解析（无网格量化）+ 全局粗细纵向铺层
            if !shape.filled {
                outline.extend(
                    outline_notes(
                        shape.spec(),
                        px_per_tick,
                        px_per_key,
                        key_count,
                        min_ticks,
                        self.draw_thickness(),
                    )
                    .into_iter()
                    .map(|(t, k, l)| (t, k, l, idx)),
                );
                continue;
            }
            // ② 填充：覆盖格点 → 定长音符 / 按 x 分音符切分
            let cells = shape_cells(shape.spec(), true, snap, px_per_tick, px_per_key);
            match step {
                Some(s) => chopped.extend(
                    chop_cells(&cells, snap, s)
                        .into_iter()
                        .map(|(t, k, l)| (t, k, l, idx)),
                ),
                None => points.extend(cells.into_iter().map(|(t, k)| (t, k, idx))),
            }
        }
        (outline, points, chopped)
    }

    /// 去重后的三类音符 → 逐图形归属表 + 待插入音符列表。
    ///
    /// `payload` 按描边 → 定长 → 切分拼接，保持原有插入顺序。
    fn shape_notes_payload(
        &self,
        snap: f32,
        outline: &[(f32, u16, f32, usize)],
        points: &[(f32, u16, usize)],
        chopped: &[(f32, u16, f32, usize)],
    ) -> (Vec<Vec<ShapeNote>>, Vec<Note>) {
        let track = self.editor_state.data.current_track;
        let mut per_shape_notes = vec![Vec::new(); self.editor_state.shape_tool.shapes.len()];
        let make_note = |tick: f32, key: u16, length: f32| ShapeNote {
            track,
            tick,
            key,
            length,
            velocity: DEFAULT_NOTE_VELOCITY,
            channel: 0,
        };
        for &(tick, key, length, idx) in outline {
            if let Some(bucket) = per_shape_notes.get_mut(idx) {
                bucket.push(make_note(tick, key, length));
            }
        }
        for &(tick, key, idx) in points {
            if let Some(bucket) = per_shape_notes.get_mut(idx) {
                bucket.push(make_note(tick, key, snap));
            }
        }
        for &(tick, key, length, idx) in chopped {
            if let Some(bucket) = per_shape_notes.get_mut(idx) {
                bucket.push(make_note(tick, key, length));
            }
        }
        let payload: Vec<Note> = outline
            .iter()
            .map(|&(tick, key, length, _)| Note::new(tick, key, length))
            .chain(
                points
                    .iter()
                    .map(|&(tick, key, _)| Note::new(tick, key, snap)),
            )
            .chain(
                chopped
                    .iter()
                    .map(|&(tick, key, length, _)| Note::new(tick, key, length)),
            )
            .collect();
        (per_shape_notes, payload)
    }

    /// 逐图形生成只读模型（DRAW-041B）：第 `i` 份音符归属第 `i` 个形状。
    fn shape_models_at_view(
        &self,
        track: usize,
        per_shape_notes: Vec<Vec<ShapeNote>>,
    ) -> Vec<(ShapeModel, Vec<ShapeNote>)> {
        self.editor_state
            .shape_tool
            .shapes
            .iter()
            .zip(per_shape_notes)
            .map(|(shape, notes)| {
                let source = DrawnShapeSource::Shape {
                    kind: shape.kind,
                    rect: shape.rect,
                    shift_constrained: shape.shift_constrained,
                    filled: shape.filled,
                    apex_high: shape.apex_high,
                };
                let mut model = self.model_from_source_at_view(&source, track, 1.0);
                if let Some(mask) = &shape.mask {
                    model.ops.push(ShapeOp::Mask(mask.clone()));
                }
                (model, notes)
            })
            .collect()
    }

    /// 形状工具：确认（√）—— 把所有待确认图形转成音符
    ///
    /// - **描边（`filled = false`）**：走几何解析 → 逐音高行无缝变长音符
    ///   （与曲线工具轮廓同源的 [`paths::path_notes`]，不受切分档位影响），
    ///   过短的竖直段音符按最小长度下限补齐（默认 128 分音符）；
    /// - **填充（`filled = true`）**：每格一条 snap 长音符；开启切分档位时按行合并
    ///   连续格点后用 x 分音符的全局网格切分（与曲线工具填充同源的 [`chop_span`]）。
    ///   **填充腿不套用最小长度下限**：它的长度就是用户选的档位/格点覆盖，
    ///   补齐会让音符覆盖大于图形覆盖，破坏「填充显示 == 生成音符」不变式。
    ///
    /// 流程与 `confirm_line_tool` 同构：先整体去重，再批量插入并写入历史。
    pub(crate) fn confirm_shape_tool(&mut self) -> bool {
        // Conductor 音轨：形状不可用
        if self.editor_state.data.current_track == 0 {
            return false;
        }
        let snap = self.editor_state.view.snap_precision;
        let snap_key = snap.max(1.0);
        // 填充桶切分档位（共享的模式设置，权威在 line_tool，与 fill_enabled 同构）
        let step = self
            .editor_state
            .line_tool
            .fill_division
            .map(|x| division_step(x, self.editor_state.view.ppq));

        // 描边 / 定长 / 切分三类音符 + 来源图形索引（未去重）
        let (mut outline, mut points, mut chopped) = self.collect_shape_notes(snap, step);

        // 整体去重（跨多个图形 + 图形内部/边界可能重合）——先到先得，保留下标最小的图形。
        // 描边音符按**精确整 tick** 去重：起点是解析交点、落在吸附网格之外，
        // 用「除以 snap 再取整」当键会把相邻两行/两段的音符误并成一条。
        dedup_shape_notes(&mut outline, &mut points, &mut chopped, snap_key);

        if outline.is_empty()
            && points.is_empty()
            && chopped.is_empty()
            && self.editor_state.pending_composed.is_empty()
        {
            return false;
        }

        let track = self.editor_state.data.current_track;
        let (per_shape_notes, mut payload) =
            self.shape_notes_payload(snap, &outline, &points, &chopped);
        // DRAW-041C：组合结果仍是 pending，✓ 时与普通 pending 一起提交。
        let composed_snapshot = self.editor_state.pending_composed.clone();
        let composed = std::mem::take(&mut self.editor_state.pending_composed);
        push_composed_notes(&mut payload, &composed);
        if payload.is_empty() {
            self.editor_state.pending_composed = composed;
            return false;
        }
        let Some(create_ops) = self.write_new_notes(track, payload) else {
            return false;
        };

        let group = self
            .editor_state
            .data
            .history
            .push_note_create_new_group(create_ops);
        self.editor_state.data.mark_current_track_changed();
        // Bake：保存 ✓ 前形状，undo 恢复；✓ 后不登记 DrawnShape。
        let pending = BakePending::Shape {
            state: self.editor_state.shape_tool.clone(),
            composed: composed_snapshot,
        };
        self.remember_bake(group, pending);
        // DRAW-041B：保留只读模型（不登记 DrawnShape），供 032B/033 列表入口。
        let mut models = self.shape_models_at_view(track, per_shape_notes);
        models.extend(composed.into_iter().flat_map(|group| {
            group
                .results
                .into_iter()
                .map(|part| (part.model, part.notes))
        }));
        self.record_baked_shape_models(models);
        self.editor_state.shape_tool.clear_pending();
        self.editor_state.pending_composed.clear();
        self.shape_tools.pending_composed_redo.clear();
        self.shape_tools.pending_edit_undo.clear();
        self.shape_tools.pending_edit_redo.clear();
        self.rebuild_pending_mirrors();
        self.mark_notes_changed();
        self.shape_tools.bake_placement = None;
        true
    }

    /// 形状工具：取消（×）—— 清空所有待确认图形（保留图形类型）
    pub(crate) fn cancel_shape_tool(&mut self) {
        self.shape_tools.bake_placement = None;
        self.editor_state.shape_tool.clear_pending();
        self.editor_state.pending_composed.clear();
        self.shape_tools.pending_composed_redo.clear();
        self.shape_tools.pending_edit_undo.clear();
        self.shape_tools.pending_edit_redo.clear();
        self.rebuild_pending_mirrors();
        self.mark_notes_changed();
    }
}

#[cfg(test)]
mod dedup_tests {
    use super::dedup_shape_notes;

    #[test]
    fn chopped_keeps_longest_for_same_tick_and_key() {
        let mut outline = Vec::new();
        let mut points = Vec::new();
        let mut chopped = vec![
            (0.0, 60, 120.0, 0),
            (0.0, 60, 480.0, 1),
            (120.0, 60, 120.0, 2),
        ];

        dedup_shape_notes(&mut outline, &mut points, &mut chopped, 120.0);

        assert_eq!(
            chopped,
            vec![(0.0, 60, 480.0, 1), (120.0, 60, 120.0, 2)],
            "同 tick/key 的短残段不能抢先吞掉长音符"
        );
    }
}
