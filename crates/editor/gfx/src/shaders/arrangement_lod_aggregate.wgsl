// 走带 LOD 聚合 compute 着色器（概览档：把逐音符 quad 聚合成 lane × 1px 列掩码）
//
// 复用 `arrangement_cull.wgsl` 的区间 dispatch 协议（binding 6 动态 uniform），
// 但输出不是可见索引，而是 cell 缓冲：
//   cell = 可见泳道槽 × 屏幕列；每 cell 8×u32 = 256 位 key 掩码。
// 每个候选音符按精确 `arrangement_note.wgsl` 公式求屏幕列范围（最小宽 1px），
// 对覆盖列做一次 atomicOr。不丢任何音符（硬约束：亚像素音符仍须绘制）。

@group(0) @binding(0) var<uniform> u: Uniforms;
@group(0) @binding(1) var<uniform> cull_info: CullUniform;
@group(0) @binding(2) var<storage, read> all_instances: array<NoteInstance>;
@group(0) @binding(3) var<storage, read> lane_index: array<f32>;
@group(0) @binding(4) var<storage, read_write> cells: array<atomic<u32>>;
@group(0) @binding(5) var<uniform> lod: LodUniform;
@group(0) @binding(6) var<uniform> cull_range: CullRangeInfo;

@compute @workgroup_size(256)
fn main(
    @builtin(workgroup_id) workgroup_id: vec3<u32>,
    @builtin(local_invocation_id) local_id: vec3<u32>,
) {
    // 与 arrangement_cull.wgsl 相同的区间线性化
    let wg_linear = workgroup_id.x + workgroup_id.y * cull_range.dispatch_cols;
    let within = local_id.x + wg_linear * 256u;
    let local_index = cull_range.start + within;
    let index = cull_info.chunk_start + local_index;
    if (within >= cull_range.len
        || local_index >= cull_info.chunk_count
        || index >= cull_info.instance_count) {
        return;
    }

    let instance = all_instances[local_index];
    let length = instance.start_length.y;
    if (length <= 0.0) {
        return;
    }

    // 文档音轨 → 泳道 → 可见泳道槽；静音/隐藏轨 lane_index = f32::MAX 被排除
    let track_enc = instance.border_width >> 16u;
    if (track_enc == 0u) {
        return;
    }
    let track = track_enc - 1u;
    if (track >= arrayLength(&lane_index)) {
        return;
    }
    let lane_f = lane_index[track];
    let first = f32(lod.first_lane);
    let past_last = first + f32(lod.lane_count);
    if (!(lane_f >= first && lane_f < past_last)) {
        return;
    }
    let slot = u32(lane_f) - lod.first_lane;

    // 屏幕列范围：与 arrangement_note.wgsl 同源——x = cox + tick*zoom - scroll，
    // 宽度取 max(length*zoom, 1px)；列相对画布左缘，像素中心判定用 ceil(x-0.5)。
    let rel_x = instance.start_length.x * u.zoom.x - u.scroll.x;
    let sw = max(length * u.zoom.x, 1.0);
    let cell_px = max(lod.cell_px, 0.0001);
    let c0 = i32(ceil(rel_x / cell_px - 0.5));
    let c1 = i32(ceil((rel_x + sw) / cell_px - 0.5));
    let start_c = max(c0, 0);
    let end_c = min(c1, i32(lod.columns));
    if (end_c <= start_c) {
        return;
    }

    let key_u = instance.key_color & 0xFFu;
    let word = key_u >> 5u;
    let bit = 1u << (key_u & 31u);
    let cell_len = arrayLength(&cells);
    for (var c = start_c; c < end_c; c = c + 1i) {
        let col = u32(c);
        let word_index = ((slot * lod.columns + col) * 8u) + word;
        if (word_index < cell_len) {
            atomicOr(&cells[word_index], bit);
        }
    }
}
