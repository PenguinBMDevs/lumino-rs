//! 钢琴瀑布流 WGSL 着色器常量（键盘底条 / 下落音符 / 活跃键颜色 / 剔除流水线）
//!
//! 音符显示顺序与活跃键颜色优先级对齐 PFA（Piano From Above）：
//! - 音符画家序：白键层先画、黑键层后画；同层按 `(start_tick, 轨下标)` 升序
//!   （后起音符覆盖先起音符，同起点更高轨下标覆盖低轨）；
//! - 活跃键颜色：同键命中 `(start_tick, 轨下标)` 最大的正在发声音符。

mod compute;
pub(super) use compute::{COUNT_SHADER, FILL_SHADER, KEYCOLOR_SHADER, PREFIX_SHADER};

/// 键盘底条着色器（单位四边形 + 实例矩形 + 活跃键颜色混合）
///
/// 活跃键颜色 `key_colors[key]` 复用卷帘瀑布流（`gfx::waterfall.wgsl`）的编码：
/// `0xRRGGBBAA`（0 表示无高亮），混合算法 `blend_key_color` 逐字移植自同一文件，
/// 保证面板键盘与主卷帘键盘高亮观感完全一致。
pub(super) const KEYBOARD_SHADER: &str = r#"
struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) color: vec4<f32>,
};

// 活跃键颜色（复用卷帘瀑布流的 0xRRGGBBAA 打包：与 gfx waterfall.wgsl 一致）
@group(0) @binding(0) var<storage, read> key_colors: array<u32>;

// 解包 0xRRGGBBAA（R 在高字节，A 在低字节），与 gfx waterfall.wgsl 的 unpack_color 一致
fn unpack_kc(packed: u32) -> vec4<u32> {
    let r = (packed >> 24u) & 0xFFu;
    let g = (packed >> 16u) & 0xFFu;
    let b = (packed >> 8u) & 0xFFu;
    let a = packed & 0xFFu;
    return vec4<u32>(r, g, b, a);
}

// 复用卷帘瀑布流的 blend_key_color：base 为底色键色，overlay 为活跃色，alpha 控制混合强度
fn blend_key_color(base: vec4<u32>, overlay: vec4<u32>, alpha: u32) -> vec4<u32> {
    if (overlay.a == 0u || alpha == 0u) {
        return base;
    }
    let a = alpha;
    let r = (base.x * (255u - a) + overlay.x * a) / 255u;
    let g = (base.y * (255u - a) + overlay.y * a) / 255u;
    let b = (base.z * (255u - a) + overlay.z * a) / 255u;
    return vec4<u32>(r, g, b, 255u);
}

@vertex
fn vs(
    @location(0) pos: vec2<f32>,
    @location(1) rect: vec4<f32>,
    @location(2) color: vec4<f32>,
    @location(3) key: u32,
) -> VsOut {
    var o: VsOut;
    o.pos = vec4<f32>(rect.xy + pos * rect.zw, 0.0, 1.0);

    var out_color = color;
    let ki = min(key, 255u);
    let ac = key_colors[ki];
    if (ac != 0u) {
        let overlay = unpack_kc(ac);
        let base8 = vec4<u32>(
            u32(clamp(color.r, 0.0, 1.0) * 255.0),
            u32(clamp(color.g, 0.0, 1.0) * 255.0),
            u32(clamp(color.b, 0.0, 1.0) * 255.0),
            255u,
        );
        let blended = blend_key_color(base8, overlay, overlay.a);
        out_color = vec4<f32>(f32(blended.x), f32(blended.y), f32(blended.z), 255.0) / 255.0;
    }
    o.color = out_color;
    return o;
}

@fragment
fn fs(@location(0) color: vec4<f32>) -> @location(0) vec4<f32> {
    return color;
}
"#;

/// 下落式音符着色器（复用渲染线程活体 GPU 实例缓冲，只读 storage + 可见索引）
///
/// 与 PFA（Piano From Above）一致的取色与显示顺序：
/// - 取色：调色板色（`unpack_key_color`）+ 主音轨蓝覆盖（`border_width >> 16 == current_track`）；
/// - 键层：调用方分两趟渲染，`u.layer` 为 0 只画白键音符、为 1 只画黑键音符
///   （黑键层后画，覆盖相邻白键列时黑键胜出）；非本层音符折叠到裁剪空间外；
/// - 同层顺序：深度 = `start_tick / 2^33`（正规格数且起点越大越靠前）；同起点深度
///   相等时由可见索引顺序保证更高轨下标后画（`LessEqual` 覆盖）。
///
/// 纵向映射：把卷帘的 x 轴旋转 90° 到面板 y 轴——底部键盘线 = 当前时间（min_tick），
/// 后续 tick 自顶部流入、向下落到键盘（瀑布流）。
/// 实例索引经 compute 剔除后由 `visible_indices` 间接给出，仅绘制可见音符。
pub(super) const NOTE_SHADER: &str = r#"
struct NoteInstance {
    start_length: vec2<f32>,   // x = start_tick, y = length_tick
    key_color: u32,            // 低 8 位 = key，高 24 位 = RGB（无 alpha）
    border_width: u32,         // 高 16 位 = track_idx+1（主音轨判定）
};

