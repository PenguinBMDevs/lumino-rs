//! 快速路径的编码原语：打包载荷、首事件记录与无边界检查字节写出。

use super::VARLEN_MASK;
use super::small::push_varlen_to_vec;

/// 事件字打包：小端字节为 `[0, status, key, vel]`（byte0 留给 delta）。
///
/// 批量写出时 status 差异分支后可直接整字写出，状态省略时再移位去掉 status；
/// NoteOn/NoteOff 共用布局，调用方只传各自的状态 nibble。
#[inline(always)]
pub(super) fn pack_note_word(key: u8, velocity: u8, channel: u8, status_nibble: u8) -> u32 {
    let status = status_nibble | (channel & 0x0F);
    (u32::from(status) << 8) | (u32::from(key) << 16) | (u32::from(velocity & 0x7F) << 24)
}

/// 分片首事件的归属信息（其 delta 与前导状态字节依赖前一分片末状态）。
pub(super) struct FirstEvent {
    pub(super) tick: u32,
    pub(super) body: FirstBody,
}

pub(super) enum FirstBody {
    Raw(Vec<u8>),
    Midi { status: u8, data: [u8; 2], len: u8 },
}

/// 分片编码器：首事件只记录不写出，其余事件连续写入预分配缓冲。
///
/// 容量必须由调用方按事件数上界预先核算（见 `stream::partition_capacity`）。
pub(super) struct RestEncoder {
    data: Vec<u8>,
    pos: usize,
    first: Option<FirstEvent>,
    last_tick: u32,
    /// 0 表示无 running status（Raw 之后），否则为上一次 MIDI 状态字节
    running_status: u8,
}

impl RestEncoder {
    pub(super) fn new(capacity: usize) -> Self {
        Self {
            data: Vec::with_capacity(capacity),
            pos: 0,
            first: None,
            last_tick: 0,
            running_status: 0,
        }
    }

    /// 批量写出一段同类型事件（事件字布局见 [`pack_note_word`]）。
    ///
    /// 同一 tick 的事件共享 delta（首个事件写实际 delta，其余写 0），
    /// 状态字节未变时省略 status；整字写出减少逐字节分支。
    #[inline(always)]
    pub(super) fn emit_note_batch(&mut self, tick: u32, words: &[u32]) {
        if words.is_empty() {
            return;
        }
        let mut idx = 0usize;
        if self.first.is_none() {
            let word = words[0];
            let status = (word >> 8) as u8;
            self.first = Some(FirstEvent {
                tick,
                body: FirstBody::Midi {
                    status,
                    data: [(word >> 16) as u8, (word >> 24) as u8],
                    len: 2,
                },
            });
            self.last_tick = tick;
            self.running_status = status;
            idx = 1;
            if idx == words.len() {
                return;
            }
        }
        let delta = tick.saturating_sub(self.last_tick);
        let len = words.len();
        let mut running = self.running_status;
        // SAFETY: 调用方按事件数 × 每事件最大字节数（7）+ 32 字节余量预分配容量；
        // 每事件最多写 4 字节（含 delta），末尾事件多写的第 4 字节落在余量内。
        unsafe {
            let ptr = self.data.as_mut_ptr();
            let mut pos = self.pos;
            let word = *words.get_unchecked(idx);
            let status = (word >> 8) as u8;
            if delta < (1 << 7) {
                if running != status {
                    running = status;
                    let out = (word & 0xFFFF_FF00) | u32::from(delta as u8);
                    std::ptr::write_unaligned(ptr.add(pos) as *mut u32, out);
                    pos += 4;
                } else {
                    let out = ((word >> 8) & 0x00FF_FF00) | u32::from(delta as u8);
                    std::ptr::write_unaligned(ptr.add(pos) as *mut u32, out);
                    pos += 3;
                }
            } else {
                write_varlen_unchecked(ptr, &mut pos, delta);
                if running != status {
                    running = status;
                    let out = word >> 8;
                    std::ptr::write_unaligned(ptr.add(pos) as *mut u32, out);
                    pos += 3;
                } else {
                    let out = (word >> 16) as u16;
                    std::ptr::write_unaligned(ptr.add(pos) as *mut u16, out);
                    pos += 2;
                }
            }
            for i in (idx + 1)..len {
                let word = *words.get_unchecked(i);
                let status = (word >> 8) as u8;
                if running != status {
                    running = status;
                    std::ptr::write_unaligned(ptr.add(pos) as *mut u32, word);
                    pos += 4;
                } else {
                    let out = (word >> 8) & 0x00FF_FF00;
                    std::ptr::write_unaligned(ptr.add(pos) as *mut u32, out);
                    pos += 3;
                }
            }
            self.pos = pos;
        }
        self.running_status = running;
        self.last_tick = tick;
    }

