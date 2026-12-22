//! 右侧栏模块 — 工具面板、扩展功能区
//!
//! 提供右侧工具栏，用于放置图片转MIDI等扩展功能按钮。

pub mod convert;
pub(crate) mod core;
pub mod event_list;
pub(crate) mod i2m_cache;
pub(crate) mod i2m_config;
pub(crate) mod i2m_tables;
pub mod material;
pub(crate) mod piano_waterfall;
mod resize;

pub use convert::{ConvertResult, run_conversion, run_conversion_cancellable};
pub use core::{
    DEFAULT_PANEL_WIDTH as RIGHT_SIDEBAR_DEFAULT_WIDTH, MAX_PANEL_WIDTH as RIGHT_SIDEBAR_MAX_WIDTH,
    MIN_PANEL_WIDTH as RIGHT_SIDEBAR_MIN_WIDTH,
    RESIZE_HANDLE_WIDTH as RIGHT_SIDEBAR_RESIZE_HANDLE_WIDTH, RightSidebar, RightSidebarPanel,
};
pub use i2m_cache::{I2mCacheEntry, I2mCacheKey};
pub use i2m_config::I2mConfig;
pub use i2m_tables::{
    I2mBlend, blend_modes, color_id_methods, key_modes, note_length_modes, palette_algorithms,
    resize_algorithms,
};
pub use material::{
    MaterialEntry, MaterialFileOp, MaterialFileOutcome, MaterialImportOutcome, MaterialLibrary,
    MaterialSource, copy_material_to_user_dir, execute_material_file_op,
    import_material_from_dialog, project_to_material_preview, scan_materials, user_materials_dir,
};
