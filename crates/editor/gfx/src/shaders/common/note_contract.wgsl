// 音符家族共享契约：实例 / 相机 / 视图状态布局，深度映射、取色与轨道闸门。
//
// 本文件不单独编译：`crate::shader` 的拼装常量通过 `concat!` 把它拼在
// 裁剪（cull）、预览（note）、洋葱皮（onion_note）各变体之前。这里的内容
// 同时属于两条裁剪路径与四个音符入口，改动必须同时核对横向 / 纵向两套变体
// 与 CPU 孪生（`lumino-cpu-onion`）。
//
// 布局与 Rust 侧逐字对齐：
//   - `NoteInstance` = wasabi `NoteVertex`（16B，严格对齐）；
//   - `CameraUniform` = 音符相机 uniform；
//   - `ViewState` = 当前音轨 + 洋葱皮开关/范围 + 静音位图（与 CPU 侧同布局）。
//
// 深度语义：预览 0.0（最前） < 主音轨区 < 洋葱皮区（当前轨优先）；区内按 PFA
// 画家序倒序映射 start_tick，同起点由有序源索引绘制顺序决胜。完整推导见同目录
// README.md。

/// 全部音符实例（16B，严格对齐 wasabi NoteVertex）。
struct NoteInstance {
    /// [start_tick, length_tick]
    start_length: vec2<f32>,
    /// 低 8 位 = key，高 24 位 = RGB
    key_color: u32,
    /// 低 8 位 = 边框像素宽，bits 8..15 = MIDI 力度（7 位），高 16 位 = 轨道编码（track_idx+1）
    border_width: u32,
}

/// 音符相机 uniform（横向 / 纵向共用同一份布局，仅绘制时交换轴语义）。
struct CameraUniform {
    scroll: vec2<f32>,
    zoom: vec2<f32>,
    viewport_size: vec2<f32>,
    canvas_offset: vec2<f32>,
    canvas_size: vec2<f32>,
    keyboard_width: f32,
    ruler_height: f32,
    max_key_index: f32,
    /// 力度颜色显示开关（0 = 关闭，非 0 = 按力度调整亮度）；占原 padding 槽位，布局仍 64B
    velocity_color_enabled: u32,
    _padding: vec2<f32>,
}

/// 视图状态：当前音轨（track_idx+1）+ 洋葱皮开关 + 显示范围 + 静音位图。
struct ViewState {
    current_track: u32,
    /// 洋葱皮（非主音轨实例）是否可见：0 = 隐藏（工具栏开关默认关闭）
    onion_visible: u32,
    /// 洋葱皮显示范围的 track_enc 下界（含）；`first > last` = 空区间
    onion_first: u32,
    /// 洋葱皮显示范围的 track_enc 上界（含）
    onion_last: u32,
    muted_bits: array<vec4<u32>, 512>,
}

/// 本 chunk 的全局基准（跨 chunk 索引连续）：`chunk_start` = 本 chunk 首实例的
/// 全局索引（与 cull 阶段共用同一 uniform 槽位数据，零额外分配）。
struct ChunkInfo {
    instance_count: u32,
    chunk_start: u32,
    chunk_count: u32,
    _padding: u32,
}

/// 预览音符哨兵（`border_width`）：预览层（`note.wgsl`）不走轨道语义。
const PREVIEW_BORDER_SENTINEL: u32 = 0xFFFFFFFFu;

