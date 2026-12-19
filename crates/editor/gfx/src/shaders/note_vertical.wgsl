// 纵向卷帘音符几何：tick → Y（向远离键盘方向递增）、key → X，键盘位于底部。
//
// 本文件只负责投影；角点顺序、NDC、稳定深度、取色、预览哨兵与描边在
// `common/note_common.wgsl`，数据布局与深度契约在 `common/note_contract.wgsl`。
// 编译期由 `crate::shader::NOTE_SHADER_VERTICAL_WGSL` 拼成完整模块，本文件不单独编译。
//
// 复用同一 NoteInstance 布局与 GPU 缓冲，仅绘制坐标转置：
//   纵向：x = key * zoom.y - scroll.y + offset.x
//         y = grid_bottom - (tick + length) * zoom.x + scroll.x
//         size = (zoom.y, length * zoom.x)
// 键盘在底部，故 X 不再叠加 keyboard_width；Y 头部对齐键盘顶部（grid_bottom）。
// 头部对齐（2026-10）：Y 以 grid_bottom 为基准向远离键盘方向递增。

fn note_quad(instance: NoteInstance) -> NoteQuad {
    let tick = instance.start_length.x;
    let length = instance.start_length.y;
    let key = f32(instance.key_color & 0xFFu);

    let grid_bottom = camera.canvas_offset.y + camera.canvas_size.y - camera.keyboard_width;
    let screen_x = key * camera.zoom.y - camera.scroll.y + camera.canvas_offset.x;
    let screen_y = grid_bottom - (tick + length) * camera.zoom.x + camera.scroll.x;
    let screen_size = vec2<f32>(camera.zoom.y, length * camera.zoom.x);

    return NoteQuad(vec2<f32>(screen_x, screen_y), screen_size);
}
