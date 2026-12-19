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
// 深度语义：预览 0.0（最前） < 主音轨区 < 洋葱皮区，区内按全局源索引全序，
// 与绘制顺序无关（cull 的 atomicAdd 输出顺序逐帧随机，同深度「后画者胜」
// 会导致重叠描边闪烁）。完整推导见同目录 README.md。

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

// ── 深度语义：区域化位空间映射（确定性 z-order，2026-09 黑乐谱加固）────────
//
//   1) 分层：预览 0.0（最前） < 主音轨区 MAIN_DEPTH_REGION_BITS < 洋葱皮区
//      ONION_DEPTH_REGION_BITS —— 预览恒覆盖主轨，主轨恒覆盖洋葱皮。
//   2) 区内全序：深度取「区域起点 + 全局源索引」的 f32 正位空间线性映射
//      （bitcast 后位模式单调 ⇒ 索引严格等价于深度序）。全局索引 =
//      chunk_start + 本地可见索引，跨 chunk 不重置；索引跨帧稳定，
//      故重叠音符胜者恒为索引小者，与 cull 顺序/帧号无关。
//   3) 容量与饱和：每区 DEPTH_REGION_SLOTS 槽（5.2 亿实例），覆盖项目
//      2.9 亿音符目标；超过槽数的极端索引饱和到区顶（确定性）。
//   4) 值域：区域起点取最小正规格数 2^-126，洋葱区顶 0.25 < 远平面 1.0，
//      全程正规格数、无 denormal、不越远平面。

/// 主音轨区起点位模式（2^-126，最小正规格数）
const MAIN_DEPTH_REGION_BITS: u32 = 0x00800000u;
/// 洋葱皮区起点位模式 = 主区起点 + 区容量
const ONION_DEPTH_REGION_BITS: u32 = 0x1F800000u;
/// 每区槽位数（5.2 亿）：覆盖项目 2.9 亿音符目标
const DEPTH_REGION_SLOTS: u32 = 0x1F000000u;

/// 区域内深度：区域起点 + 全局源索引（超出槽数饱和到区顶）。
///
/// 正浮点位模式随数值单调递增，故同一区内索引严格等价于深度序，
/// 且值恒为正规格数、恒 < 远平面 1.0。
fn region_depth(region_bits: u32, global_index: u32) -> f32 {
    return bitcast<f32>(region_bits + min(global_index, DEPTH_REGION_SLOTS - 1u));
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
