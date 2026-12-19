// 横向 / 纵向音符裁剪 compute 着色器的共享前导（裁剪专属部分）。
//
// 数据布局、预览哨兵、静音位图查询来自 `common/note_contract.wgsl`；
// 本文件只保留裁剪自己的 uniform、间接参数、binding、workgroup 暂存与轨道闸门。
// 本文件不单独编译：编译期由 `crate::shader::CULL_SHADER_WGSL` 与
// `CULL_SHADER_VERTICAL_WGSL` 拼在各自变体入口（`main`）之前。
// 这里的 binding 编号与 `main` 的读写顺序同时属于两个方向，改动必须同时核对。

struct CullUniform {
    instance_count: u32,
    chunk_start: u32,
    chunk_count: u32,
    _padding: u32,
}

struct DrawIndirectArgs {
    vertex_count: u32,
    instance_count: atomic<u32>,
    first_vertex: u32,
    first_instance: u32,
    _padding: vec4<u32>,
}

@group(0) @binding(0) var<uniform> camera: CameraUniform;
@group(0) @binding(1) var<uniform> cull_info: CullUniform;
@group(0) @binding(2) var<storage, read> all_instances: array<NoteInstance>;
// 2026-08-07：可见缓冲不再重包 NoteInstance，只输出 source index（u32），显存占用降为 1/4。
@group(0) @binding(3) var<storage, read_write> visible_instances: array<u32>;
@group(0) @binding(4) var<storage, read_write> indirect_args: DrawIndirectArgs;
@group(0) @binding(5) var<uniform> view_state: ViewState;
// 2026-12-19：cull 范围裁剪 uniform（动态 offset 每区间一槽位）。
// `start/len` 为本 chunk 内的实例子区间；`dispatch_cols` 为该区间 2D dispatch
// 的 x 维度（一维可容纳时 = 总 workgroup 数，超 65535 时固定 65535）。
// 旧全量路径 = 每 chunk 一个 `(start=0, len=chunk_count)` 区间，输出逐位不变。
struct CullRangeInfo {
    start: u32,
    len: u32,
    dispatch_cols: u32,
    _padding: u32,
}
@group(0) @binding(6) var<uniform> cull_range: CullRangeInfo;

/// 轨道闸门：该实例是否允许进入可见列表（判据与 `onion_note` 的 `show` 同义）。
///
/// 与 VS 里退化相比，这里省掉的是**整条渲染链路**：被拒实例不写可见索引 ⇒
/// 顶点着色器不会为它跑一遍、draw 的实例数也不含它（关洋葱皮省一趟 VS）。
///
/// 三条豁免必须保留，否则会误杀：
/// 1. 预览哨兵恒保留——预览层的实例没有真实 track_enc；
/// 2. `current_track == 0`（视图状态未建立：视频导出变体从不调用
///    `set_view_state`、主窗口首帧）→ **不做闸门**，保持删除前行为；
/// 3. 主音轨恒保留（静音的主音轨仍要显示，与 VS 同口径）。
fn track_visible(border_width: u32) -> bool {
    if (border_width == PREVIEW_BORDER_SENTINEL) {
        return true;
    }
    if (view_state.current_track == 0u) {
        return true;
    }
    let track_enc = border_width >> 16u;
    if (track_enc == view_state.current_track) {
        return true;
    }
    if (view_state.onion_visible == 0u
        || track_enc < view_state.onion_first
        || track_enc > view_state.onion_last) {
        return false;
    }
    return !is_muted_track(track_enc);
}

// workgroup 共享内存：批量原子操作的临时存储
var<workgroup> wg_count: atomic<u32>;
var<workgroup> wg_indices: array<u32, 256>;
var<workgroup> wg_global_base: u32;
var<workgroup> wg_total: u32;
