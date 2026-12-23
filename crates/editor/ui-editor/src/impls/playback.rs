//! 播放键色增量扫描
//!
//! 包含：`PlaybackScanState` 缓存结构 + `update_playback_key_colors` 方法。
//!
//! 拆分原因：`editor_impl.rs` 接近 600 行限制，按职责拆分。

use crate::editor_state::EditorData;
use crate::playback_key_colors::PlaybackKeyColors;
use crate::spatial_index::{NoteRef, NoteSpatialIndex};
use crate::{Editor, onion_track_color};

/// 一条当前活跃的播放键色候选音符。
///
/// 着色按 PFA 键色优先级在每键上取 `(start_tick, track)` 最大者
/// （最近按下胜出；同起点更高轨下标胜出），与 `active_notes` 的插入顺序无关。
#[derive(Debug, Clone, Copy)]
pub(crate) struct ActivePlaybackNote {
    pub(crate) end_tick: u32,
    pub(crate) start_tick: u32,
    pub(crate) track: u16,
    /// 键色字节偏移 `key * 4`。
    pub(crate) offset: usize,
    pub(crate) color: [u8; 4],
}

/// 播放键色增量扫描状态
///
/// 用于避免 `update_playback_key_colors` 每帧 O(N) 全量扫描，
/// 其中 N = `start_tick <= 当前 tick` 的音符数（随播放时间线性增长）。
///
/// 通过缓存上次扫描位置和当前活跃音符集合，把每帧扫描量降到
/// O(新进入活跃的音符) + O(活跃音符 retain)。
///
/// 触发全量重建的条件：
/// - 首次调用（`notes_gen == None`）
/// - 音符数据世代变化（`EditorData::track_notes_gen` 变化：编辑音符、装载新文档）
/// - tick 回退（循环播放、用户拖动进度条）
/// - tick 大幅前跳（用户 seek）
#[derive(Default)]
pub(crate) struct PlaybackScanState {
    /// 上次扫描到的 tick（用于判断 tick 方向）
    pub last_tick: f32,
    /// 每条音轨上次扫描到的索引（partition_point 结果缓存）
    pub scan_idx: Vec<usize>,
    /// 当前活跃音符缓存：每帧 retain 清理已结束音符，涂色时按 PFA 优先级逐键胜出。
    pub active_notes: Vec<ActivePlaybackNote>,
    /// 上次构建索引时的**音符内容世代**（`EditorData::track_notes_gen`）。
    ///
    /// 2026-10-17（审计 §五）修正：此前比对的是 `doc as *const MidiDocument` 地址，
    /// 两个方向都会漏判：
    ///
    /// 1. **就地编辑**（增/删/改音符）不改变文档地址 → 索引被判有效，此后全量重建会拿陈旧索引着色；
    /// 2. **换文档**（旧文档 drop、新文档分配到同地址）→ 误判为同一份，残留上一份文档的键色。
    ///
    /// `track_notes_gen` 是代码库既有的音符内容世代（`mark_track_notes_changed`，
    /// 所有音符写入入口都必须 bump），且装载新文档时也会 bump
    /// （`Root::set_midi_document` / `host::editor_ops::set_midi_document`）。
    pub notes_gen: Option<u64>,
    /// 跨所有轨的播放键色空间索引（按 doc 缓存），用于全量重建时 O(活跃) 取活跃音符。
    /// `None` 表示未构建（超大工程超阈值）或已重置，调用方回退 O(end) 线性扫描。
    pub key_color_index: Option<PlaybackKeyIndex>,
}

/// 播放键色空间索引承载结构
///
/// 由 `rebuild_playback_key_index` 从文档所有轨音符一次性构建（按 doc 缓存），
/// 全量重建 `update_playback_key_colors` 时经 `NoteSpatialIndex::update_query`
/// 直接取得在 `tick` 活跃的音符，复杂度与已播放音符总量无关。
pub(crate) struct PlaybackKeyIndex {
    /// 跨轨音符空间索引（音符按 start_tick 排序，支持 [tick,tick] 区间活跃查询）
    pub index: NoteSpatialIndex,
    /// 全局音符索引 → 所属音轨（用于取洋葱皮轨道色）
    pub track_of: Vec<u16>,
    /// 全局音符索引 → 键位（用于着色偏移 key*4）
    pub key_of: Vec<u8>,
    /// 全局音符索引 → 起点 tick（PFA 键色优先级：起点越大越优先）
    pub start_of: Vec<u32>,
    /// 全局音符索引 → 结束 tick（用于增量 retain 清理）
    pub end_of: Vec<u32>,
}

