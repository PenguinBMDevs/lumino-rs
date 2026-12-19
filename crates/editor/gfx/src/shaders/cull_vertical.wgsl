// 纵向卷帘音符裁剪 compute 着色器 — 变体入口。
//
// 本文件只保留 `main`：数据布局与深度/取色契约在 `common/note_contract.wgsl`，
// 轨道闸门在 `common/view_state_gate.wgsl`，裁剪专属声明在
// `common/note_cull_common.wgsl`；编译期由 `crate::shader::CULL_SHADER_VERTICAL_WGSL`
// 通过 `concat!` 依次拼在本文件之前；单独解析本文件会因缺少声明而失败。
// 复用横向的 NoteInstance 布局与 workgroup 批量原子，仅裁剪几何转置：
//   横向：screen_x = tick*zoom_x + kb, screen_y = (max_key - key)*zoom_y + ruler
//   纵向：screen_x = key*zoom_y, screen_y = grid_bottom - (tick+len)*zoom + scroll
// 键盘在底部，故 X 不叠加 keyboard_width；Y 仍由 grid_bottom 翻转。
// 三段 Phase 与横向逐字一致，不得改动表达式 / 常量 / barrier / atomic 顺序。

@compute @workgroup_size(256)
fn main(
    @builtin(workgroup_id) workgroup_id: vec3<u32>,
    @builtin(local_invocation_id) local_id: vec3<u32>,
) {
    // 区间 dispatch：线性 workgroup → chunk 内实例下标（与横向逐字同式）。
    let wg_linear = workgroup_id.x + workgroup_id.y * cull_range.dispatch_cols;
    let within = local_id.x + wg_linear * 256u;
    let local_index = cull_range.start + within;
    let index = cull_info.chunk_start + local_index;
    let in_range = within < cull_range.len
                && local_index < cull_info.chunk_count
                && index < cull_info.instance_count;

    var is_visible = false;
    if (in_range) {
        let instance = all_instances[local_index];
        let tick = instance.start_length.x;
        let length = instance.start_length.y;
        let key = f32(instance.key_color & 0xFFu);

        if (length > 0.0 && track_visible(instance.border_width)) {
            // 纵向头部对齐键盘顶部：X = key*zoom_y - scroll_y, Y = grid_bottom - (tick+len)*zoom + scroll
            let grid_bottom = camera.canvas_offset.y + camera.canvas_size.y - camera.keyboard_width;
            let screen_min_x = key * camera.zoom.y - camera.scroll.y + camera.canvas_offset.x;
            if (screen_min_x <= camera.viewport_size.x) {
                let screen_max_x = screen_min_x + camera.zoom.y;
                if (screen_max_x >= 0.0) {
                    let screen_top = grid_bottom - (tick + length) * camera.zoom.x + camera.scroll.x;
                    let screen_bottom = grid_bottom - tick * camera.zoom.x + camera.scroll.x;
                    if (screen_bottom >= 0.0 && screen_top <= camera.viewport_size.y) {
                        is_visible = true;
                    }
                }
            }
        }
    }

    if (is_visible) {
        let slot = atomicAdd(&wg_count, 1u);
        wg_indices[slot] = local_index;
    }
    workgroupBarrier();

    if (local_id.x == 0u) {
        let n = atomicLoad(&wg_count);
        wg_total = n;
        wg_global_base = atomicAdd(&indirect_args.instance_count, n);
    }
    workgroupBarrier();

    if (local_id.x < wg_total) {
        let src_idx = wg_indices[local_id.x];
        let dst = wg_global_base + local_id.x;
        if (dst < arrayLength(&visible_instances)) {
            visible_instances[dst] = src_idx;
        }
    }
}
