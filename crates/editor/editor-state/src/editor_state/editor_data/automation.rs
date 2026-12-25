//! 自动化事件操作 —— CC/Bend/RPN/NRPN 的 lane 管理、编辑与导出

use super::EditorData;
use lumino_note_core::automation::{
    AutomationEdit, AutomationLane, AutomationTarget, SegmentShape,
};
use std::sync::Arc;

impl EditorData {
    /// 查找指定 track + target 的 automation lane 索引。
    pub fn find_automation_lane(
        &self,
        track: u16,
        target: &lumino_note_core::automation::AutomationTarget,
    ) -> Option<usize> {
        self.automation_lanes
            .iter()
            .position(|l| l.track == track && &l.target == target)
    }

    /// 查找或创建指定 track + target 的 automation lane，返回其索引。
    pub fn find_or_create_automation_lane(
        &mut self,
        track: u16,
        target: lumino_note_core::automation::AutomationTarget,
    ) -> usize {
        if let Some(idx) = self.find_automation_lane(track, &target) {
            return idx;
        }
        let idx = self.automation_lanes.len();
        self.automation_lanes.push(Arc::new(AutomationLane {
            target,
            track,
            channel: 0,
            events: Vec::new(),
        }));
        idx
    }

    /// 批量导入文档控制事件为自动化 lane（REND-003）。
    ///
    /// 旧路径对**每一条**控制事件调用 [`Self::apply_automation_edit`]（Add）：每条都做
    /// `retain(同 tick 去重)` + 全量 `sort_by_key` + `recompute_auto_handles`，
    /// 单条 lane 的累计成本是 **O(M² log M)**——实测素材（Night Voyager）有 45.8 万条
    /// 控制事件、最大 lane 32.3 万条，加载时在 `set_midi_document` 内长时间卡死。
    ///
    /// 本方法按 `(track, target)` 分组、单遍构建，每个 lane 只重算一次控制柄；
    /// 语义与逐条路径一致：
    /// - 事件按 tick 升序（文档 `control_events` 本身按 tick 有序，分组内保序）；
    /// - CC：同 tick 唯一（后出现者替换）；
    /// - PitchBend：同 tick 允许多条（跳变对）；
    /// - `lane.channel` 取该 lane 最后一条事件的通道；
    /// - lane 顺序 = 首次出现顺序（与旧路径一致）。
    pub fn import_control_events_from_document(&mut self, doc: &lumino_midi_model::MidiDocument) {
        use lumino_note_core::automation::{AutomationEvent, AutomationTarget, SegmentShape};
        use std::collections::HashMap;

        // 每次加载新文档时重建，避免旧数据残留（与旧路径一致）
        self.automation_lanes.clear();

        // key = (track, kind, controller)；kind: 0=CC, 2=PB
        let mut order: Vec<(u16, u8, u8)> = Vec::new();
        let mut groups: HashMap<(u16, u8, u8), (u8, Vec<AutomationEvent>)> = HashMap::new();

        for ev in &doc.control_events {
            let (kind, controller, value) = match ev.kind {
                0 => (0u8, (ev.param >> 8) as u8, ev.param & 0xFF),
                2 => (2u8, 0u8, ev.param),
                _ => continue,
            };
            let key = (ev.track, kind, controller);
            let entry = groups.entry(key).or_insert_with(|| {
                order.push(key);
                (ev.channel, Vec::new())
            });
            entry.0 = ev.channel;
            if kind == 0 {
                // CC 同 tick 唯一：后出现者替换（文档按 tick 有序 → 同 tick 相邻）
                if let Some(last) = entry.1.last_mut()
                    && last.tick == ev.tick
                {
                    *last = AutomationEvent::new(ev.tick, value, SegmentShape::Step);
                    continue;
                }
            }
            entry
                .1
                .push(AutomationEvent::new(ev.tick, value, SegmentShape::Step));
        }

        for key in order {
            let Some((channel, events)) = groups.remove(&key) else {
                continue;
            };
            let target = if key.1 == 0 {
                AutomationTarget::CC { controller: key.2 }
            } else {
                AutomationTarget::PitchBend
            };
            let mut lane = AutomationLane {
                target,
                track: key.0,
                channel,
                events,
            };
            lane.recompute_auto_handles();
            self.automation_lanes.push(Arc::new(lane));
        }
        // 导入会整体重建自动化 lane（控制事件内容变化），需使事件列表缓存失效；
        // 同时 PC/通道集合随文档装载可能变化，递增 PC 索引修订号。
        self.bump_event_data_gen();
        self.bump_pc_index_gen();
    }

