// 走带音符族共享声明（cull / 音符绘制 / LOD 聚合 / LOD 渲染）。
//
// 由 `crate::shader` 的 ARRANGEMENT_*_SHADER_WGSL 通过 `concat!` 拼在各变体入口之前；
// 单独解析本文件会因缺少绑定与入口而失败。
//
// 布局与 Rust 侧逐字对齐：
//   - NoteInstance = 16B（与 `lumino-note-core` 共享契约）
//   - Uniforms = ArrangementNoteUniform（48B）
//   - CullUniform / DrawIndirectArgs / CullRangeInfo / LodUniform 均为 16B 对齐布局。

struct NoteInstance {
    start_length: vec2<f32>,  // [start_tick, length_tick]
    key_color: u32,           // 低8位=key, 高24位=RGB
    border_width: u32,        // 低8位=边框像素宽, bits 8..15=力度, 高16位=track_idx+1
};

// ArrangementNoteUniform（scroll/zoom/viewport/canvas_offset/lane_height/note_height）
struct Uniforms {
    scroll: vec2<f32>,
    zoom: vec2<f32>,
    viewport_size: vec2<f32>,
    canvas_offset: vec2<f32>,
    lane_height: f32,
    note_height: f32,
    _pad: vec2<f32>,
};

struct CullUniform {
    instance_count: u32,
    chunk_start: u32,
    chunk_count: u32,
    _padding: u32,
};

struct DrawIndirectArgs {
    vertex_count: u32,
    instance_count: atomic<u32>,
    first_vertex: u32,
    first_instance: u32,
    _padding: vec4<u32>,
};

// 本次 dispatch 的实例区间：start/len 为全局实例下标范围（单 chunk），
// dispatch_cols 为 2D dispatch 的 x 维宽度（一维可容纳时 = 总 workgroup 数）。
struct CullRangeInfo {
    start: u32,
    len: u32,
    dispatch_cols: u32,
    _padding: u32,
};

// LOD 概览 cell 网格：可见泳道段 + 屏幕列数 + 逻辑列宽（与 ArrangementLodPlan 对应）。
struct LodUniform {
    first_lane: u32,
    lane_count: u32,
    columns: u32,
    cell_px: f32,
};
