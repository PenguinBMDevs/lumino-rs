// 横向洋葱皮音符着色器（洋葱皮 + 主音轨一体）。
//
// 共享声明与轨道裁决在 `common/onion_note_common.wgsl`，数据布局与深度契约在
// `common/note_contract.wgsl`；本文件只保留横向投影、入口与片元。编译期由
// `crate::shader::ONION_NOTE_SHADER_WGSL` 拼成完整模块，本文件不单独编译。
//
// 入口：`vs_main`（cull + 可见索引）/ `vs_direct`（VS 内自判可见，无 cull）/
// `vs_point`（点图元）。完整背景、深度推导、PREF-004/005 取舍见同目录 `README.md`。
//
// ── 边框判定：屏幕像素空间（BORDER_PIXEL_SPACE）──────────────────────────────
// 不用 UV 边距：等号归属落在重心插值末位噪声上（同类实例结论相反）；固定 UV epsilon
// 又会随宽度放大（1e-4 × 1e6px = 100px，吃掉整条边框）。故用 flat `rect_min` +
// `@builtin(position).xy` 做纯像素域判定：`local = position.xy - rect_min`、
// `side_px = 2 * border_px`，等号归**填充**（与 CPU `notes.rs::{fill_start, fill_end}`
// 同义），与音符宽度无关。完整证据见同目录 README.md。

struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) color: vec4<f32>,
    // 音符矩形左上角（屏幕像素）。**flat**：逐实例常量，不参与插值。
    @location(1) @interpolate(flat) rect_min: vec2<f32>,
    // 音符矩形尺寸（屏幕像素宽高）。**flat**：同上。
    @location(2) @interpolate(flat) screen_size: vec2<f32>,
    @location(3) @interpolate(flat) border_width: u32,  // 透传到 FS（低 16 位边框宽，高 16 位轨道编码）
};

/// 横向投影：x = tick*zoom.x - scroll.x + keyboard_width + offset.x，
/// y = (max_key - key)*zoom.y - scroll.y + ruler + offset.y，size = (len*zoom.x, zoom.y)。
fn onion_quad(instance: NoteInstance) -> OnionQuad {
    let tick = instance.start_length.x;
    let length = instance.start_length.y;
    let key = f32(instance.key_color & 0xFFu);

    let screen_x = tick * camera.zoom.x - camera.scroll.x
                   + camera.keyboard_width + camera.canvas_offset.x;
    let screen_y = (camera.max_key_index - key) * camera.zoom.y
                   - camera.scroll.y + camera.ruler_height + camera.canvas_offset.y;
    let screen_size = vec2<f32>(length * camera.zoom.x, camera.zoom.y);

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
    let note = resolve_track_note(instance, visible_index);

    let screen_pos = quad.screen_min + local_offset * quad.screen_size;

    var output: VertexOutput;
    if (note.show) {
        output.position = vec4<f32>(screen_to_ndc(screen_pos), note.depth, 1.0);
    } else {
        // 静音轨 / 洋葱皮开关关闭的非主音轨：4 个顶点重合到视口外的同一点 → 零面积 →
        // 不产生任何片元。不再依赖 NDC z=2.0 的「超出深度范围被裁剪」——那要求
        // depth attachment 参与；退化几何与 depth attachment 是否存在无关（导出路径无 depth）。
        output.position = vec4<f32>(2.0, 2.0, 0.0, 1.0);
    }
    output.color = note.color;
    output.rect_min = quad.screen_min;
    output.screen_size = quad.screen_size;
    output.border_width = instance.border_width;

    return output;
}

@fragment
fn fs_main(input: VertexOutput) -> @location(0) vec4<f32> {
    // 纯色填充（不透明，洋葱皮 alpha=1.0 与主音轨一致）
    var color = input.color.rgb;

    // 2 像素同色加深描边：**屏幕像素空间**判定（详见 BORDER_PIXEL_SPACE 说明块）
    let border_px = f32(input.border_width & 0xFFFFu);
    let side_px = border_px * 2.0;
    let local = input.position.xy - input.rect_min;
    var is_border = false;
    if (input.screen_size.x > 0.0 && input.screen_size.y > 0.0) {
        // 左/上：`local == side_px`（片元中心正好压在第一列填充上）算**填充**；
        // 右/下：`local == size - side_px` 同样算**填充**。
        // 与 CPU `lumino-cpu-onion::notes::{fill_start, fill_end}` 的「等号归填充」
        // 逐像素同义，且不经过任何重心插值 ⇒ 半像素几何下也不存在归属噪声。
        is_border = local.x < side_px
                 || local.x > input.screen_size.x - side_px
                 || local.y < side_px
                 || local.y > input.screen_size.y - side_px;
    }

    if (is_border) {
        // 边框色 = 原色 × 0.4（同色系加深，与主音轨一致）
        color = color * BORDER_DARKEN_FACTOR;
    }

    return vec4<f32>(color, 1.0);
}