    /// 应用单个自动化编辑操作到数据模型（编辑态 → 唯一权威同步见下）。
    ///
    /// 返回是否实际修改了数据。
    /// 增删移事件后自动重算自动控制柄（未弯曲段保持直线），
    /// 保证弯音面板贝塞尔路径与卷帘曲线工具语义一致。
    ///
    /// 2026-10-17 单一权威源整改：lane 是编辑态，`document.control_events` 是
    /// CC/PB 的**唯一权威**（保存 / 导出 / 非当前轨播放都读它）。因此本方法在
    /// **确实改动 document 可见内容**时统一调用
    /// [`Self::sync_automation_to_document`]，
    /// 修复「面板里画的曲线听得到、存不下来」（详见 `automation_sync.rs`）。
    ///
    /// `CycleShape` / `UpdateHandles` 只改形状与贝塞尔柄（document 无对应字段、
    /// 导出时按 Step 采样），故不同步——避免拖控制柄时每帧全量重建控制事件。
    pub fn apply_automation_edit(&mut self, edit: AutomationEdit) -> bool {
        let touches_document = super::automation_sync::edit_affects_document(&edit);
        let changed = self.apply_automation_edit_inner(edit);
        if changed {
            // 自动化 lane 内容实际改动：事件数据修订号递增；
            // 注意 CC/PB 内容编辑不改变 PC 集合/通道结构，故不递增 pc_index_gen。
            self.bump_event_data_gen();
            if touches_document {
                self.sync_automation_to_document();
                // 同步进文档的改动必须点亮未保存标记，否则关闭工程时
                // 保存确认会把已写入 document 的 CC/PB 事件静默丢弃
                // （事件列表物化、力度面板编辑此前都漏此一步）。
                self.mark_modified();
            }
        }
        changed
    }

    /// 编辑内核：只改 `automation_lanes`，不触碰 document。
    ///
    /// 同步 document 的职责收口在公开入口 [`Self::apply_automation_edit`]，
    /// 避免每个分支各自为政、漏同步（契约见 `automation_sync.rs` 模块头）。
    fn apply_automation_edit_inner(&mut self, edit: AutomationEdit) -> bool {
        match edit {
            AutomationEdit::Add {
                track_idx,
                target,
                channel,
                tick,
                value,
                shape,
            } => self.apply_automation_add(track_idx, target, channel, tick, value, shape),
            AutomationEdit::Move {
                track_idx,
                lane_idx,
                old_tick,
                old_value,
                new_tick,
                new_value,
            } => self.apply_automation_move(
                track_idx, lane_idx, old_tick, old_value, new_tick, new_value,
            ),
            AutomationEdit::CycleShape {
                track_idx,
                lane_idx,
                tick,
            } => self.apply_automation_cycle_shape(track_idx, lane_idx, tick),
            AutomationEdit::Delete {
                track_idx,
                lane_idx,
                tick,
            } => self.apply_automation_delete(track_idx, lane_idx, tick),
            AutomationEdit::UpdateHandles {
                track_idx,
                lane_idx,
                tick,
                out_handle,
                in_handle,
            } => self
                .apply_automation_update_handles(track_idx, lane_idx, tick, out_handle, in_handle),
            AutomationEdit::Clear {
                track_idx,
                lane_idx,
            } => self.apply_automation_clear(track_idx, lane_idx),
        }
    }

    /// 添加事件：lane 不存在则创建，并按 target 决定同 tick 去重语义。
    fn apply_automation_add(
        &mut self,
        track_idx: u16,
        target: AutomationTarget,
        channel: u8,
        tick: u32,
        value: u16,
        shape: SegmentShape,
    ) -> bool {
        // 弯音跳变对（同 tick 两事件形成直角突变）：PitchBend 允许
        // 同 tick 多事件；其他 target（CC 等）保持同 tick 唯一（替换）。
        // 排序为稳定排序，同 tick 保持创建顺序（与本地 anchors 一致）。
        let is_pitchbend = target == AutomationTarget::PitchBend;
        let existed = self.find_automation_lane(track_idx, &target).is_some();
        let idx = self.find_or_create_automation_lane(track_idx, target);
        let lane = Arc::make_mut(&mut self.automation_lanes[idx]);
        // 通道只在建 lane 时定型：已有 lane 的通道以其既有事件为准。
        // 无条件赋值会把整条 lane 的通道改成新插入点的通道（力度面板
        // 恒传 0），已有事件随文档同步一并被改通道。
        if !existed {
            lane.channel = channel;
        }
        if !is_pitchbend {
            lane.events.retain(|e| e.tick != tick);
        }
        lane.events
            .push(lumino_note_core::automation::AutomationEvent::new(
                tick, value, shape,
            ));
        lane.events.sort_by_key(|e| e.tick);
        lane.recompute_auto_handles();
        true
    }

