//! 钢琴瀑布流 compute 着色器（PFA 顺序剔除 / 活跃键 PFA 优先级）
//!
//! 流水线顺序（同一 encoder，按序提交）：
//! 1. `COUNT_SHADER`：全量音符扫描可见性 → 按轨计数 + 同键活跃最大起点；
//! 2. `PREFIX_SHADER`：单工作群组对 65536 轨计数求互斥前缀和，写 `draw_args` /
//!    `keycolor_args`（间接绘制与间接 compute 调度参数）；
//! 3. `FILL_SHADER`：二次全量扫描，把可见索引写入按**轨升序**分段的
//!    `visible_indices`（轨内顺序任意，深度按起点裁决；同起点同轨同色），并聚合
//!    并列最大起点的最高轨；
//! 4. `KEYCOLOR_SHADER`：只遍历可见索引，把 `(max start, max track)` 胜者的颜色
//!    写入 `key_colors`。
//!
//! `visible_indices` 轨升序保证同一 `start_tick` 的深度相等时，更高轨下标后画
//! （`LessEqual` 覆盖），从而与 PFA `(start_tick, track)` 画家序一致。

/// count / fill / keycolor 共用的实例布局、uniform、可见性与活跃判定。
///
/// 用宏 + `concat!` 拼接到各入口，避免多份 WGSL 复制体（DEPS-22 去重纪律）。
macro_rules! notes_common {
    () => {
        r#"
struct NoteInstance {
    start_length: vec2<f32>,   // x = start_tick, y = length_tick
    key_color: u32,            // 低 8 位 = key，高 24 位 = RGB（无 alpha）
    border_width: u32,         // 高 16 位 = track_idx+1（主音轨判定）
};

struct NoteUniforms {
    resolution: vec2<f32>,
    zoom_x: f32,
    scroll_x: f32,
    current_track: u32,
    key_count: u32,
    keyboard_y: f32,
    layer: u32,
};

struct CullOffset {
    offset: u32,
    _p0: u32,
    _p1: u32,
    _p2: u32,
};

@group(0) @binding(0) var<storage, read> notes: array<NoteInstance>;
@group(0) @binding(1) var<uniform> u: NoteUniforms;

fn note_key(n: NoteInstance) -> u32 {
    return n.key_color & 0xFFu;
}

fn note_track(n: NoteInstance) -> u32 {
    return n.border_width >> 16u;
}

fn is_visible(n: NoteInstance) -> bool {
    let start = n.start_length.x;
    let len = n.start_length.y;
    let y_top = u.keyboard_y - ((start + len) * u.zoom_x - u.scroll_x);
    let y_bot = u.keyboard_y - (start * u.zoom_x - u.scroll_x);
    return y_bot >= -4.0 && y_top <= u.resolution.y + 4.0;
}

fn is_active(n: NoteInstance, tk: f32) -> bool {
    let start = n.start_length.x;
    let len = n.start_length.y;
    // PFA 半开区间：起点含、终点不含（同钢琴卷帘键盘播放键色）。
    return tk >= start && tk < start + len;
}

// 剔除谓词：可见音符，或正落键（保证活跃键聚合永远能覆盖到落键音符）。
fn is_kept(n: NoteInstance) -> bool {
    return is_visible(n) || is_active(n, u.scroll_x / u.zoom_x);
}

// 正 f32 位模式随数值单调递增；同键活跃最大起点用 atomicMax 聚合。
fn start_bits(start: f32) -> u32 {
    return bitcast<u32>(max(start, 0.0));
}
"#
    };
}

/// COUNT：可见音符按轨计数 + 同键活跃最大起点聚合。
pub(crate) const COUNT_SHADER: &str = concat!(
    notes_common!(),
    r#"
@group(0) @binding(2) var<storage, read_write> track_counts: array<atomic<u32>>;
@group(0) @binding(3) var<storage, read_write> key_max_start: array<atomic<u32>>;
@group(0) @binding(4) var<uniform> cull_offset: CullOffset;

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let i = gid.x + cull_offset.offset;
    if (i >= arrayLength(&notes)) {
        return;
    }
    let inst = notes[i];
    if (!is_kept(inst)) {
        return;
    }
    let track = note_track(inst);
    atomicAdd(&track_counts[track], 1u);
    let key = note_key(inst);
    if (key < u.key_count && key < 256u && is_active(inst, u.scroll_x / u.zoom_x)) {
        atomicMax(&key_max_start[key], start_bits(inst.start_length.x));
    }
}
"#
);

/// PREFIX：65536 轨计数互斥前缀和（256 线程 × 每线程 256 项就地扫描）。
pub(crate) const PREFIX_SHADER: &str = r#"
@group(0) @binding(0) var<storage, read_write> track_counts: array<atomic<u32>>;
@group(0) @binding(1) var<storage, read_write> draw_args: array<atomic<u32>>;
@group(0) @binding(2) var<storage, read_write> keycolor_args: array<atomic<u32>>;