    #[inline(always)]
    pub(super) fn emit_midi(
        &mut self,
        tick: u32,
        status: u8,
        first_data: u8,
        second_data: u8,
        two_data: bool,
    ) {
        if self.first.is_none() {
            self.first = Some(FirstEvent {
                tick,
                body: FirstBody::Midi {
                    status,
                    data: [first_data, second_data],
                    len: if two_data { 2 } else { 1 },
                },
            });
            self.last_tick = tick;
            self.running_status = status;
            return;
        }
        let delta = tick.saturating_sub(self.last_tick);
        debug_assert!(self.pos + 7 <= self.data.capacity());
        // SAFETY: 调用方按“事件数 × 每事件最大字节数”预分配容量；
        // `debug_assert!` 在调试构建校验，写入位置严格小于 capacity。
        unsafe {
            let ptr = self.data.as_mut_ptr();
            write_varlen_unchecked(ptr, &mut self.pos, delta);
            if self.running_status != status {
                *ptr.add(self.pos) = status;
                self.pos += 1;
                self.running_status = status;
            }
            *ptr.add(self.pos) = first_data;
            self.pos += 1;
            if two_data {
                *ptr.add(self.pos) = second_data;
                self.pos += 1;
            }
        }
        self.last_tick = tick;
    }

    #[inline(always)]
    pub(super) fn emit_raw(&mut self, tick: u32, bytes: &[u8]) {
        if self.first.is_none() {
            self.first = Some(FirstEvent {
                tick,
                body: FirstBody::Raw(bytes.to_vec()),
            });
            self.last_tick = tick;
            self.running_status = 0;
            return;
        }
        let delta = tick.saturating_sub(self.last_tick);
        debug_assert!(self.pos + 4 + bytes.len() <= self.data.capacity());
        // SAFETY: 同上，容量上界包含 raw 事件体长度 + 4 字节 delta 上界。
        unsafe {
            let ptr = self.data.as_mut_ptr();
            write_varlen_unchecked(ptr, &mut self.pos, delta);
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr.add(self.pos), bytes.len());
            self.pos += bytes.len();
        }
        self.running_status = 0;
        self.last_tick = tick;
    }

    pub(super) fn finish(mut self) -> (Vec<u8>, Option<FirstEvent>, u32, Option<u8>) {
        debug_assert!(self.pos <= self.data.capacity());
        // SAFETY: pos 以内的字节全部由上面两个写出方法初始化。
        unsafe {
            self.data.set_len(self.pos);
        }
        (
            self.data,
            self.first,
            self.last_tick,
            (self.running_status != 0).then_some(self.running_status),
        )
    }
}

/// 无边界检查的 varlen 写出（调用方保证容量充足）。
#[inline(always)]
unsafe fn write_varlen_unchecked(ptr: *mut u8, pos: &mut usize, value: u32) {
    let value = value & VARLEN_MASK;
    unsafe {
        if value < (1 << 7) {
            *ptr.add(*pos) = value as u8;
            *pos += 1;
            return;
        }
        if value >= (1 << 21) {
            *ptr.add(*pos) = (((value >> 21) & 0x7F) as u8) | 0x80;
            *pos += 1;
        }
        if value >= (1 << 14) {
            *ptr.add(*pos) = (((value >> 14) & 0x7F) as u8) | 0x80;
            *pos += 1;
        }
        *ptr.add(*pos) = (((value >> 7) & 0x7F) as u8) | 0x80;
        *pos += 1;
        *ptr.add(*pos) = (value & 0x7F) as u8;
        *pos += 1;
    }
}

/// 按边界状态组装首事件字节（delta + 可选状态字节 + 数据/事件体）。
pub(super) fn build_first_prefix(
    first: &FirstEvent,
    prev_tick: u32,
    prev_status: Option<u8>,
) -> Vec<u8> {
    let delta = first.tick.saturating_sub(prev_tick);
    let capacity = match &first.body {
        FirstBody::Raw(bytes) => 4 + bytes.len(),
        FirstBody::Midi { .. } => 5,
    };
    let mut out = Vec::with_capacity(capacity);
    push_varlen_to_vec(&mut out, delta);
    match &first.body {
        FirstBody::Raw(bytes) => out.extend_from_slice(bytes),
        FirstBody::Midi { status, data, len } => {
            if prev_status != Some(*status) {
                out.push(*status);
            }
            out.push(data[0]);
            if *len >= 2 {
                out.push(data[1]);
            }
        }
    }
    out
}