    /// 移动事件：同 tick 只改值；跨 tick 摘除后按排序位置插回。
    fn apply_automation_move(
        &mut self,
        track_idx: u16,
        lane_idx: usize,
        old_tick: u32,
        old_value: Option<u16>,
        new_tick: u32,
        new_value: u16,
    ) -> bool {
        let Some(arc_lane) = self.automation_lanes.get_mut(lane_idx) else {
            return false;
        };
        let lane = Arc::make_mut(arc_lane);
        if lane.track != track_idx {
            return false;
        }
        // 精确匹配：弯音跳变对（同 tick 两事件）用 old_value 区分
        // 目标；其他场景仅按 tick（同 tick 唯一）
        let Some(pos) = lane
            .events
            .iter()
            .position(|e| e.tick == old_tick && old_value.is_none_or(|v| e.value == v))
        else {
            return false;
        };
        if new_tick == old_tick {
            // 同 tick 移动（弯音拖动 tick 锁定）：原地更新 value，
            // 顺序不变（跳变对组内顺序保持）
            lane.events[pos].value = new_value;
            lane.recompute_auto_handles();
            return true;
        }
        // 先取出旧事件（避免 retain 删除自身导致索引越界），
        // 再移除目标 tick 的冲突事件，最后写回。
        let mut evt = lane.events.remove(pos);
        evt.tick = new_tick;
        evt.value = new_value;
        // 弯音跳变对：移动不替换同 tick 已有事件（保持跳变对）；
        // 其他 target（CC 等）保持同 tick 唯一（替换）
        if lane.target != AutomationTarget::PitchBend {
            lane.events.retain(|e| e.tick != new_tick);
        }
        // 插入到排序位置：同 tick 组末尾（作为组内后建事件）
        let insert_pos = lane.events.partition_point(|e| e.tick <= new_tick);
        lane.events.insert(insert_pos, evt);
        lane.recompute_auto_handles();
        true
    }

    /// 切换事件线段形状（双击循环 Step / Curve）。
    fn apply_automation_cycle_shape(&mut self, track_idx: u16, lane_idx: usize, tick: u32) -> bool {
        let Some(arc_lane) = self.automation_lanes.get_mut(lane_idx) else {
            return false;
        };
        let lane = Arc::make_mut(arc_lane);
        if lane.track != track_idx {
            return false;
        }
        let Some(evt) = lane.events.iter_mut().find(|e| e.tick == tick) else {
            return false;
        };
        evt.shape = match evt.shape {
            SegmentShape::Step => SegmentShape::Curve { tension: 0 },
            SegmentShape::Curve { .. } => SegmentShape::Step,
        };
        true
    }

    /// 删除指定 tick 的事件。
    fn apply_automation_delete(&mut self, track_idx: u16, lane_idx: usize, tick: u32) -> bool {
        let Some(arc_lane) = self.automation_lanes.get_mut(lane_idx) else {
            return false;
        };
        let lane = Arc::make_mut(arc_lane);
        if lane.track != track_idx {
            return false;
        }
        let old_len = lane.events.len();
        lane.events.retain(|e| e.tick != tick);
        let changed = lane.events.len() != old_len;
        if changed {
            lane.recompute_auto_handles();
        }
        changed
    }