/// 播放键色空间索引最大音符数
///
/// 超过此规模不构建索引，回退 O(end) 线性扫描（避免超大工程 O(N log N) 建树 /
/// 数百 MB 临时内存峰值）。该量级下线性扫描虽慢但安全、不阻塞。
const PLAYBACK_KEY_INDEX_MAX_NOTES: usize = 2_000_000;

/// 判定 seek 阈值（单位：tick）
///
/// 超过此阈值视为用户 seek，需要全量重建。
/// 保守取 5 秒等价 tick（480 PPQ @ 120BPM ≈ 960 tick/秒 → 4800 tick）
const SEEK_THRESHOLD_TICKS: f32 = 5000.0;

/// 播放键色状态 bundle（T-30 slice 4）：颜色缓存 + 增量扫描状态。
///
/// 颜色计算与扫描游标同属一份状态：开关、文档世代、播放位置共同决定输出。
/// 行为与状态放在一起，`Editor` 只保留公开委托。
#[derive(Default)]
pub(crate) struct PlaybackKeyState {
    /// 着色开关 + 256 键 RGBA 缓存。
    pub(crate) key_colors: PlaybackKeyColors,
    /// 增量扫描游标与跨轨索引。
    pub(crate) scan: PlaybackScanState,
}

impl Editor {
    /// 当前播放键色（`key * 4` 起的 RGBA，alpha = 0 表示该键无高亮）。
    ///
    /// 卷帘键盘列的演奏洋葱皮由 UI 层每帧读取本数组绘制；开关关闭时
    /// `update_playback_key_colors` 提前返回、`set_playback_key_colors_enabled`
    /// 清空数组，因此调用方无需另行判断开关。
    #[inline]
    pub fn playback_key_colors(&self) -> &[u8; 1024] {
        &self.playback_key_state.key_colors.colors
    }
}