var<workgroup> block_sums: array<u32, 256>;

@compute @workgroup_size(256)
fn main(@builtin(local_invocation_id) lid: vec3<u32>) {
    let t = lid.x;
    let base = t * 256u;
    var sum = 0u;
    for (var i = 0u; i < 256u; i = i + 1u) {
        sum = sum + atomicLoad(&track_counts[base + i]);
    }
    block_sums[t] = sum;
    workgroupBarrier();

    if (t == 0u) {
        var acc = 0u;
        for (var i = 0u; i < 256u; i = i + 1u) {
            let v = block_sums[i];
            block_sums[i] = acc;
            acc = acc + v;
        }
        atomicStore(&draw_args[0], 6u);
        atomicStore(&draw_args[1], acc);
        atomicStore(&draw_args[2], 0u);
        atomicStore(&draw_args[3], 0u);
        atomicStore(&keycolor_args[0], (acc + 63u) / 64u);
        atomicStore(&keycolor_args[1], 1u);
        atomicStore(&keycolor_args[2], 1u);
        atomicStore(&keycolor_args[3], 0u);
    }
    workgroupBarrier();

    var cursor = block_sums[t];
    for (var i = 0u; i < 256u; i = i + 1u) {
        let v = atomicLoad(&track_counts[base + i]);
        atomicStore(&track_counts[base + i], cursor);
        cursor = cursor + v;
    }
}
"#;

/// FILL：按轨升序分段写入可见索引（`track_counts` 此时已是各轨起始槽位），
/// 并聚合并列最大起点的最高轨下标。
pub(crate) const FILL_SHADER: &str = concat!(
    notes_common!(),
    r#"
@group(0) @binding(2) var<storage, read_write> visible_indices: array<u32>;
@group(0) @binding(3) var<storage, read_write> track_counts: array<atomic<u32>>;
@group(0) @binding(4) var<storage, read> key_max_start: array<u32>;
@group(0) @binding(5) var<storage, read_write> key_max_track: array<atomic<u32>>;
@group(0) @binding(6) var<uniform> cull_offset: CullOffset;

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let i = gid.x + cull_offset.offset;
    if (i >= arrayLength(&notes)) {
        return;
    }
    let inst = notes[i];
    if (!is_kept(inst)) {
        return;
    }
    let track = note_track(inst);
    let slot = atomicAdd(&track_counts[track], 1u);
    visible_indices[slot] = i;
    let key = note_key(inst);
    if (key < u.key_count && key < 256u
        && is_active(inst, u.scroll_x / u.zoom_x)
        && start_bits(inst.start_length.x) == key_max_start[key]) {
        atomicMax(&key_max_track[key], track);
    }
}
"#
);

/// KEYCOLOR：仅遍历可见索引，命中 `(max start, max track)` 的音符写键色。
pub(crate) const KEYCOLOR_SHADER: &str = concat!(
    notes_common!(),
    r#"
@group(0) @binding(2) var<storage, read> visible_indices: array<u32>;
@group(0) @binding(3) var<storage, read_write> key_colors: array<atomic<u32>>;
@group(0) @binding(4) var<storage, read> key_max_start: array<u32>;
@group(0) @binding(5) var<storage, read> key_max_track: array<u32>;
@group(0) @binding(6) var<storage, read> draw_args: array<u32>;

const MAIN_TRACK_COLOR: vec3<f32> = vec3<f32>(0.2, 0.55, 1.0);
const ACTIVE_KEY_ALPHA: u32 = 200u;

fn unpack_key_color(packed: u32) -> vec4<f32> {
    let rgb = packed >> 8u;
    let r = f32((rgb >> 16u) & 0xFFu) / 255.0;
    let g = f32((rgb >> 8u) & 0xFFu) / 255.0;
    let b = f32(rgb & 0xFFu) / 255.0;
    return vec4<f32>(r, g, b, 1.0);
}

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let idx = gid.x;
    if (idx >= draw_args[1]) {
        return;
    }
    let real = visible_indices[idx];
    let inst = notes[real];
    let key = note_key(inst);
    if (key >= u.key_count || key >= 256u) {
        return;
    }
    if (!is_active(inst, u.scroll_x / u.zoom_x)) {
        return;
    }
    let track = note_track(inst);
    if (start_bits(inst.start_length.x) != key_max_start[key]
        || track != key_max_track[key]) {
        return;
    }
    var col = unpack_key_color(inst.key_color);
    if (track == u.current_track) {
        col = vec4<f32>(MAIN_TRACK_COLOR, 1.0);
    }
    let r = u32(clamp(col.r, 0.0, 1.0) * 255.0);
    let g = u32(clamp(col.g, 0.0, 1.0) * 255.0);
    let b = u32(clamp(col.b, 0.0, 1.0) * 255.0);
    atomicStore(&key_colors[key], (r << 24u) | (g << 16u) | (b << 8u) | ACTIVE_KEY_ALPHA);
}
"#
);