    /// 更新指定 tick 事件的贝塞尔控制柄。
    fn apply_automation_update_handles(
        &mut self,
        track_idx: u16,
        lane_idx: usize,
        tick: u32,
        out_handle: (f32, f32),
        in_handle: (f32, f32),
    ) -> bool {
        let Some(arc_lane) = self.automation_lanes.get_mut(lane_idx) else {
            return false;
        };
        let lane = Arc::make_mut(arc_lane);
        if lane.track != track_idx {
            return false;
        }
        // 走 setter：钳制柄不越过自身锚点垂直切线（防曲线回环），
        // 并标记自定义（不再被自动重算覆盖）。
        // 弯音跳变对（同 tick 两事件）：更新全部同 tick 事件的柄——
        // 竖直段（span 0）的柄无视觉/播放效果，更新全部保证本地
        // 拖动的柄（可能是同 tick 第二个锚点）在 lane 中生效。
        let mut found = false;
        for evt in lane.events.iter_mut().filter(|e| e.tick == tick) {
            evt.set_out_handle(out_handle);
            evt.set_in_handle(in_handle);
            found = true;
        }
        if !found {
            return false;
        }
        // 相邻锚点钳制：柄的 tick 不能越过相邻锚点（否则控制柄 x
        // 超出段端点，贝塞尔 x(t) 非单调 → 曲线回环 → 同一 tick
        // 多个弯音值 / 视觉多条曲线）。
        clamp_handles_to_neighbors(lane, tick);
        true
    }

    /// 清空指定 lane 的全部事件。
    fn apply_automation_clear(&mut self, track_idx: u16, lane_idx: usize) -> bool {
        let Some(arc_lane) = self.automation_lanes.get_mut(lane_idx) else {
            return false;
        };
        let lane = Arc::make_mut(arc_lane);
        if lane.track != track_idx {
            return false;
        }
        let old_len = lane.events.len();
        lane.events.clear();
        lane.events.len() != old_len
    }

    /// 从 automation_lanes 构建当前音轨的 CC 控制点列表（兼容旧渲染管线）。
    pub fn build_cc_points(&self, controller: u8) -> Vec<lumino_note_core::midi_types::CcPoint> {
        let target = lumino_note_core::automation::AutomationTarget::CC { controller };
        let track = self.current_track as u16;
        let Some(idx) = self.find_automation_lane(track, &target) else {
            return Vec::new();
        };
        self.automation_lanes[idx]
            .events
            .iter()
            .map(|event| lumino_note_core::midi_types::CcPoint {
                tick: event.tick as f32,
                value: (event.value as u8).min(127),
            })
            .collect()
    }

    /// 从 automation_lanes 构建当前音轨的弯音控制点列表（兼容旧渲染管线）。
    pub fn build_bend_points(&self) -> Vec<lumino_note_core::midi_types::BendPoint> {
        let target = lumino_note_core::automation::AutomationTarget::PitchBend;
        let track = self.current_track as u16;
        let Some(idx) = self.find_automation_lane(track, &target) else {
            return Vec::new();
        };
        self.automation_lanes[idx]
            .events
            .iter()
            .map(|event| lumino_note_core::midi_types::BendPoint {
                tick: event.tick as f32,
                value: (event.value as i16 - 8192).clamp(-8192, 8191),
            })
            .collect()
    }
}

/// 按相邻事件钳制指定事件的控制柄 tick 偏移。
///
/// 规则（防贝塞尔曲线回环）：
/// - 出向柄 tick 偏移 ∈ [0, 下一事件 tick 差]（不能越过自身与下一锚点）；
/// - 入向柄 tick 偏移 ∈ [上一事件 tick 差, 0]（不能越过自身与上一锚点）。
///
/// 满足后控制柄 x 均落在段端点 [A.x, B.x] 内，贝塞尔 x(t) 严格单调，
/// 曲线为单值函数（同一 tick 不会出现多个弯音值）。
fn clamp_handles_to_neighbors(lane: &mut lumino_note_core::automation::AutomationLane, tick: u32) {
    let Some(pos) = lane.events.iter().position(|e| e.tick == tick) else {
        return;
    };
    let evt_tick = lane.events[pos].tick as f32;
    // 出向柄：不能超过下一事件
    if let Some(next) = lane.events.get(pos + 1) {
        let max_x = (next.tick as f32 - evt_tick).max(0.0);
        lane.events[pos].out_handle.0 = lane.events[pos].out_handle.0.clamp(0.0, max_x);
    }
    // 入向柄：不能超过上一事件
    if pos > 0 {
        let prev_tick = lane.events[pos - 1].tick as f32;
        let min_x = (prev_tick - evt_tick).min(0.0);
        lane.events[pos].in_handle.0 = lane.events[pos].in_handle.0.clamp(min_x, 0.0);
    }
}
