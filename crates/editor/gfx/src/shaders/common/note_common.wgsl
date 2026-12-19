// 横向 / 纵向音符着色器的共享入口：角点、NDC、稳定深度、取色与描边。
//
// 本文件不单独编译：`crate::shader::NOTE_SHADER_WGSL` 与
// `NOTE_SHADER_VERTICAL_WGSL` 把它拼在 `common/note_contract.wgsl` 之后、
// 各自变体几何（`note.wgsl` / `note_vertical.wgsl` 的 `note_quad`）之前。
//
// 分工：方向无关的部分在这里，方向相关的投影（tick/key → 屏幕像素）只写在
// 变体文件里。`note_quad` 由变体定义、本文件的入口调用；WGSL 模块级声明
// 与顺序无关，故前置拼装不构成前向引用问题。
//
// 入口：`vs_main`（cull + 可见索引）/ `vs_direct`（VS 内自判可见，
// 预览层 z-order 修复）/ `fs_main`（纯色 + 2px 描边）。

const PREVIEW_ALPHA: f32 = 0.7;

/// 边框颜色加深因子（同色系深色：color * 0.4，比 wasabi 0.2 略亮，视觉更协调）
const BORDER_DARKEN_FACTOR: f32 = 0.4;

@group(0) @binding(0)
var<uniform> camera: CameraUniform;

// 全部音符实例数据（只读 storage，与 cull 阶段读取同一份数据）
@group(0) @binding(2)
var<storage, read> all_instances: array<NoteInstance>;

@group(0) @binding(3)
var<uniform> chunk_info: ChunkInfo;

struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) color: vec4<f32>,
    @location(1) uv: vec2<f32>,           // [0,1]² UV，用于边距判定
    @location(2) screen_size: vec2<f32>,  // 屏幕像素宽高（用于 UV 边距反算）
    @location(3) @interpolate(flat) border_width: u32,       // 透传到 FS
};

/// 变体提供的投影结果：矩形左上角（屏幕像素）与尺寸。
struct NoteQuad {
    screen_min: vec2<f32>,
    screen_size: vec2<f32>,
}

/// 稳定深度（与绘制顺序无关，语义见 `note_contract.wgsl`）：
/// 预览音符（哨兵）→ 0.0，恒覆盖主音轨；track==0（预览副本 / i2m 主轨）→
/// 主音轨区；其余（导出路径的洋葱皮编码）→ 洋葱皮区。
fn note_depth(border_width: u32, global_index: u32) -> f32 {
    if (border_width == PREVIEW_BORDER_SENTINEL) {
        return 0.0;
    }
    let track = border_width >> 16u;
    let region_bits = select(ONION_DEPTH_REGION_BITS, MAIN_DEPTH_REGION_BITS, track == 0u);
    return region_depth(region_bits, global_index);
}

@vertex
fn vs_main(
    @builtin(vertex_index) vertex_index: u32,
    @location(0) visible_index: u32,
) -> VertexOutput {
    let instance = all_instances[visible_index];
    let local_offset = corner_offset(vertex_index);
    let quad = note_quad(instance);

    // 全局索引 = chunk_start + 本地可见索引 → 跨 chunk 不重置、跨帧稳定。
    let depth = note_depth(instance.border_width, chunk_info.chunk_start + visible_index);
    let screen_pos = quad.screen_min + local_offset * quad.screen_size;

    var output: VertexOutput;
    output.position = vec4<f32>(screen_to_ndc(screen_pos), depth, 1.0);
    output.color = unpack_key_color(instance.key_color);
    output.uv = local_offset;
    output.screen_size = quad.screen_size;
    output.border_width = instance.border_width;

    return output;
}

