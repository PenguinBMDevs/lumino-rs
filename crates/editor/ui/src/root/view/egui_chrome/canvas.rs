//! 画布层模型：形状编辑、预览、视频时间线与覆盖层。
//!
//! 这些模块只构造画布相关的只读模型 / 动作映射；面板与对话框模型在
//! `panels`，外壳动作在 `actions`。

pub(crate) mod bend_buttons;
pub(crate) mod curve_preview;
pub(crate) mod editor_buttons;
pub(crate) mod editor_overlay;
pub(crate) mod marquee;
pub(crate) mod remote_cursors;
pub(crate) mod shape_canvas;
pub(crate) mod shape_edit;
pub(crate) mod shape_list;
pub(crate) mod shape_preview;
pub(crate) mod text_tool;
pub(crate) mod video_clip_timeline;
pub(crate) mod video_preview;
