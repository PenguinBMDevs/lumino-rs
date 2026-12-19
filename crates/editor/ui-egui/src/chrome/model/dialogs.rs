//! 独立对话框的只读模型（按 `DialogType` 一窗一模型）。
//!
//! 与 `panels` 的分界：本目录只放独立对话框整窗模型；主窗口面板、
//! 设置页与叠层模型留在 `panels`。

mod about;
mod archive_midi_select;
mod batch_edit;
mod brush_settings;
mod cloud_browser;
mod cloud_connect;
mod collaboration;
mod dialog;
mod dialog_model;
mod draw_settings;
mod help;
mod history;
mod load_confirm;
mod material_delete;
mod memory_monitor;
mod port_soundfonts;
mod recover_track;
mod tempo_max_bpm;

pub use about::*;
pub use archive_midi_select::*;
pub use batch_edit::*;
pub use brush_settings::*;
pub use cloud_browser::*;
pub use cloud_connect::*;
pub use collaboration::*;
pub use dialog::*;
pub use dialog_model::*;
pub use draw_settings::*;
pub use help::*;
pub use history::*;
pub use load_confirm::*;
pub use material_delete::*;
pub use memory_monitor::*;
pub use port_soundfonts::*;
pub use recover_track::*;
pub use tempo_max_bpm::*;