struct NoteUniforms {
    resolution: vec2<f32>,     // 面板内容宽、全高
    zoom_x: f32,               // 每 tick 像素数（与卷帘 X 缩放一致）
    scroll_x: f32,             // 卷帘水平滚动（像素）
    current_track: u32,        // 主音轨编码 = current_track_idx + 1
    key_count: u32,
    keyboard_y: f32,           // 键盘顶边 y（瀑布流落点线）
    layer: u32,                // 当前渲染层：0 = 白键层，1 = 黑键层
};

@group(0) @binding(0) var<storage, read> notes: array<NoteInstance>;
@group(0) @binding(1) var<uniform> u: NoteUniforms;
@group(0) @binding(2) var<storage, read> visible_indices: array<u32>;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) color: vec4<f32>,
};

const MAIN_TRACK_COLOR: vec3<f32> = vec3<f32>(0.2, 0.55, 1.0);
// start_tick ∈ [0, u32::MAX] 映射到深度 [0, 0.5]：除以 2^33 只改指数不丢尾数，
// 深度数值单调，且恒小于清屏远平面 1.0。
const DEPTH_SCALE: f32 = 1.0 / 8589934592.0;

fn unpack_key_color(packed: u32) -> vec4<f32> {
    let rgb = packed >> 8u;
    let r = f32((rgb >> 16u) & 0xFFu) / 255.0;
    let g = f32((rgb >> 8u) & 0xFFu) / 255.0;
    let b = f32(rgb & 0xFFu) / 255.0;
    return vec4<f32>(r, g, b, 1.0);
}

fn is_black_key(k: i32) -> bool {
    let m = k % 12;
    return m == 1 || m == 3 || m == 6 || m == 8 || m == 10;
}

// 返回 [0, k) 范围内的白键数量（用于键位 x 定位）
//
// 阈值 {1,3,5,6,8,10} 为黑键音级：跨过一个黑键阈值，白键序号 +1。
// 注意：B（rem=11）是**白键**，绝不能计入阈值——曾误加 `rem >= 11` 分支，
// 导致每个八度的 B 调白键序号多算 1，瀑布流音符右移一个白键宽、错位到下一八度 C 列，
// 表现为“B 调音符不显示”。此处仅统计真正落在 [0, rem) 的白键，故不含 rem=11。
fn whites_before(k: i32) -> i32 {
    let oct = k / 12;
    let rem = k % 12;
    var wb: i32 = 0;
    if (rem >= 1) { wb = wb + 1; }
    if (rem >= 3) { wb = wb + 1; }
    if (rem >= 5) { wb = wb + 1; }
    if (rem >= 6) { wb = wb + 1; }
    if (rem >= 8) { wb = wb + 1; }
    if (rem >= 10) { wb = wb + 1; }
    return oct * 7 + wb;
}

