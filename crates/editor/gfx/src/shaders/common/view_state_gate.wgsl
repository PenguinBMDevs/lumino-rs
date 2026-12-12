// 轨道闸门查询：静音位图与洋葱皮显示范围。
//
// 本文件不单独编译：拼在 `common/note_contract.wgsl` 之后、cull / onion_note
// 的家族前导之前。两个函数按名引用各家族声明的 `view_state` 绑定
// （裁剪在 binding 5、渲染在 binding 1），故本文件**不声明 binding**；
// 预览（`note`）模块不走轨道语义，不拼装本文件。
//
// 布局与 CPU `ViewState` 一致：2048 个音轨位，bit i = 音轨 i 静音。

/// 查询静音位图（track_enc = track_idx+1；0 恒为未静音）。
fn is_muted_track(track_enc: u32) -> bool {
    if (track_enc == 0u) {
        return false;
    }
    let track_idx = track_enc - 1u;
    let word = track_idx / 32u;
    let bit = track_idx % 32u;
    if (word >= 2048u) {
        return false;
    }
    let v = view_state.muted_bits[word / 4u];
    return ((v[word % 4u] >> bit) & 1u) != 0u;
}

/// 洋葱皮（非主音轨实例）是否可见 = 全局开关 **且** 落在显示范围内。
/// 范围由 UI 解析成 track_enc 闭区间（`first > last` = 空区间，恒不命中）；
/// 超范围与关闭开关同样走「视口外零面积几何」，实例常驻显存不卸载（零重传）。
fn onion_enabled(track_enc: u32) -> bool {
    return view_state.onion_visible != 0u
        && track_enc >= view_state.onion_first
        && track_enc <= view_state.onion_last;
}
