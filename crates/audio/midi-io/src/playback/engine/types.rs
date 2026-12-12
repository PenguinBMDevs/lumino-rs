//! 播放引擎类型定义

/// REND-002：来源轨道端口 + MIDI 通道 → 合成层全局通道。
///
/// 单端口文档端口恒为 0 → 恒等；多端口 `port*16+channel`；超产品上限端口折叠
/// 到端口 15 块（与导出侧 `global_event_channel` 同口径）。
#[inline]
pub(crate) fn global_channel_for_track(port: u8, channel: u8) -> u16 {
    lumino_midi_model::multi_port::track_global_channel(port, channel)
}

/// 音符事件（用于播放调度）
#[derive(Debug, Clone)]
pub struct NoteEvent {
    /// 事件时刻（tick）
    pub tick: f32,
    /// 合成层全局通道（REND-002：`port*16+channel`）
    pub channel: u16,
    /// 音高
    pub key: u8,
    /// 力度
    pub velocity: u8,
    /// 音符长度（tick）
    pub length: f32,
}

/// MIDI消息
///
/// 通道字段为**合成层全局通道**（REND-002：`port*16+channel`，u16）。
/// 单端口文档恒等（0..15），零行为变化。
#[derive(Debug, Clone)]
pub enum MidiMessage {
    /// Note On 消息
    NoteOn {
        /// 合成层全局通道
        channel: u16,
        /// 音高
        key: u8,
        /// 力度
        velocity: u8,
    },
    /// Note Off 消息
    NoteOff {
        /// 合成层全局通道
        channel: u16,
        /// 音高
        key: u8,
    },
    /// 控制器变化（CC）消息
    ControlChange {
        /// 合成层全局通道
        channel: u16,
        /// 控制器编号
        controller: u8,
        /// 控制值
        value: u8,
    },
    /// 音色变换（Program Change）消息
    ProgramChange {
        /// 合成层全局通道
        channel: u16,
        /// 音色编号
        program: u8,
    },
    /// 弯音消息
    PitchBend {
        /// 合成层全局通道
        channel: u16,
        /// 弯音值（-1.0 到 1.0）
        value: f32,
    },
    /// 通道后触消息
    ChannelPressure {
        /// 合成层全局通道
        channel: u16,
        /// 压力值
        pressure: u8,
    },
    /// 复音后触消息
    PolyPressure {
        /// 合成层全局通道
        channel: u16,
        /// 音高
        key: u8,
        /// 压力值
        pressure: u8,
    },
    /// REND-002 方案 B：打击乐模态切换（非 MIDI 线消息，仅软件合成器消费）。
    ///
    /// 由 Bank Select 约定在播放侧推导；`flush` 会转为
    /// `OutputConnection::set_percussion_mode`（外部设备默认忽略）。
    PercussionMode {
        /// 合成层全局通道
        channel: u16,
        /// `true` = 打击乐，`false` = 旋律
        on: bool,
    },
    /// REND-007：通道全复位（SysEx Reset 指令派生，仅内部合成器消费）。
    ///
    /// 外部设备收到原始 SysEx 字节后原生复位，派生复位对它们是 no-op——
    /// 两条路径互斥，零双重应用。
    ChannelReset {
        /// 合成层全局通道
        channel: u16,
    },
    /// REND-007：SysEx 原始字节透传（外部设备消费）。
    ///
    /// 字节原样转发、不解释不重写——被内置解释器忽略的消息（如 XG Drum Setup）
    /// 外部设备可能原生支持。内部软件合成器对该消息 no-op（它们消费派生的
    /// 模态 / 复位指令），两条路径互斥。
    ///
    /// 消息自带字节（而非索引引用侧表）：flush 路径上引擎的 `update()` 可变借用
    /// 与侧表不可变借用冲突，而 SysEx 条目数极少（设置类消息），每条一次小分配
    /// 对播放热路径无实质影响。
    SysEx {
        /// 来源轨道的 FF 21 端口
        port: u8,
        /// 原始字节（含 `F0` / `F7` 帧边界）
        bytes: Vec<u8>,
    },
}

/// MIDI轨道事件（用于播放调度）
#[derive(Debug, Clone)]
pub struct MidiTrackEvent {
    /// 事件时刻（tick）
    pub tick: f32,
    /// MIDI消息
    pub message: MidiMessage,
}
