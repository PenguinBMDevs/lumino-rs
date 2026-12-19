//! 面板 / 叠层模型：侧栏、工具面板、导出面板、遮罩与首屏。
//!
//! 独立对话框正文留在 `dialogs`；本目录只放主窗口 band 与叠层模型。

pub(crate) mod area_palette;
pub(crate) mod audio_export_panel;
pub(crate) mod context_menu;
pub(crate) mod egg;
pub(crate) mod first_screen;
pub(crate) mod image_to_midi;
pub(crate) mod mask_panel;
pub(crate) mod material_delete;
pub(crate) mod mixer;
pub(crate) mod piano_roll_model;
pub(crate) mod renderer_panel;
pub(crate) mod shape_drawer;
pub(crate) mod sidebar_model;
pub(crate) mod sidebar_panel;
pub(crate) mod tempo_max_bpm;
pub(crate) mod titlebar;
pub(crate) mod toast;
pub(crate) mod tool_panel;
