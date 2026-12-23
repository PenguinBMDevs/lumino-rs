// 横向 / 纵向洋葱皮着色器的共享声明与轨道判定。
//
// 本文件不单独编译：`crate::shader::ONION_NOTE_SHADER_WGSL` 与
// `ONION_NOTE_SHADER_VERTICAL_WGSL` 把它拼在 `common/note_contract.wgsl` 之后、
// 各自变体（`onion_note.wgsl` / `onion_note_vertical.wgsl`）之前。
//
// 数据模型：GPU buffer 持**所有轨全部音符**（`border_width` 高 16 位 =
// track_idx+1）；「谁是主音轨 / 洋葱皮是否显示」由 `ViewState` 低频更新
// （切轨/工具栏开关零重传）。主音轨染主轨蓝 + 主音轨区深度；静音且非主音轨 /
// 洋葱皮开关关闭时的非主音轨 → 视口外退化几何（不产生片元）；其余用实例色 +
// 洋葱皮区深度。与 `note.wgsl` 的差异：无预览哨兵分支（预览走独立渲染器）。
//
// 方向相关的投影（tick/key → 屏幕像素）与入口/片元按变体分开：
// 横向 `onion_note.wgsl` 是屏幕像素域描边（与 CPU `lumino-cpu-onion` 逐像素
// 同义），纵向仍是 UV 边距判定（CPU 后端下纵向入口禁用，见同目录 README.md）。

/// 主音轨固定蓝色（与 UI 层 `MAIN_TRACK_NOTE_COLOR` 一致）
const MAIN_TRACK_COLOR: vec3<f32> = vec3<f32>(0.2, 0.55, 1.0);

/// 边框颜色加深因子（同色系深色：color * 0.4，与主音轨 note 保持一致）
const BORDER_DARKEN_FACTOR: f32 = 0.4;

@group(0) @binding(0)
var<uniform> camera: CameraUniform;

@group(0) @binding(1)
var<uniform> view_state: ViewState;

// 全部音符实例数据（只读 storage）
@group(0) @binding(2)
var<storage, read> all_instances: array<NoteInstance>;

@group(0) @binding(3)
var<uniform> chunk_info: ChunkInfo;

/// 变体提供的投影结果：矩形左上角（屏幕像素）与尺寸。
struct OnionQuad {
    screen_min: vec2<f32>,
    screen_size: vec2<f32>,
}

/// 洋葱皮 quad 视口相交判定（与 `cull*.wgsl` 逐字同口径：长度 > 0 且包围盒
/// 与视口矩形相交）；三个直绘/点入口共用，避免各变体复制的谓词漂移。
fn onion_quad_visible(instance: NoteInstance, quad: OnionQuad) -> bool {
    return instance.start_length.y > 0.0
        && quad.screen_min.x <= camera.viewport_size.x
        && (quad.screen_min.x + quad.screen_size.x) >= 0.0
        && (quad.screen_min.y + quad.screen_size.y) >= 0.0
        && quad.screen_min.y <= camera.viewport_size.y;
}

/// 一条实例的轨道裁决：是否绘制、稳定深度、最终颜色。
struct TrackNote {
    color: vec4<f32>,
    depth: f32,
    show: bool,
}

/// 轨道闸门 + PFA 深度 + 主轨染色 + 力度明度的唯一实源（三个 quad/点入口共用）。
///
/// - `is_main`：track 编码 == 当前音轨编码（track_idx+1）；
/// - 非主音轨在「洋葱皮开关关闭」或「该轨静音」时 `show = false`
///   （调用方退化为视口外零面积几何，数据仍常驻显存）；
/// - 深度：主音轨 → 主音轨区（最前，覆盖全部洋葱皮，保持当前轨优先），其余 →
///   洋葱皮区；区内均为 PFA 反向深度（start_tick 越大越靠前，同起点同深度由
///   有序源索引绘制决胜）；
/// - 颜色：主音轨用主轨蓝、其余用实例固化调色板色，再按 `border_width` 中的力度
///   应用明度缩放（`camera.velocity_color_enabled` 开关；公式见 `velocity_color.wgsl`）。
fn resolve_track_note(instance: NoteInstance) -> TrackNote {
    let track_enc = instance.border_width >> 16u;
    let is_main = track_enc == view_state.current_track;
    let is_muted = is_muted_track(track_enc);
    let show = is_main || (onion_enabled(track_enc) && !is_muted);

    let region_bits = select(ONION_DEPTH_REGION_BITS, MAIN_DEPTH_REGION_BITS, is_main);
    let depth = pfa_region_depth(region_bits, instance.start_length.x);

    var base_rgb = unpack_key_color(instance.key_color).rgb;
    if (is_main) {
        base_rgb = MAIN_TRACK_COLOR;
    }
    let rgb = apply_velocity_brightness(
        base_rgb,
        instance.border_width,
        camera.velocity_color_enabled,
    );
    return TrackNote(vec4<f32>(rgb, 1.0), depth, show);
}
