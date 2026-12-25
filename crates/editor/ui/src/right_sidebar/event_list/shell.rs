//! 事件列表空壳行（会话内存，不进文档、不落盘）。
//!
//! 空壳是「插入建行 / 真实行改型脱离原事件」后的待填行：有 tick/轨/通道
//! 与排序锚，但不对应任何真实 MIDI 事件。类型与详情格由用户在列表内
//! 逐格填入，必填格全齐时由处理器物化为真实事件并移除空壳（见 handler
//! 的 `materialize_shell`）；任一格缺失则一直保持空壳，不写文档。
//! 项目保存/重开不保留空壳——它们只是编辑过程中的脚手架。

use std::sync::Arc;

use lumino_message::{EventListDetailField, EventListRowAnchor, EventListRowKind};

use super::state::{EventListScope, EventListState};

/// 一条空壳的完整快照（归并源与处理器共用同一份值拷贝）。
/// 字段含音符/CC/Bend 三类详情格的并集（各类型只用自己的子集），故达 16 个。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ShellRow {
    /// 会话内唯一 id（State 分配，单调递增）。
    pub(crate) id: u64,
    /// 落点 tick（插入 = 右键行 tick；改型转壳 = 原行 tick）。
    pub(crate) tick: u32,
    /// 落点文档音轨（锚行无轨时建壳时已回退当前轨，故此处恒有值）。
    pub(crate) track: u16,
    /// 物化新事件继承的通道。
    pub(crate) channel: u8,
    /// 排序锚：类型 rank（锚行 rank，保紧邻语义）。
    pub(crate) kind_rank: u8,
    /// 排序锚：次序分量（锚行 secondary）。
    pub(crate) secondary: u32,
    /// 排序锚：时长分量（锚行 duration）。
    pub(crate) duration: u32,
    /// 相对锚行的前后偏置（-1 = 前方插入，0 = 改型同位，1 = 后方插入）。
    pub(crate) bias: i8,
    /// 创建序号（同锚多壳的稳定次序）。
    pub(crate) seq: u64,
    /// 已选类型（None = 尚未单击类型格选类型）。
    pub(crate) kind: Option<EventListRowKind>,
    /// 音符：key（未填为 None）。
    pub(crate) key: Option<i32>,
    /// 音符：力度。
    pub(crate) velocity: Option<i32>,
    /// 音符：时长 gate（tick）。
    pub(crate) gate: Option<i32>,
    /// CC：CC 号。
    pub(crate) cc_number: Option<i32>,
    /// CC：值。
    pub(crate) cc_value: Option<i32>,
    /// Bend：带符号值（-8192..=8191）。
    pub(crate) bend_value: Option<i32>,
}

impl ShellRow {
    /// 必填格是否全齐（全齐才允许物化，与 kind 一一对应）。
    pub(crate) fn is_complete(&self) -> bool {
        match self.kind {
            Some(EventListRowKind::Note) => {
                self.key.is_some() && self.velocity.is_some() && self.gate.is_some()
            }
            Some(EventListRowKind::Cc) => self.cc_number.is_some() && self.cc_value.is_some(),
            Some(EventListRowKind::Bend) => self.bend_value.is_some(),
            None => false,
        }
    }

    /// 清空全部详情格（改型时调用：详情随类型作废）。
    fn clear_detail(&mut self) {
        self.key = None;
        self.velocity = None;
        self.gate = None;
        self.cc_number = None;
        self.cc_value = None;
        self.bend_value = None;
    }

    /// 写入一个详情格（仅对应字段生效；值域钳制由处理器在写前完成）。
    fn fill(&mut self, field: EventListDetailField, value: i32) {
        match field {
            EventListDetailField::Key => self.key = Some(value),
            EventListDetailField::Velocity => self.velocity = Some(value),
            EventListDetailField::Gate => self.gate = Some(value),
            EventListDetailField::CcNumber => self.cc_number = Some(value),
            EventListDetailField::CcValue => self.cc_value = Some(value),
            EventListDetailField::BendValue => self.bend_value = Some(value),
        }
    }
}