@vertex
fn vs(@builtin(vertex_index) vid: u32, @builtin(instance_index) iid: u32) -> VsOut {
    var out: VsOut;
    let real = visible_indices[iid];
    let inst = notes[real];
    let k = i32(inst.key_color & 0xFFu);
    let note_layer = select(0u, 1u, is_black_key(k));
    if (note_layer != u.layer) {
        // 非本层音符：折叠为裁剪空间外同一点，零面积三角形不产生片元。
        out.pos = vec4<f32>(2.0, 2.0, 2.0, 1.0);
        out.color = vec4<f32>(0.0, 0.0, 0.0, 0.0);
        return out;
    }

    var corners = array<vec2<f32>, 6>(
        vec2<f32>(0.0, 0.0), vec2<f32>(1.0, 0.0), vec2<f32>(0.0, 1.0),
        vec2<f32>(0.0, 1.0), vec2<f32>(1.0, 0.0), vec2<f32>(1.0, 1.0),
    );
    let cpos = corners[vid];

    let white_count = whites_before(i32(u.key_count));
    let white_w = u.resolution.x / f32(white_count);
    let black_w = white_w * 0.58;
    let wi = whites_before(k);

    var x: f32;
    var w: f32;
    if (is_black_key(k)) {
        x = f32(wi) * white_w - black_w * 0.5;
        w = black_w;
    } else {
        x = f32(wi) * white_w;
        w = white_w;
    }

    // y 轴：底部键盘线 = min_tick，后续 tick 向上（panel 顶部流入）
    let start = inst.start_length.x;
    let len = inst.start_length.y;
    let y_top = u.keyboard_y - ((start + len) * u.zoom_x - u.scroll_x);
    let y_bot = u.keyboard_y - (start * u.zoom_x - u.scroll_x);
    let px_left = x;
    let px_right = x + w;
    let corner_x = select(px_left, px_right, cpos.x > 0.5);
    let corner_y = select(y_top, y_bot, cpos.y > 0.5);

    // 视口裁剪：完全在面板外则折叠为退化三角形（不栅格化）
    var clip = vec2<f32>(2.0, 2.0);
    if (!(y_bot < 0.0 || y_top > u.resolution.y || px_right < 0.0 || px_left > u.resolution.x)) {
        clip = vec2<f32>(
            corner_x / u.resolution.x * 2.0 - 1.0,
            1.0 - corner_y / u.resolution.y * 2.0,
        );
    }

    // PFA 同层画家序：起点越晚深度越靠前（数值越小）；同起点由绘制顺序裁决。
    let tick = max(start, 0.0);
    let depth = tick * DEPTH_SCALE;
    out.pos = vec4<f32>(clip, depth, 1.0);

    var color = unpack_key_color(inst.key_color);
    if ((inst.border_width >> 16u) == u.current_track) {
        color = vec4<f32>(MAIN_TRACK_COLOR, 1.0);
    }
    out.color = color;
    return out;
}

@fragment
fn fs(@location(0) color: vec4<f32>) -> @location(0) vec4<f32> {
    return color;
}
"#;

#[cfg(test)]
mod tests {
    use super::{
        COUNT_SHADER, FILL_SHADER, KEYBOARD_SHADER, KEYCOLOR_SHADER, NOTE_SHADER, PREFIX_SHADER,
    };

    fn validate(source: &str, label: &str) {
        let module = naga::front::wgsl::parse_str(source)
            .unwrap_or_else(|e| panic!("{label}.wgsl 解析失败: {e:?}"));
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::all(),
        )
        .validate(&module)
        .unwrap_or_else(|e| panic!("{label}.wgsl 校验失败: {e:?}"));
    }

    /// 瀑布流音符深度 = PFA 起点优先（除以 2^33 保序），并按 `u.layer` 分键层过滤。
    #[test]
    fn note_shader_uses_pfa_layer_and_tick_depth() {
        for needle in [
            "const DEPTH_SCALE: f32 = 1.0 / 8589934592.0;",
            "let note_layer = select(0u, 1u, is_black_key(k));",
            "if (note_layer != u.layer) {",
            "let tick = max(start, 0.0);",
            "let depth = tick * DEPTH_SCALE;",
            "out.pos = vec4<f32>(clip, depth, 1.0);",
        ] {
            assert!(
                NOTE_SHADER.contains(needle),
                "NOTE_SHADER 缺少 PFA 深度/键层片段：{needle}"
            );
        }
    }

    /// 键色优先级契约：COUNT 聚合同键最大起点，FILL 在并列起点取最大轨，KEYCOLOR 仅写胜者。
    #[test]
    fn key_color_pipeline_uses_pfa_priority() {
        for needle in [
            "atomicMax(&key_max_start[key], start_bits(inst.start_length.x));",
            "start_bits(inst.start_length.x) == key_max_start[key]",
            "atomicMax(&key_max_track[key], track);",
            "track != key_max_track[key]",
        ] {
            let found = COUNT_SHADER.contains(needle)
                || FILL_SHADER.contains(needle)
                || KEYCOLOR_SHADER.contains(needle);
            assert!(found, "键色 compute 流水线缺少 PFA 优先级片段：{needle}");
        }
    }

    /// 所有 KeyboardRenderer WGSL 源码必须通过 naga 解析与校验（无 GPU 静态门）。
    #[test]
    fn all_keyboard_renderer_shaders_validate() {
        validate(KEYBOARD_SHADER, "keyboard");
        validate(NOTE_SHADER, "note");
        validate(COUNT_SHADER, "count");
        validate(PREFIX_SHADER, "prefix");
        validate(FILL_SHADER, "fill");
        validate(KEYCOLOR_SHADER, "keycolor");
    }
}