// ── VS 直绘入口（预览层 z-order 修复，2026-10）─────────────────────────────
//
// 根因：预览层（`renderers.note`）此前只有 cull 路径——可见实例槽位由
// `cull.wgsl` 线程 0 抢占式 `atomicAdd` 分配，**输出顺序由 GPU 调度决定、
// 逐帧随机**；而预览实例深度恒为 0.0（`note_depth` 的哨兵分支），两个矩形
// 重叠时「后画者胜」的赢家就随 cull 顺序逐帧翻转 → 重叠区闪烁。触发条件真实
// 存在：多笔画 / 多音轨（`brush_track_for_level` 按粗细层映射音轨）在同一格上
// 产出颜色不同的多个预览矩形（见 `brush/cells.rs::brush_preview_runs_in_window`）。
// 本入口把可见性判定搬进 VS，实例序 = **提交序**（`instance_index` 升序），
// 于是重叠区恒为「后来者居上」：后提交者后到，深度同为 0.0 时 LessEqual 通过 →
// 覆盖先到者，且**跨帧稳定**；同时不再需要 compute cull pass（预览实例已由视口
// 窗口界定，见 §18）。
//
// 与 vs_main 的差异（深度/取色语义必须逐字一致，否则两条路径画面不一致）：
//   1) 实例索引来自 `@builtin(instance_index)`（不读可见索引顶点缓冲）；
//   2) 视口相交判定在本入口完成（谓词与 `cull.wgsl` 逐字一致），不可见/长度 ≤ 0
//      一律退化为视口外零面积点（净效果：不产生任何片元）。
@vertex
fn vs_direct(
    @builtin(vertex_index) vertex_index: u32,
    @builtin(instance_index) instance_index: u32,
) -> VertexOutput {
    let instance = all_instances[instance_index];
    let local_offset = corner_offset(vertex_index);
    let quad = note_quad(instance);

    // 可见性：与 cull.wgsl 逐字同口径（长度 > 0 且与视口矩形相交）
    let in_view = instance.start_length.y > 0.0
        && quad.screen_min.x <= camera.viewport_size.x
        && (quad.screen_min.x + quad.screen_size.x) >= 0.0
        && (quad.screen_min.y + quad.screen_size.y) >= 0.0
        && quad.screen_min.y <= camera.viewport_size.y;

    let screen_pos = quad.screen_min + local_offset * quad.screen_size;

    // `instance_index` 与 cull 路径写入可见缓冲的 `local_index` 是同一个值
    // （chunk 内源索引）⇒ 两条路径深度逐位一致。
    let depth = note_depth(instance.border_width, chunk_info.chunk_start + instance_index);

    var output: VertexOutput;
    if (in_view) {
        output.position = vec4<f32>(screen_to_ndc(screen_pos), depth, 1.0);
    } else {
        // 视口外 / 非法长度：4 顶点退化到视口外同一点 → 零面积 → 无片元
        output.position = vec4<f32>(2.0, 2.0, 0.0, 1.0);
    }
    output.color = unpack_key_color(instance.key_color);
    output.uv = local_offset;
    output.screen_size = quad.screen_size;
    output.border_width = instance.border_width;

    return output;
}

@fragment
fn fs_main(input: VertexOutput) -> @location(0) vec4<f32> {
    // 预览音符：border_width 哨兵值检测，70% alpha，不画边框
    if (input.border_width == PREVIEW_BORDER_SENTINEL) {
        return vec4<f32>(input.color.rgb, input.color.a * PREVIEW_ALPHA);
    }

    // 纯色填充（用户要求：去掉 cos 渐变和 gamma 平方）
    var color = input.color.rgb;

    // 2 像素同色加深描边（UV 边距判定算法）
    let half_width_pixels = input.screen_size.x * 0.5;
    let half_height_pixels = input.screen_size.y * 0.5;

    var is_border = false;
    if (half_width_pixels > 0.0 && half_height_pixels > 0.0) {
        // 边框宽 = 低 8 位（bits 8..15 为力度位，高 16 位被深度编码占用）
        let border_px = f32(input.border_width & 0xFFu);
        let horiz_margin = 1.0 / half_width_pixels * border_px;
        let vert_margin = 1.0 / half_height_pixels * border_px;
        is_border = input.uv.x < horiz_margin
                 || input.uv.x > 1.0 - horiz_margin
                 || input.uv.y < vert_margin
                 || input.uv.y > 1.0 - vert_margin;
    }

    if (is_border) {
        // 边框色 = 原色 × 0.4（同色系加深，比 wasabi 0.2 略亮）
        color = color * BORDER_DARKEN_FACTOR;
    }

    return vec4<f32>(color, input.color.a);
}
