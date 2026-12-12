// 横向卷帘音符几何：tick → X、key → Y（键盘在左侧、标尺在顶部）。
//
// 本文件只负责投影；角点顺序、NDC、稳定深度、取色、预览哨兵与描边在
// `common/note_common.wgsl`，数据布局与深度契约在 `common/note_contract.wgsl`。
// 编译期由 `crate::shader::NOTE_SHADER_WGSL` 拼成完整模块，本文件不单独编译。
//
// 投影（与 `infinite_grid.wgsl` 的坐标口径对齐）：
//   x = tick * zoom.x - scroll.x + keyboard_width + canvas_offset.x
//   y = (max_key_index - key) * zoom.y - scroll.y + ruler_height + canvas_offset.y
//   size = (length * zoom.x, zoom.y)

fn note_quad(instance: NoteInstance) -> NoteQuad {
    let tick = instance.start_length.x;
    let length = instance.start_length.y;
    let key = f32(instance.key_color & 0xFFu);

    let screen_x = tick * camera.zoom.x - camera.scroll.x
                   + camera.keyboard_width + camera.canvas_offset.x;
    let screen_y = (camera.max_key_index - key) * camera.zoom.y
                   - camera.scroll.y + camera.ruler_height + camera.canvas_offset.y;
    let screen_size = vec2<f32>(length * camera.zoom.x, camera.zoom.y);

    return NoteQuad(vec2<f32>(screen_x, screen_y), screen_size);
}
