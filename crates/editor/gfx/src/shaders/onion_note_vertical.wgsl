// 纵向卷帘洋葱皮着色器 — 横向 `onion_note.wgsl` 的转置版。
//
// 共享声明与轨道裁决在 `common/onion_note_common.wgsl`，数据布局与深度契约在
// `common/note_contract.wgsl`；本文件只保留纵向投影、入口与片元。编译期由
// `crate::shader::ONION_NOTE_SHADER_VERTICAL_WGSL` 拼成完整模块。
//
// 复用同一 ViewState 语义（`resolve_track_note`：主轨蓝 / 静音裁剪 / 稳定深度），
// 仅坐标转置：
//   纵向：x = key*zoom.y - scroll.y + offset.x,
//         y = grid_bottom - (tick+len)*zoom.x + scroll.x,
//         size = (zoom.y, len*zoom.x)
// 键盘在底部，故 X 不叠加 keyboard_width；Y 头部对齐键盘顶部（grid_bottom）。
//
// 注意：本变体的描边仍是 **UV 边距判定**，横向已改为屏幕像素域（等号归填充）。
// CPU 洋葱皮后端下纵向入口被禁用，故未与横向一起改；这是一处记录在案的不一致。

struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) color: vec4<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) screen_size: vec2<f32>,
    @location(3) @interpolate(flat) border_width: u32,
};

/// 纵向投影（头部对齐键盘顶部）。与 `note_vertical.wgsl` 的 `note_quad` 同口径。
fn onion_quad(instance: NoteInstance) -> OnionQuad {
    let tick = instance.start_length.x;
    let length = instance.start_length.y;
    let key = f32(instance.key_color & 0xFFu);

    let grid_bottom = camera.canvas_offset.y + camera.canvas_size.y - camera.keyboard_width;
    let screen_x = key * camera.zoom.y - camera.scroll.y + camera.canvas_offset.x;
    let screen_y = grid_bottom - (tick + length) * camera.zoom.x + camera.scroll.x;
    let screen_size = vec2<f32>(camera.zoom.y, length * camera.zoom.x);

    return OnionQuad(vec2<f32>(screen_x, screen_y), screen_size);
}

@vertex
fn vs_main(
    @builtin(vertex_index) vertex_index: u32,
    @location(0) visible_index: u32,
) -> VertexOutput {
    let instance = all_instances[visible_index];
    let local_offset = corner_offset(vertex_index);
    let quad = onion_quad(instance);
    let note = resolve_track_note(instance);

    let screen_pos = quad.screen_min + local_offset * quad.screen_size;

    var output: VertexOutput;
    if (note.show) {
        output.position = vec4<f32>(screen_to_ndc(screen_pos), note.depth, 1.0);
    } else {
        // 洋葱皮关闭 / 静音轨：4 个顶点重合到视口外的同一点 → 零面积 →
        // 不产生任何片元。不再依赖 NDC z=2.0 的「超出深度范围被裁剪」——那要求
        // depth attachment 参与；退化几何与 depth attachment 是否存在无关（导出路径无 depth）。
        output.position = vec4<f32>(2.0, 2.0, 0.0, 1.0);
    }
    output.color = note.color;
    output.uv = local_offset;
    output.screen_size = quad.screen_size;
    output.border_width = instance.border_width;

    return output;
}

/// VS 直绘入口（纵向 PFA 有序绘制）：与横向 `onion_note.wgsl::vs_direct` 同义，
/// 仅投影转置；`instance_index` 由渲染线程按源索引起点/数量传入，保证同起点
/// 音符按源序后画者覆盖（PFA 轨/事件序决胜）。
@vertex
fn vs_direct(
    @builtin(vertex_index) vertex_index: u32,
    @builtin(instance_index) instance_index: u32,
) -> VertexOutput {
    let instance = all_instances[instance_index];
    let local_offset = corner_offset(vertex_index);
    let quad = onion_quad(instance);
    let note = resolve_track_note(instance);

    let in_view = onion_quad_visible(instance, quad);

    let screen_pos = quad.screen_min + local_offset * quad.screen_size;

    var output: VertexOutput;
    if (note.show && in_view) {
        output.position = vec4<f32>(screen_to_ndc(screen_pos), note.depth, 1.0);
    } else {
        output.position = vec4<f32>(2.0, 2.0, 0.0, 1.0);
    }
    output.color = note.color;
    output.uv = local_offset;
    output.screen_size = quad.screen_size;
    output.border_width = instance.border_width;

    return output;
}

@fragment
fn fs_main(input: VertexOutput) -> @location(0) vec4<f32> {
    var color = input.color.rgb;

    let half_width_pixels = input.screen_size.x * 0.5;
    let half_height_pixels = input.screen_size.y * 0.5;

    var is_border = false;
    if (half_width_pixels > 0.0 && half_height_pixels > 0.0) {
        let border_px = f32(input.border_width & 0xFFu);
        let horiz_margin = 1.0 / half_width_pixels * border_px;
        let vert_margin = 1.0 / half_height_pixels * border_px;
        is_border = input.uv.x < horiz_margin
                 || input.uv.x > 1.0 - horiz_margin
                 || input.uv.y < vert_margin
                 || input.uv.y > 1.0 - vert_margin;
    }

    if (is_border) {
        color = color * BORDER_DARKEN_FACTOR;
    }

    return vec4<f32>(color, 1.0);
}
