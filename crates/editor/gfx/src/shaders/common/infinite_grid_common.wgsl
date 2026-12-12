// 横向 / 纵向无限网格着色器的共享声明：相机布局、全屏三角、拍号查询与 LOD 淡出。
//
// 本文件不单独编译：`crate::shader::GRID_SHADER_WGSL` 与
// `GRID_SHADER_VERTICAL_WGSL` 把它拼在各自变体片元（`infinite_grid.wgsl` /
// `infinite_grid_vertical.wgsl`）之前。这里的拍号扫描、距离函数与淡出曲线
// 同时属于两个方向，调 LOD 阈值必须同时核对两版画面。
//
// 层级化 LOD 渐隐：纵向线按音乐层级组织（粗 → 细）：
//   小节线 > 拍线（4分音符） > 半拍线（8分音符） > 16分网格 > ... > 512分网格
// 缩放缩小时，最细的层级先淡出；落在更粗层级上的点由更粗的层级绘制。
// 小节线通过 measure_power 间隔翻倍，并在每个 power 内连续淡出。
//
// 拍号支持：从 uniform 读取拍号变化列表，按 tick 查找当前拍号段，
// 动态计算每小节/每拍 tick 数，实现 3/4、6/8 等非 4/4 拍号及中途变化。

// Viewport & Camera Uniforms
struct CameraUniform {
    viewport_size: vec2<f32>,
    camera_pos: vec2<f32>, // (scroll_x, scroll_y)
    zoom: vec2<f32>,       // (zoom_x, zoom_y)
    margins: vec2<f32>,    // (keyboard_width, ruler_height)
    color_bg: vec4<f32>,
    color_bg_black_key: vec4<f32>,
    color_bar: vec4<f32>,
    color_beat: vec4<f32>,
    color_half_beat: vec4<f32>,
    color_grid: vec4<f32>,
    color_key_line: vec4<f32>,
    ppq: f32,
    max_key_index: f32,
    canvas_offset: vec2<f32>, // (offset_x, offset_y)
    canvas_size: vec2<f32>,   // (width, height) 纵向头部对齐键盘顶部需用
    time_signature_count: u32,
    time_signatures: array<vec4<u32>, 16>,
};

@group(0) @binding(0)
var<uniform> camera: CameraUniform;

struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) vertex_index: u32) -> VertexOutput {
    var pos = array<vec2<f32>, 4>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>( 1.0, -1.0),
        vec2<f32>(-1.0,  1.0),
        vec2<f32>( 1.0,  1.0)
    );

    var uv = array<vec2<f32>, 4>(
        vec2<f32>(0.0, 1.0),
        vec2<f32>(1.0, 1.0),
        vec2<f32>(0.0, 0.0),
        vec2<f32>(1.0, 0.0)
    );

    let idx = clamp(vertex_index, 0u, 3u);

    var output: VertexOutput;
    output.position = vec4<f32>(pos[idx], 0.0, 1.0);
    output.uv = uv[idx];
    return output;
}

fn is_black_key(key: i32) -> bool {
    let k = key % 12;
    let mk = k;
    if mk < 0 {
        let abs_k = (12 + mk) % 12;
        return abs_k == 1 || abs_k == 3 || abs_k == 6 || abs_k == 8 || abs_k == 10;
    }
    return k == 1 || k == 3 || k == 6 || k == 8 || k == 10;
}

// ─── 拍号查询 ───

fn get_time_signature(tick: f32) -> vec3<u32> {
    var ts = vec3<u32>(0u, 4u, 4u);
    for (var i: u32 = 0u; i < camera.time_signature_count; i = i + 1u) {
        let entry = camera.time_signatures[i];
        let t = f32(entry.x);
        if (tick >= t) {
            ts = vec3<u32>(entry.x, entry.y, entry.z);
        } else {
            break;
        }
    }
    return ts;
}

