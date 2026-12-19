//! Shader 模块创建统一入口
//!
//! 消除各 renderer 中重复的 `create_shader_module` 样板（见
//! docs/Lumino重构方案/文档三 §1.4 —— 原 11 处分散创建收敛到 1 个函数）。
//!
//! 说明：未引入文档草案中的 HashMap ShaderCache，因为每个 shader 仅在各
//! renderer 初始化时加载一次、无重复编译场景，缓存只会引入无用的全局状态
//! 与 dead_code。统一入口函数已消除样板重复。

/// 创建 WGSL shader 模块。
pub fn create_shader_module(
    device: &wgpu::Device,
    label: &str,
    source: &str,
) -> wgpu::ShaderModule {
    device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some(label),
        source: wgpu::ShaderSource::Wgsl(source.into()),
    })
}

// 着色器变体一律按「共享声明 + 变体入口」编译期拼装（`concat!`），
// 拼装后的完整源码才是 naga 校验与 wgpu 创建模块的输入。
//
// 共享层次：
//   - `common/note_contract.wgsl`：音符家族的数据布局 + 深度/取色契约
//     （cull / note / onion_note 的全部变体共用）；
//   - `common/view_state_gate.wgsl`：轨道闸门查询（依赖各家族的 `view_state`
//     绑定，只拼进 cull / onion_note）；
//   - `common/note_cull_common.wgsl`：裁剪专属（uniform、indirect、workgroup 暂存）；
//   - `common/note_common.wgsl`：音符两个方向的共享入口（几何留在变体）；
//   - `common/onion_note_common.wgsl`：洋葱皮两个方向的共享声明与轨道裁决；
//   - `common/infinite_grid_common.wgsl`：网格两个方向的相机布局、拍号查询与 LOD 淡出。

/// 横向音符裁剪 compute 着色器：契约 + 轨道闸门 + 裁剪前导 + 变体入口。
pub(crate) const CULL_SHADER_WGSL: &str = concat!(
    include_str!("shaders/common/note_contract.wgsl"),
    include_str!("shaders/common/view_state_gate.wgsl"),
    include_str!("shaders/common/note_cull_common.wgsl"),
    include_str!("shaders/cull.wgsl"),
);
/// 纵向音符裁剪 compute 着色器：契约 + 轨道闸门 + 裁剪前导 + 变体入口。
pub(crate) const CULL_SHADER_VERTICAL_WGSL: &str = concat!(
    include_str!("shaders/common/note_contract.wgsl"),
    include_str!("shaders/common/view_state_gate.wgsl"),
    include_str!("shaders/common/note_cull_common.wgsl"),
    include_str!("shaders/cull_vertical.wgsl"),
);
/// 横向音符着色器：契约 + 共享入口 + 横向几何。
pub(crate) const NOTE_SHADER_WGSL: &str = concat!(
    include_str!("shaders/common/note_contract.wgsl"),
    include_str!("shaders/common/note_common.wgsl"),
    include_str!("shaders/note.wgsl"),
);
/// 纵向音符着色器：契约 + 共享入口 + 纵向几何。
pub(crate) const NOTE_SHADER_VERTICAL_WGSL: &str = concat!(
    include_str!("shaders/common/note_contract.wgsl"),
    include_str!("shaders/common/note_common.wgsl"),
    include_str!("shaders/note_vertical.wgsl"),
);
/// 横向洋葱皮着色器：契约 + 轨道闸门 + 力度明度 + 共享裁决 + 横向投影与入口。
pub(crate) const ONION_NOTE_SHADER_WGSL: &str = concat!(
    include_str!("shaders/common/note_contract.wgsl"),
    include_str!("shaders/common/view_state_gate.wgsl"),
    include_str!("shaders/common/velocity_color.wgsl"),
    include_str!("shaders/common/onion_note_common.wgsl"),
    include_str!("shaders/onion_note.wgsl"),
);
/// 纵向洋葱皮着色器：契约 + 轨道闸门 + 力度明度 + 共享裁决 + 纵向投影与入口。
pub(crate) const ONION_NOTE_SHADER_VERTICAL_WGSL: &str = concat!(
    include_str!("shaders/common/note_contract.wgsl"),
    include_str!("shaders/common/view_state_gate.wgsl"),
    include_str!("shaders/common/velocity_color.wgsl"),
    include_str!("shaders/common/onion_note_common.wgsl"),
    include_str!("shaders/onion_note_vertical.wgsl"),
);
/// 走带音符裁剪 compute 着色器：共享声明 + 区间裁剪入口。
pub(crate) const ARRANGEMENT_CULL_SHADER_WGSL: &str = concat!(
    include_str!("shaders/common/arrangement_common.wgsl"),
    include_str!("shaders/arrangement_cull.wgsl"),
);
/// 走带音符绘制着色器：共享声明 + 精确渲染入口。
pub(crate) const ARRANGEMENT_NOTE_SHADER_WGSL: &str = concat!(
    include_str!("shaders/common/arrangement_common.wgsl"),
    include_str!("shaders/arrangement_note.wgsl"),
);
/// 走带 LOD 聚合 compute 着色器：共享声明 + cell 掩码聚合入口。
pub(crate) const ARRANGEMENT_LOD_AGGREGATE_SHADER_WGSL: &str = concat!(
    include_str!("shaders/common/arrangement_common.wgsl"),
    include_str!("shaders/arrangement_lod_aggregate.wgsl"),
);
/// 走带 LOD 渲染着色器：共享声明 + cell 绘制入口。
pub(crate) const ARRANGEMENT_LOD_SHADER_WGSL: &str = concat!(
    include_str!("shaders/common/arrangement_common.wgsl"),
    include_str!("shaders/arrangement_lod.wgsl"),
);
/// 横向无限网格着色器：共享声明 + 横向片元。
pub(crate) const GRID_SHADER_WGSL: &str = concat!(
    include_str!("shaders/common/infinite_grid_common.wgsl"),
    include_str!("shaders/infinite_grid.wgsl"),
);
/// 纵向无限网格着色器：共享声明 + 纵向片元。
pub(crate) const GRID_SHADER_VERTICAL_WGSL: &str = concat!(
    include_str!("shaders/common/infinite_grid_common.wgsl"),
    include_str!("shaders/infinite_grid_vertical.wgsl"),
);