// ── 深度语义：PFA 画家序反向深度（钢琴卷帘音符层，2026-12）────────────────
//
//   1) 分层：预览 0.0（最前） < 主音轨区 MAIN_DEPTH_REGION_BITS < 洋葱皮区
//      ONION_DEPTH_REGION_BITS —— 预览恒覆盖主轨，当前轨恒覆盖洋葱皮（保持
//      当前轨道优先）；同一区内的音符才参与 PFA 显示顺序比较。
//   2) 区内顺序：Piano From Above 画家序按 `(start_tick, 轨下标, 轨内事件序)`
//      升序绘制、后画者覆盖 ⇒ 后起音符（start_tick 更大）更靠前。本函数把
//      start_tick 线性倒序映射到「区域起点 + 槽位」：start 越大 bit 模式越小，
//      深度越靠前；start 相同时深度相等，由**有序源序绘制**（`vs_direct` /
//      `vs_point` 按源索引升序，先低轨/早事件、后高轨/晚事件）配合 `LessEqual`
//      的「后画覆盖」决胜，与本文件锁定的总序一致。
//   3) 容量与饱和：每区 DEPTH_REGION_SLOTS 槽（5.2 亿 tick），覆盖项目规模；
//      超过槽数的 start_tick 饱和到区底（更靠前，确定性）。
//   4) 值域：区域起点取最小正规格数 2^-126，洋葱区顶 0.25 < 远平面 1.0，
//      全程正规格数、无 denormal、不越远平面。

/// 主音轨区起点位模式（2^-126，最小正规格数）
const MAIN_DEPTH_REGION_BITS: u32 = 0x00800000u;
/// 洋葱皮区起点位模式 = 主区起点 + 区容量
const ONION_DEPTH_REGION_BITS: u32 = 0x1F800000u;
/// 每区槽位数（5.2 亿）：覆盖项目 2.9 亿音符目标
const DEPTH_REGION_SLOTS: u32 = 0x1F000000u;

/// PFA 反向深度：start_tick 越大越靠前（bit 模式越小）；起点相同则深度相同。
///
/// 正浮点位模式在 [0, 1) 随数值单调递增，故槽位倒序严格等价于 PFA 起点降序；
/// 值恒为正规格数、恒 < 远平面 1.0。NaN / 负值按 0 处理。
fn pfa_region_depth(region_bits: u32, start_tick: f32) -> f32 {
    let max_slot = f32(DEPTH_REGION_SLOTS - 1u);
    let tick = select(clamp(start_tick, 0.0, max_slot), 0.0, start_tick != start_tick);
    // f32 在大数处无法精确表示 520093695，转回 u32 后再夹一次避免无符号下溢。
    let slot = min(u32(tick), DEPTH_REGION_SLOTS - 1u);
    let rank = DEPTH_REGION_SLOTS - 1u - slot;
    return bitcast<f32>(region_bits + rank);
}

/// 解包 key_color → vec4 RGBA（alpha 恒为 1.0，与 wasabi 一致）。
fn unpack_key_color(packed: u32) -> vec4<f32> {
    let rgb = packed >> 8u;
    let r = f32((rgb >> 16u) & 0xFFu) / 255.0;
    let g = f32((rgb >> 8u) & 0xFFu) / 255.0;
    let b = f32(rgb & 0xFFu) / 255.0;
    return vec4<f32>(r, g, b, 1.0);
}

/// 矩形四角偏移（三角形带顺序），同时作为 UV 使用。
fn corner_offset(vertex_index: u32) -> vec2<f32> {
    var local_offset: vec2<f32>;
    switch vertex_index {
        case 0u: { local_offset = vec2<f32>(0.0, 0.0); }
        case 1u: { local_offset = vec2<f32>(0.0, 1.0); }
        case 2u: { local_offset = vec2<f32>(1.0, 0.0); }
        case 3u: { local_offset = vec2<f32>(1.0, 1.0); }
        default: { local_offset = vec2<f32>(0.0, 0.0); }
    }
    return local_offset;
}

/// 屏幕像素坐标 → NDC（y 轴向下为正，故 NDC y 取反）。
fn screen_to_ndc(screen_pos: vec2<f32>) -> vec2<f32> {
    let ndc_x = (screen_pos.x / camera.viewport_size.x) * 2.0 - 1.0;
    let ndc_y = 1.0 - (screen_pos.y / camera.viewport_size.y) * 2.0;
    return vec2<f32>(ndc_x, ndc_y);
}