fn ticks_per_beat(ts: vec3<u32>) -> f32 {
    // ppq 是每四分音符 tick；分母 4 -> ppq，分母 8 -> ppq/2，依此类推
    return camera.ppq * 4.0 / f32(ts.z);
}

fn ticks_per_measure(ts: vec3<u32>) -> f32 {
    return ticks_per_beat(ts) * f32(ts.y);
}

// 到最近小节线的距离（当前拍号段内）
// 优化：ts 由调用方传入，避免每像素多次调用 get_time_signature 线性扫描。
fn nearest_measure_distance(world_tick: f32, ts: vec3<u32>) -> f32 {
    let tpm = ticks_per_measure(ts);
    let segment_start = f32(ts.x);
    let offset = world_tick - segment_start;
    let measure_idx = floor(offset / tpm);
    let measure_start = segment_start + measure_idx * tpm;
    let dist_to_start = world_tick - measure_start;
    let dist_to_end = measure_start + tpm - world_tick;
    return min(dist_to_start, dist_to_end);
}

// 到最近拍线的距离（当前拍号段内）
fn nearest_beat_distance(world_tick: f32, ts: vec3<u32>) -> f32 {
    let tpb = ticks_per_beat(ts);
    let segment_start = f32(ts.x);
    let offset = world_tick - segment_start;
    let beat_idx = floor(offset / tpb);
    let beat_start = segment_start + beat_idx * tpb;
    let dist_to_start = world_tick - beat_start;
    let dist_to_end = beat_start + tpb - world_tick;
    return min(dist_to_start, dist_to_end);
}

// 到最近半拍线的距离
fn nearest_half_beat_distance(world_tick: f32, ts: vec3<u32>) -> f32 {
    let beat_dist = nearest_beat_distance(world_tick, ts);
    let tpb = ticks_per_beat(ts);
    let half = tpb * 0.5;
    return min(beat_dist, half - beat_dist);
}

// 到 interval 网格线的最近距离（用于细分网格）
fn nearest_grid_distance(world_tick: f32, interval: f32, ts: vec3<u32>) -> f32 {
    let segment_start = f32(ts.x);
    let offset = world_tick - segment_start;
    let idx = floor(offset / interval);
    let line_start = segment_start + idx * interval;
    let dist_to_start = world_tick - line_start;
    let dist_to_end = line_start + interval - world_tick;
    return min(dist_to_start, dist_to_end);
}

// ─── LOD 阈值（基于可见小节数）───

const BEAT_MAX_MEASURES: f32 = 48.0;       // 拍线（4分音符）完全消失阈值
const HALF_BEAT_MAX_MEASURES: f32 = 24.0;  // 半拍线（8分音符）完全消失阈值
const MEASURE_FADE_START: f32 = 48.0;      // 小节线淡出起始
const MEASURE_FADE_END: f32 = 96.0;        // 小节线淡出结束
const GRID_TIER_COUNT: i32 = 6;            // 细分网格层级数

/// 在 [max/2, max] 内从 1.0 淡出到 0.0。
fn smooth_fade(visible_measures: f32, max_measures: f32) -> f32 {
    if visible_measures >= max_measures {
        return 0.0;
    }
    let start = max_measures * 0.5;
    if visible_measures <= start {
        return 1.0;
    }
    let t = (visible_measures - start) / (max_measures - start);
    return 1.0 - t * t;
}

/// 在 [start, end] 内从 1.0 淡出到 0.0。
fn smooth_fade_range(value: f32, start: f32, end: f32) -> f32 {
    if value <= start {
        return 1.0;
    }
    if value >= end {
        return 0.0;
    }
    let t = (value - start) / (end - start);
    return 1.0 - t * t;
}

fn grid_tier_max_measures(tier: i32) -> f32 {
    return 8.0 / f32(1u << u32(tier));
}

fn grid_tier_divisor(tier: i32) -> f32 {
    return f32(4u << u32(tier));
}

fn grid_threshold_px(tier: i32) -> f32 {
    return max(0.25, 0.5 - f32(tier) * 0.05);
}