impl EventListState {
    /// 在锚点处新建空壳（动作：插入建壳 / 改型转壳）。返回壳 id。
    /// `fallback_track` 为锚行无轨时的回退轨（当前轨）。
    pub(crate) fn create_shell(
        &self,
        anchor: &EventListRowAnchor,
        bias: i8,
        kind: Option<EventListRowKind>,
        fallback_track: u16,
    ) -> u64 {
        let id = self.next_shell_id();
        let seq = self.next_shell_seq();
        let track = anchor.track.unwrap_or(fallback_track);
        self.shells_borrow_mut().push(ShellRow {
            id,
            tick: anchor.tick,
            track,
            channel: anchor.channel,
            kind_rank: anchor.kind_rank,
            secondary: anchor.secondary,
            duration: anchor.duration,
            bias,
            seq,
            kind,
            key: None,
            velocity: None,
            gate: None,
            cc_number: None,
            cc_value: None,
            bend_value: None,
        });
        self.bump_shell_gen();
        id
    }

    /// 空壳设类型（改类型即清详情，符合「改型清详情成空壳」语义）。
    /// 壳不存在返回 false。
    pub(crate) fn set_shell_kind(&self, id: u64, kind: EventListRowKind) -> bool {
        let mut shells = self.shells_borrow_mut();
        let Some(shell) = shells.iter_mut().find(|shell| shell.id == id) else {
            return false;
        };
        shell.kind = Some(kind);
        shell.clear_detail();
        drop(shells);
        self.bump_shell_gen();
        true
    }

    /// 空壳填入一格详情。壳不存在返回 false。
    pub(crate) fn fill_shell_cell(&self, id: u64, field: EventListDetailField, value: i32) -> bool {
        let mut shells = self.shells_borrow_mut();
        let Some(shell) = shells.iter_mut().find(|shell| shell.id == id) else {
            return false;
        };
        shell.fill(field, value);
        drop(shells);
        self.bump_shell_gen();
        true
    }

    /// 取壳快照（处理器物化/失效判定用）。
    pub(crate) fn shell_snapshot(&self, id: u64) -> Option<ShellRow> {
        self.shells_borrow()
            .iter()
            .find(|shell| shell.id == id)
            .cloned()
    }

    /// 移除空壳并返回先前快照（物化成功、菜单删除丢弃时调用）。
    pub(crate) fn remove_shell(&self, id: u64) -> Option<ShellRow> {
        let mut shells = self.shells_borrow_mut();
        let pos = shells.iter().position(|shell| shell.id == id)?;
        let removed = shells.remove(pos);
        drop(shells);
        self.bump_shell_gen();
        Some(removed)
    }

    /// 当前作用域可见壳快照：按 (tick, rank, secondary, duration, track,
    /// bias, seq) 升序（与归并总序同口径），供查询层作合成源。
    pub(crate) fn shells_for_scope(
        &self,
        scope: EventListScope,
        conductor_track: Option<usize>,
    ) -> Option<Arc<Vec<ShellRow>>> {
        let conductor = conductor_track.and_then(|track| u16::try_from(track).ok());
        let mut visible: Vec<ShellRow> = self
            .shells_borrow()
            .iter()
            .filter(|shell| shell_visible_in_scope(shell.track, scope, conductor))
            .cloned()
            .collect();
        if visible.is_empty() {
            return None;
        }
        visible.sort_by_key(|shell| {
            (
                shell.tick,
                shell.kind_rank,
                shell.secondary,
                shell.duration,
                shell.track,
                shell.bias,
                shell.seq,
            )
        });
        Some(Arc::new(visible))
    }
}

/// 壳是否落在作用域内（全局全显；命令轨只显 conductor 轨壳；单轨只显本轨壳）。
/// 筛选类别不参与：未物化空壳恒显（物化成真实事件后才按筛选归类）。
fn shell_visible_in_scope(track: u16, scope: EventListScope, conductor: Option<u16>) -> bool {
    match scope {
        EventListScope::Global => true,
        EventListScope::Conductor => conductor == Some(track),
        EventListScope::Track(track_id) => u16::try_from(track_id).ok() == Some(track),
    }
}