// ── 亚像素档位：点图元直绘入口（PREF-004 P1）────────────────────────────────
// 缩小全景时瓶颈是图元装配 + 小三角形光栅化（每个 quad 仅零点几像素宽仍付 4 顶点/2
// 三角形）；点图元降为「1 顶点 1 点」并省掉整趟 cull pass。
// 与 vs_main 的差异（其余语义必须逐字一致）：
//   1) 顶点输入 `@builtin(instance_index)` 直索引源缓冲，无顶点缓冲；
//   2) 落点取音符长度/键高中点；
//   3) 视口相交 / 静音 / 长度 ≤ 0 在本入口判定，不可见者输出视口外点；
//   4) 深度公式不变（`chunk_start + instance_index`）⇒ 与 quad 路径逐位一致；
//   5) 片元不画描边（亚像素下每侧 2px 描边会吃掉整个矩形）。详见 README.md。

@vertex
fn vs_point(@builtin(instance_index) instance_index: u32) -> VertexOutput {
    let instance = all_instances[instance_index];
    let quad = onion_quad(instance);
    let note = resolve_track_note(instance, instance_index);

    // 可见性判定：与 cull.wgsl 逐字同口径（长度 > 0 且与视口矩形相交）
    let in_view = instance.start_length.y > 0.0
        && quad.screen_min.x <= camera.viewport_size.x
        && (quad.screen_min.x + quad.screen_size.x) >= 0.0
        && (quad.screen_min.y + quad.screen_size.y) >= 0.0
        && quad.screen_min.y <= camera.viewport_size.y;

    var output: VertexOutput;
    if (note.show && in_view) {
        let center = quad.screen_min + quad.screen_size * 0.5;
        output.position = vec4<f32>(screen_to_ndc(center), note.depth, 1.0);
    } else {
        // 视口外点 → 被裁剪，不产生片元（与 vs_main 的退化几何同思路）
        output.position = vec4<f32>(2.0, 2.0, 0.0, 1.0);
    }
    output.color = note.color;
    // 点路径不画描边（`fs_point`），但仍需填满 flat varying 供同一 `VertexOutput` 复用。
    output.rect_min = quad.screen_min;
    output.screen_size = quad.screen_size;
    output.border_width = instance.border_width;

    return output;
}

/// 点图元片元：纯色覆盖（不画描边，理由见 vs_point 注释第 5 条）
@fragment
fn fs_point(input: VertexOutput) -> @location(0) vec4<f32> {
    return vec4<f32>(input.color.rgb, 1.0);
}

// ── VS cull 直绘入口（PREF-005）────────────────────────────────────────────
// cull 的可见索引按抢占式 atomicAdd 输出，重叠片元按随机序到达；本入口把可见性判定
// 搬进 VS：`instance_index` 即源索引升序 = 近→远序 ⇒ early-Z 直接早拒，且整趟
// compute cull pass 可省（1440p 实测省掉 1.60ms/帧的全量读 + 可见索引写）。
// 与 vs_main 的差异（其余语义必须逐字一致）：
//   1) 顶点输入 `@builtin(instance_index)`（无顶点缓冲）；
//   2) 视口相交 / 静音 / 长度 ≤ 0 在本入口判定，不可见者退化为视口外零面积点。
// **硬约束**：不得在此引入 LOD 剔除（"1px 以下音符仍绘制"，见 cull.wgsl 注释）。

@vertex
fn vs_direct(
    @builtin(vertex_index) vertex_index: u32,
    @builtin(instance_index) instance_index: u32,
) -> VertexOutput {
    let instance = all_instances[instance_index];
    let local_offset = corner_offset(vertex_index);
    let quad = onion_quad(instance);
    let note = resolve_track_note(instance, instance_index);

    // 可见性：与 cull.wgsl 逐字同口径（长度 > 0 且与视口矩形相交）
    let in_view = instance.start_length.y > 0.0
        && quad.screen_min.x <= camera.viewport_size.x
        && (quad.screen_min.x + quad.screen_size.x) >= 0.0
        && (quad.screen_min.y + quad.screen_size.y) >= 0.0
        && quad.screen_min.y <= camera.viewport_size.y;

    let screen_pos = quad.screen_min + local_offset * quad.screen_size;

    var output: VertexOutput;
    if (note.show && in_view) {
        output.position = vec4<f32>(screen_to_ndc(screen_pos), note.depth, 1.0);
    } else {
        // 洋葱皮关闭 / 静音 / 视口外 / 非法长度：4 个顶点退化到视口外同一点 →
        // 零面积 → 无片元。与静音轨分支同技巧，且与 depth attachment 是否存在无关。
        output.position = vec4<f32>(2.0, 2.0, 0.0, 1.0);
    }
    output.color = note.color;
    output.rect_min = quad.screen_min;
    output.screen_size = quad.screen_size;
    output.border_width = instance.border_width;

    return output;
}
