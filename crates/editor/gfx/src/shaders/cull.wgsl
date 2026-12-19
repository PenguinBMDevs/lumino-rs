// 横向音符裁剪 compute 着色器 — 变体入口（紧凑 NoteInstance 布局：16 bytes，与 wasabi NoteVertex 对齐）。
//
// 本文件只保留 `main`：数据布局与深度/取色契约在 `common/note_contract.wgsl`，
// 轨道闸门在 `common/view_state_gate.wgsl`，裁剪专属声明（结构体 / binding /
// workgroup 变量）在 `common/note_cull_common.wgsl`；编译期由
// `crate::shader::CULL_SHADER_WGSL` 通过 `concat!` 依次拼在本文件之前，
// 单独解析本文件会因缺少声明而失败。
// 几何段与三段 Phase 逐字保留，不得改动表达式 / 常量 / barrier / atomic 顺序。

@compute @workgroup_size(256)
fn main(
    @builtin(workgroup_id) workgroup_id: vec3<u32>,
    @builtin(local_invocation_id) local_id: vec3<u32>,
) {
    // 本 workgroup 在区间 dispatch 中的线性编号 → 区间内实例下标（chunk 局部）。
    // workgroup 数 > 65535 时 dispatch y 分行，x 宽度由 `dispatch_cols` 提供。
    let wg_linear = workgroup_id.x + workgroup_id.y * cull_range.dispatch_cols;
    let within = local_id.x + wg_linear * 256u;
    let local_index = cull_range.start + within;
    let index = cull_info.chunk_start + local_index;
    let in_range = within < cull_range.len
                && local_index < cull_info.chunk_count
                && index < cull_info.instance_count;

    // 可见性判定（不提前 return，所有线程必须到达 barrier）
    var is_visible = false;
    if (in_range) {
        // source buffer 已按 chunk 切片绑定，用 local_index 读取
        let instance = all_instances[local_index];

        let tick = instance.start_length.x;
        let length = instance.start_length.y;
        // key 从 key_color 低 8 位解码（与 wasabi/note.wgsl 一致）
        let key = f32(instance.key_color & 0xFFu);

        if (length > 0.0 && track_visible(instance.border_width)) {
            let screen_min_x = tick * camera.zoom.x - camera.scroll.x
                               + camera.keyboard_width + camera.canvas_offset.x;

            if (screen_min_x <= camera.viewport_size.x) {
                let screen_max_x = screen_min_x + length * camera.zoom.x;

                if (screen_max_x >= 0.0) {
                    // 用户硬约束：删除 LOD 剔除（screen_width >= 1.0）——
                    // 1像素以下音符仍需绘制，避免视觉缺失。
                    let screen_min_y = (camera.max_key_index - key) * camera.zoom.y
                                       - camera.scroll.y
                                       + camera.ruler_height + camera.canvas_offset.y;
                    let screen_max_y = screen_min_y + camera.zoom.y;

                    if (screen_max_y >= 0.0 && screen_min_y <= camera.viewport_size.y) {
                        is_visible = true;
                    }
                }
            }
        }
    }

    // Phase 1：workgroup 内本地计数（local atomic，无全局竞争）
    if (is_visible) {
        let slot = atomicAdd(&wg_count, 1u);
        // 输出 local_index（chunk 内源索引），render pass 绑定同 chunk 的 source 切片
        wg_indices[slot] = local_index;
    }
    workgroupBarrier();

    // Phase 2：线程 0 做 1 次全局 atomicAdd，代表整个 workgroup
    if (local_id.x == 0u) {
        let n = atomicLoad(&wg_count);
        wg_total = n;
        wg_global_base = atomicAdd(&indirect_args.instance_count, n);
    }
    workgroupBarrier();

    // Phase 3：写入可见实例索引（render pass 用索引从 all_instances 读取原数据）
    if (local_id.x < wg_total) {
        let src_idx = wg_indices[local_id.x];
        let dst = wg_global_base + local_id.x;
        if (dst < arrayLength(&visible_instances)) {
            visible_instances[dst] = src_idx;
        }
    }
}