impl PlaybackKeyState {
    /// 根据当前播放位置，计算每个 key 上被洋葱皮音符覆盖的颜色
    ///
    /// 直接从 `MidiDocument.track_notes()` 读取，数据已在 MIDI 导入时按 track 分组
    /// 并按 `start_tick` 升序排列。使用 `partition_point` 二分查找当前 tick 的活动音符。
    ///
    /// 播放停止时（`playback_position == 0.0`）清空颜色立即返回。
    /// 当 `playback_key_colors_enabled == false` 时直接返回。
    ///
    /// # 性能策略（增量扫描 + 跨轨空间索引）
    ///
    /// 朴素实现遍历 `[0, end)` 区间所有音符，复杂度 O(end)，其中 `end` 随播放时间
    /// 线性增长——百万级音符的 MIDI 播放数分钟后，每次全量重建可达数百 ms。
    ///
    /// 本方法维护 `PlaybackScanState` 缓存上次扫描位置和当前活跃音符集合：
    /// - 正常播放：增量扫描新进入的音符 + retain 清理已结束音符，每帧 O(活跃音符数)
    /// - seek / 循环回绕 / 文档切换：触发全量重建
    ///
    /// 全量重建优先使用 `key_color_index`（跨所有轨空间索引），经
    /// `update_query(tick, tick, 0, 255, _)` 直接取得在 `tick` 活跃的音符，
    /// 复杂度 O(活跃音符数)，与已播放音符总量无关。仅文档切换时构建一次索引。
    pub(crate) fn update(&mut self, data: &EditorData, playback_position: f32) {
        puffin::profile_function!();
        if !self.key_colors.enabled {
            return;
        }

        if (playback_position - 0.0).abs() < f32::EPSILON {
            self.key_colors.clear();
            // 停止时重置扫描状态，下次播放从头开始。
            // 注意：保留 key_color_index（仅依赖文档音符，与播放进度无关），
            // 避免重启后首帧全量重建退回 O(end) 线性扫描。
            self.scan.last_tick = 0.0;
            self.scan.scan_idx.clear();
            self.scan.active_notes.clear();
            return;
        }

        let tick = playback_position;
        let tick_u32 = tick as u32;

        // 一次性取出文档相关标量后立即释放文档不可变借用，避免在后续 `&mut self`
        // 调用（`rebuild_playback_key_index`）时因同时存在借用而触发借用冲突。
        let (track_count, notes_gen, need_full_rebuild) = {
            let Some(doc) = data.document.as_ref() else {
                return;
            };
            // 用音符内容世代（而非文档地址）判断数据是否变化：见 `notes_gen` 字段文档
            let notes_gen = data.track_notes_gen;
            let notes_changed = self.scan.notes_gen != Some(notes_gen);
            let last_tick = self.scan.last_tick;
            let need_full_rebuild =
                notes_changed || tick < last_tick || (tick - last_tick) > SEEK_THRESHOLD_TICKS;
            (doc.track_count(), notes_gen, need_full_rebuild)
        };

        // 全量重建与增量扫描各自并入 active_notes，只差起点与复杂度。
        if need_full_rebuild {
            self.rebuild_active_notes(data, track_count, notes_gen, tick, tick_u32);
        } else {
            // 同一 u32 tick 内（亚 tick 变化）活跃集合不会变化，直接沿用上一帧颜色。
            if tick_u32 != self.scan.last_tick as u32 {
                self.scan_incremental(data, track_count, tick_u32);
            }
        }

        self.scan.last_tick = tick;

        // 用活跃音符集合涂色：每键按 PFA 优先级取 (start_tick, track) 最大者，
        // 遍历量 O(活跃音符数)，与插入顺序无关。
        let mut new_colors = [0u8; 1024];
        let mut best_priority = [0u64; 256];
        for note in &self.scan.active_notes {
            let key = note.offset / 4;
            if key >= 256 || note.offset + 4 > new_colors.len() {
                continue;
            }
            let priority = ((u64::from(note.start_tick) << 16) | u64::from(note.track)) + 1;
            if priority > best_priority[key] {
                best_priority[key] = priority;
                new_colors[note.offset..note.offset + 4].copy_from_slice(&note.color);
            }
        }
        self.key_colors.colors = new_colors;
    }

    /// 全量重建活跃音符集合（音符世代变化、tick 回退或大幅前跳时）
    ///
    /// 仅在音符数据变化时重建空间索引；随后优先经 `key_color_index` 的
    /// O(活跃) 路径取音符，超大工程未建索引时回退 O(end) 线性扫描。
    ///
    /// 文档不可用时直接返回：调用方 `update` 已用同一 `&EditorData` 判定文档存在，
    /// 其间不存在可改变 `document` 的操作，故该分支不可达。
    fn rebuild_active_notes(
        &mut self,
        data: &EditorData,
        track_count: usize,
        notes_gen: u64,
        tick: f32,
        tick_u32: u32,
    ) {
        // 仅在音符数据变化时重建索引（按世代缓存，避免每次 seek/循环重复建树）
        if self.scan.notes_gen != Some(notes_gen) {
            self.rebuild_index(data, track_count, notes_gen);
        }

        let Some(doc) = data.document.as_ref() else {
            return;
        };

        // 全量重建需保证 scan_idx 容量与 track_count 对齐（首次/重置后长度为 0）
        if self.scan.scan_idx.len() != track_count {
            self.scan.scan_idx = vec![0; track_count];
        }

        if let Some(ki) = &self.scan.key_color_index {
            // O(活跃) 路径：直接查询在 [tick, tick] 区间活跃的音符
            let mut result = Vec::new();
            ki.index.update_query(tick, tick, 0, 255, &mut result);
            self.scan.active_notes.clear();
            for &gi in &result {
                let end_tick = ki.end_of[gi];
                // 与原 O(end) 路径一致：仅 end_tick > tick 的音符视为活跃
                if end_tick <= tick_u32 {
                    continue;
                }
                let track = ki.track_of[gi];
                let key = ki.key_of[gi] as usize;
                let color = onion_track_color(track as usize);
                self.scan.active_notes.push(ActivePlaybackNote {
                    end_tick,
                    start_tick: ki.start_of[gi],
                    track,
                    offset: key * 4,
                    color,
                });
            }
            // 维持 scan_idx 不变量，使后续增量路径保持 O(活跃) 而非退回 O(end)
            for (track_idx, scan_idx) in self.scan.scan_idx.iter_mut().enumerate().take(track_count)
            {
                let notes = doc.track_notes(track_idx);
                if notes.is_empty() {
                    continue;
                }
                let end = notes.partition_point(tick_u32.wrapping_add(1));
                *scan_idx = end;
            }
        } else {
            // 回退：超大工程（超阈值未建索引）走原 O(end) 线性扫描
            self.scan = PlaybackScanState {
                last_tick: tick,
                scan_idx: vec![0; track_count],
                active_notes: Vec::new(),
                notes_gen: Some(notes_gen),
                key_color_index: None,
            };

            for track_idx in 0..track_count {
                let notes = doc.track_notes(track_idx);
                if notes.is_empty() {
                    continue;
                }
                let color = onion_track_color(track_idx);
                // ChunkedList::partition_point(tick+1) = 第一个 tick > tick_u32 的索引
                // （等价于旧 `partition_point(|n| n.start_tick <= tick_u32)`）
                let end = notes.partition_point(tick_u32.wrapping_add(1));
                self.scan.scan_idx[track_idx] = end;
                // 仅扫描 [start, end) 区间——新进入活跃的音符
                let track = u16::try_from(track_idx).unwrap_or(u16::MAX);
                for n in notes.iter().take(end) {
                    if n.end_tick() > tick_u32 {
                        let offset = (n.key as usize) * 4;
                        self.scan.active_notes.push(ActivePlaybackNote {
                            end_tick: n.end_tick(),
                            start_tick: n.start_tick,
                            track,
                            offset,
                            color,
                        });
                    }
                }
            }
        }
    }

