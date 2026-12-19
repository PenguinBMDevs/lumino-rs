//! Runner 文件菜单：素材工程构建（.lmmaterial）
//!
//! 构建实现已下沉到 `lumino_project::project::material`（工程层），
//! Runner 与性能基准共用同一实现；本模块保留调用方路径与回归测试入口。

pub(super) use lumino_project::project::material::build_material_project_from_selection;

#[cfg(test)]
mod tests;
