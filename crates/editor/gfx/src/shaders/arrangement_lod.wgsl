// 走带 LOD cell 渲染着色器（概览档）
//
// 画 `lane_count × columns` 个 dense cell（instance_index 映射 槽/列），
// VS 不算 storage；FS 读 cell 的 256 位 key 掩码，按像素纵坐标反推覆盖的 key 区间，
// 命中则输出轨道色 × 0.4（与 arrangement_note.wgsl 的描边色口径一致）。
// 空 cell 在 FS discard；不剔除任何音符的覆盖像素。

const BORDER_DARKEN_FACTOR: f32 = 0.4;

@group(0) @binding(0) var<uniform> u: Uniforms;
@group(0) @binding(1) var<uniform> lod: LodUniform;
@group(0) @binding(2) var<storage, read> cells: array<u32>;
@group(0) @binding(3) var<storage, read> lane_colors: array<u32>;

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) @interpolate(flat) cell_index: u32,
    @location(2) @interpolate(flat) color: vec4<f32>,
};

@vertex
fn vs_main(
    @builtin(vertex_index) vertex_index: u32,
    @builtin(instance_index) instance_index: u32,
) -> VertexOutput {
    let cols = max(lod.columns, 1u);
    let slot = instance_index / cols;
    let col = instance_index % cols;
    var local_offset: vec2<f32>;
    switch vertex_index {
        case 0u: { local_offset = vec2<f32>(0.0, 0.0); }
        case 1u: { local_offset = vec2<f32>(0.0, 1.0); }
        case 2u: { local_offset = vec2<f32>(1.0, 0.0); }
        case 3u: { local_offset = vec2<f32>(1.0, 1.0); }
        default: { local_offset = vec2<f32>(0.0, 0.0); }
    }

    let x0 = u.canvas_offset.x + f32(col) * lod.cell_px;
    let lane = f32(lod.first_lane + slot);
    // 纵向扩出 half_h：精确音符以音高中心上下 half_h 居中，键 127 顶部音符会
    // 溢出泳道上界、键 0 会溢出下界（4px 条高 > 0 时必有 2px 出血）。
    let half_h = max(u.note_height * 0.5, 0.5);
    let quad_h = u.lane_height + half_h * 2.0;
    let y0 = lane * u.lane_height - u.scroll.y + u.canvas_offset.y - half_h;
    let px = x0 + local_offset.x * lod.cell_px;
    let py = y0 + local_offset.y * quad_h;
    let ndc_x = (px / max(u.viewport_size.x, 1.0)) * 2.0 - 1.0;
    let ndc_y = 1.0 - (py / max(u.viewport_size.y, 1.0)) * 2.0;

    var output: VertexOutput;
    output.clip_position = vec4<f32>(ndc_x, ndc_y, 0.0, 1.0);
    output.uv = local_offset;
    output.cell_index = instance_index;
    let packed = lane_colors[slot];
    let r = f32((packed >> 16u) & 0xFFu) / 255.0;
    let g = f32((packed >> 8u) & 0xFFu) / 255.0;
    let b = f32(packed & 0xFFu) / 255.0;
    output.color = vec4<f32>(
        r * BORDER_DARKEN_FACTOR,
        g * BORDER_DARKEN_FACTOR,
        b * BORDER_DARKEN_FACTOR,
        1.0,
    );
    return output;
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    let lh = max(u.lane_height, 0.0001);
    let key_h = lh / 128.0;
    let half_h = max(u.note_height * 0.5, 0.5);
    // 相对泳道顶的像素纵坐标（cell quad 上下各扩出 half_h）
    let y_local = in.uv.y * (lh + half_h * 2.0) - half_h;
    // 精确音符中心：y = lane_top + (127.5 - key) * key_h
    // 求与该像素中心相距 ≤ half_h 的 key 区间。
    let center_k = 127.5 - y_local / key_h;
    let span = half_h / key_h;
    let lo_f = center_k - span;
    let hi_f = center_k + span;
    let lo_i = i32(ceil(lo_f));
    let hi_i = i32(floor(hi_f));
    // WGSL 的 discard 仅 demote 片元，不终止控制流，必须显式 return。
    // 否则 hi_i < 0 时下方负值转 u32 会回绕成 0xFFFFFFFF，for 循环跑约 43 亿次
    // （窄泳道底部像素实测触发 GPU TDR / device lost，2026-12-19 真机定位）。
    if (hi_i < 0 || lo_i > 255) {
        discard;
        return in.color;
    }
    let lo = u32(clamp(lo_i, 0, 255));
    let hi = u32(clamp(hi_i, 0, 255));
    if (lo > hi) {
        discard;
        return in.color;
    }

    let base = in.cell_index * 8u;
    let w_start = lo >> 5u;
    let w_end = hi >> 5u;
    var hit = false;
    for (var w = w_start; w <= w_end; w = w + 1u) {
        let lo_bit = select(0u, lo & 31u, w == w_start);
        let hi_bit = select(31u, hi & 31u, w == w_end);
        let range_mask = (0xffffffffu >> (31u - hi_bit)) & (0xffffffffu << lo_bit);
        if ((cells[base + w] & range_mask) != 0u) {
            hit = true;
            break;
        }
    }
    if (!hit) {
        discard;
    }
    return in.color;
}