    /// 增量扫描新进入活跃的音符，并清理已结束的音符
    ///
    /// 从 `scan_idx` 记录的游标继续，把本帧新进入的音符 push 进 `active_notes`；
    /// 随后 retain 掉已结束的音符（活跃音符数通常 < 几百）。
    ///
    /// 性能（224M 音符 / 25k 轨实测）：每帧对每轨做一次 `partition_point` 的随机内存
    /// 访问合计约 16ms/帧；改为从缓存游标顺序前进（每轨只读 `start_tick <= tick` 的
    /// 新音符，游标停在首个未来音符），整帧避免 25k 次二分。
    ///
    /// 文档不可用时直接返回：与 `rebuild_active_notes` 同理，该分支不可达。
    fn scan_incremental(&mut self, data: &EditorData, track_count: usize, tick_u32: u32) {
        let Some(doc) = data.document.as_ref() else {
            return;
        };

        if self.scan.scan_idx.len() < track_count {
            self.scan.scan_idx.resize(track_count, 0);
        }

        for track_idx in 0..track_count {
            let notes = doc.track_notes(track_idx);
            if notes.is_empty() {
                continue;
            }
            let color = onion_track_color(track_idx);
            let track = u16::try_from(track_idx).unwrap_or(u16::MAX);
            let mut idx = self.scan.scan_idx[track_idx];
            let len = notes.len();
            while idx < len {
                let Some(n) = notes.get(idx) else {
                    break;
                };
                if n.start_tick > tick_u32 {
                    break;
                }
                if n.end_tick() > tick_u32 {
                    let offset = (n.key as usize) * 4;
                    self.scan.active_notes.push(ActivePlaybackNote {
                        end_tick: n.end_tick(),
                        start_tick: n.start_tick,
                        track,
                        offset,
                        color,
                    });
                }
                idx += 1;
            }
            self.scan.scan_idx[track_idx] = idx;
        }

        // 清理已结束的音符（活跃音符数通常 < 几百，retain O(几百)）
        self.scan
            .active_notes
            .retain(|note| note.end_tick > tick_u32);
    }

