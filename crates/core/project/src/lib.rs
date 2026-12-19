//! 工程文件格式处理模块
//!
//! 处理 Lumino 工程文件格式的加载、保存、转换等功能。

pub mod project;

/// Tracy 剖析插桩（`tracy` feature，默认零开销）
mod profiling;

pub use project::{
    LoadedFileEntry, LoadedFormat, LuminoProject, TrackSlot, TrackVisibilitySer,
    archive::{
        ArchiveHeader, FileEntry, FileTable, build_archive, build_archive_with_time,
        read_file_from_archive,
    },
    data_formats::{LmctlData, LmnamesData, LmsigData, LmtempData},
    deleted_track::{
        DeletedNote, DeletedTrackData, DeletedTrackEntry, DeletedTrackMetadata, delete_permanently,
        format_deleted_at_tag, list_deleted_tracks, load_deleted_track, parse_deleted_at_secs,
        save_deleted_track,
    },
    folder::FolderPaths,
    load::load_project,
    material::{
        MaterialSelection, build_material_project_from_selection, is_material_path, save_material,
    },
    metadata::{ProjectMetadata, SettingsMetadata},
    save::{encode_archive, encode_archive_with_time, save_to_archive, save_to_folder},
    track::{LmtrackData, LmtrackHeader, TrackMeta},
};