    /// 为播放键色构建跨所有轨的空间索引（按 doc 缓存）
    ///
    /// 全量重建 `update_playback_key_colors` 原走 O(end) 线性扫描（end 随播放时间线性
    /// 增长）。改用本索引后，全量重建经 `update_query(tick, tick, 0, 255, _)` 直接取得
    /// 在 `tick` 活跃的音符，复杂度降为 O(活跃音符数)，与已播放音符总量无关。
    ///
    /// 仅在音符数据世代变化时调用一次；音符总量超阈值则置 `None`，由调用方回退线性扫描。
    ///
    /// # 参数
    /// - `notes_gen`：当前音符内容世代，写入 `notes_gen` 缓存，避免下一帧重复重建
    fn rebuild_index(&mut self, data: &EditorData, track_count: usize, notes_gen: u64) {
        puffin::profile_scope!("rebuild_playback_key_index");
        let Some(doc) = data.document.as_ref() else {
            return;
        };
        let mut note_refs: Vec<NoteRef> = Vec::new();
        let mut track_of: Vec<u16> = Vec::new();
        let mut key_of: Vec<u8> = Vec::new();
        let mut start_of: Vec<u32> = Vec::new();
        let mut end_of: Vec<u32> = Vec::new();

        // 边遍历边构建；超过阈值立即中止并回退线性扫描（避免超大工程 O(N log N) 建树）
        let mut aborted = false;
        for track_idx in 0..track_count {
            let notes = doc.track_notes(track_idx);
            for n in notes.iter() {
                if note_refs.len() >= PLAYBACK_KEY_INDEX_MAX_NOTES {
                    aborted = true;
                    break;
                }
                let gi = note_refs.len();
                let start = n.start_tick;
                let end = n.end_tick();
                note_refs.push(NoteRef {
                    tick: start as f32,
                    key: n.key as u16,
                    length: (end - start) as f32,
                    index: gi,
                });
                track_of.push(u16::try_from(track_idx).unwrap_or(u16::MAX));
                key_of.push(n.key);
                start_of.push(start);
                end_of.push(end);
            }
            if aborted {
                break;
            }
        }

        self.scan.notes_gen = Some(notes_gen);

        if aborted {
            self.scan.key_color_index = None;
            return;
        }

        let index = NoteSpatialIndex::from_note_refs(&note_refs);
        self.scan.key_color_index = Some(PlaybackKeyIndex {
            index,
            track_of,
            key_of,
            start_of,
            end_of,
        });
    }

    /// 清空播放键色并重置增量扫描状态
    ///
    /// 停止播放（手动停止或自然结束）后调用，使键盘恢复为「无颜色」状态。
    ///
    /// 仅重置颜色数组与扫描缓存，**不改变** `playback_position`：
    /// 自然结束时播放指示线应停留在结束位置（而非跳回 0），
    /// 手动停止由调用方负责复位 `playback_position`。
    ///
    /// 当 `playback_key_colors_enabled == false` 时颜色数组本就是全零，调用安全无损。
    pub(crate) fn clear(&mut self) {
        puffin::profile_function!();
        self.key_colors.clear();
        // 保留 key_color_index：它仅依赖文档音符，与播放进度无关，
        // 停止/重启不应使其失效（否则重启首帧会退回 O(end) 线性扫描）。
        self.scan.last_tick = 0.0;
        self.scan.scan_idx.clear();
        self.scan.active_notes.clear();
    }
}

impl Editor {
    /// 根据当前播放位置，计算每个 key 上被洋葱皮音符覆盖的颜色（委托 bundle）。
    pub fn update_playback_key_colors(&mut self) {
        self.playback_key_state
            .update(&self.editor_state.data, self.playback_position);
    }

    /// 清空播放键色并重置增量扫描状态（委托 bundle）。
    pub fn clear_playback_key_colors(&mut self) {
        self.playback_key_state.clear();
    }
}

impl PlaybackKeyState {
    /// 设置开关；关闭时同步清空扫描状态，下次启用从干净状态开始。
    pub(crate) fn set_enabled(&mut self, enabled: bool) {
        self.key_colors.set_enabled(enabled);
        if !enabled {
            self.scan = PlaybackScanState::default();
        }
    }

    /// 仅重置扫描游标，保留颜色数组（文档切换/编辑内部状态复位）。
    pub(crate) fn reset_scan(&mut self) {
        self.scan = PlaybackScanState::default();
    }
}
