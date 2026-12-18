//! 压缩包多文件选择：挂起请求、选择校验与按所选条目解压（MIDI-LOADER-001）
//!
//! 对话框（`DialogType::ArchiveMidiSelect`）只回传所选条目完整名；Runner 在
//! 本模块持有打开期间的请求快照，确认时按同源条目名校验并解压，取消/窗口关闭
//! 只丢弃请求，不触碰压缩包。

use std::path::{Path, PathBuf};

use lumino_midi_loader::archive::ArchiveError;
use lumino_midi_loader::loader::archive_loading::{
    ExtractedArchiveEntry, extract_entry_with_tempdir,
};

use crate::runner::dialog_manager::ArchiveMidiSelectRequest;

/// 确认选择的错误：条目不在当前列表，或解压失败。
#[derive(Debug)]
pub(crate) enum ArchiveMidiConfirmError {
    /// 所选条目不属于挂起请求的条目列表（防显示名与解压参数错配）
    NotInEntries(String),
    /// 压缩包条目解压失败
    Extract(ArchiveError),
}

/// Runner 侧挂起的压缩包多文件选择请求（对话框打开期间有效）
#[derive(Debug, Default)]
pub(crate) struct PendingArchiveMidiSelect {
    request: Option<ArchiveMidiSelectRequest>,
}

impl PendingArchiveMidiSelect {
    /// 记录一次多文件选择请求，返回供对话框初始化的同内容快照。
    ///
    /// 只记录压缩包路径与解码后的条目名，**不解压、不读文件**；用户确认前
    /// 不会产生任何临时目录。
    pub(crate) fn begin(
        &mut self,
        archive_path: PathBuf,
        entries: Vec<String>,
    ) -> ArchiveMidiSelectRequest {
        let request = ArchiveMidiSelectRequest {
            archive_path,
            entries,
        };
        self.request = Some(request.clone());
        request
    }

    /// 当前挂起请求对应的压缩包路径（用于清理「最近打开」候选）。
    pub(crate) fn archive_path(&self) -> Option<&Path> {
        self.request
            .as_ref()
            .map(|request| request.archive_path.as_path())
    }

    /// 用户取消 / 窗口关闭：丢弃挂起请求，不触碰压缩包；返回被取消的压缩包路径。
    pub(crate) fn cancel(&mut self) -> Option<PathBuf> {
        self.request.take().map(|request| request.archive_path)
    }

    /// 用户确认：取走请求并按所选条目解压到新的临时目录。
    ///
    /// - 无挂起请求（已取消 / 重复回执）返回 `Ok(None)`，不读压缩包；
    /// - 条目名必须精确属于请求列表，否则拒绝，避免显示与提取错配；
    /// - 成功返回 guard（持有临时目录，随加载任务释放），且只解压所选条目。
    pub(crate) fn confirm(
        &mut self,
        selected_name: &str,
    ) -> Result<Option<ExtractedArchiveEntry>, ArchiveMidiConfirmError> {
        let Some(request) = self.request.take() else {
            return Ok(None);
        };
        if !request.entries.iter().any(|entry| entry == selected_name) {
            return Err(ArchiveMidiConfirmError::NotInEntries(
                selected_name.to_owned(),
            ));
        }
        extract_entry_with_tempdir(&request.archive_path, selected_name)
            .map(Some)
            .map_err(ArchiveMidiConfirmError::Extract)
    }
}

/// 取消 / 确认失败时清理「最近打开」候选：仅当它仍指向被终止的压缩包时清空。
///
/// 取消后没有加载发生；若残留该候选，下一次成功加载会误把被取消的压缩包记入
/// 历史。候选已被新选择替换时不误清。
pub(crate) fn discard_open_candidate(pending_open_path: &mut Option<PathBuf>, archive_path: &Path) {
    if pending_open_path.as_deref() == Some(archive_path) {
        *pending_open_path = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lumino_midi_loader::loader::archive_loading::{ArchiveLoadResult, scan_file_for_midi};
    use std::io::Write as _;

    /// 建一个包含给定顶层条目的 ZIP；返回 (临时目录 guard, zip 路径)。
    fn zip_fixture(entries: &[(&str, &[u8])]) -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().expect("创建测试目录应成功");
        let path = dir.path().join("songs.zip");
        let file = std::fs::File::create(&path).expect("创建 ZIP 应成功");
        let mut writer = zip::ZipWriter::new(file);
        for (name, bytes) in entries {
            writer
                .start_file(*name, zip::write::SimpleFileOptions::default())
                .expect("创建 ZIP 条目应成功");
            writer.write_all(bytes).expect("写入 ZIP 条目应成功");
        }
        writer.finish().expect("完成 ZIP 应成功");
        (dir, path)
    }

    fn two_midi_zip() -> (tempfile::TempDir, PathBuf, Vec<String>) {
        let (dir, path) = zip_fixture(&[("first.mid", b"FIRST"), ("second.mid", b"SECOND")]);
        let ArchiveLoadResult::MultipleMidiFiles(names) = scan_file_for_midi(&path) else {
            panic!("双 MIDI 压缩包应返回条目列表");
        };
        (dir, path, names)
    }

    #[test]
    fn scan_multiple_midis_only_builds_pending_request() {
        let (_dir, path, names) = two_midi_zip();
        assert_eq!(names, vec!["first.mid".to_owned(), "second.mid".to_owned()]);

        let mut pending = PendingArchiveMidiSelect::default();
        let request = pending.begin(path.clone(), names.clone());
        assert_eq!(request.archive_path, path);
        assert_eq!(request.entries, names);
        assert!(
            pending.request.is_some(),
            "多 MIDI 扫描后只应挂起请求，由对话框选择后再解压"
        );
    }

    #[test]
    fn confirm_extracts_only_selected_entry() {
        let (_dir, path, names) = two_midi_zip();
        let mut pending = PendingArchiveMidiSelect::default();
        pending.begin(path, names);

        let extracted = pending
            .confirm("second.mid")
            .expect("列表内条目应解压成功")
            .expect("挂起请求应产出一个 guard");
        let extracted_path = extracted.path().to_path_buf();
        let temp_root = extracted_path
            .parent()
            .expect("临时目录应存在")
            .to_path_buf();
        assert_eq!(
            std::fs::read(&extracted_path).expect("读取解压文件应成功"),
            b"SECOND",
            "必须解压所选条目，而不是第一个"
        );
        let names_in_temp: Vec<String> = std::fs::read_dir(&temp_root)
            .expect("读取临时目录应成功")
            .map(|entry| {
                entry
                    .expect("目录项应可读")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        assert_eq!(
            names_in_temp,
            vec!["second.mid".to_owned()],
            "只解压所选条目"
        );
    }

    #[test]
    fn extracted_guard_cleans_temp_dir_and_confirm_is_single_shot() {
        let (_dir, path, names) = two_midi_zip();
        let mut pending = PendingArchiveMidiSelect::default();
        pending.begin(path, names);
        let extracted = pending
            .confirm("second.mid")
            .expect("列表内条目应解压成功")
            .expect("挂起请求应产出一个 guard");
        let temp_root = extracted
            .path()
            .parent()
            .expect("临时目录应存在")
            .to_path_buf();
        assert!(temp_root.exists(), "guard 存活期间临时目录应存在");

        drop(extracted);
        assert!(!temp_root.exists(), "guard 销毁后临时目录必须清理");
        assert!(
            pending
                .confirm("second.mid")
                .expect("无请求不算失败")
                .is_none(),
            "请求已被取走，重复确认不得再次解压"
        );
    }

    #[test]
    fn confirm_rejects_entry_not_in_list() {
        let (_dir, path, names) = two_midi_zip();
        let mut pending = PendingArchiveMidiSelect::default();
        pending.begin(path, names);

        let result = pending.confirm("other.mid");
        assert!(
            matches!(result, Err(ArchiveMidiConfirmError::NotInEntries(name)) if name == "other.mid"),
            "列表外条目必须被拒绝"
        );
        assert!(pending.request.is_none(), "确认失败后请求已消费");
    }

    #[test]
    fn cancel_discards_request_without_extracting() {
        let (_dir, path, names) = two_midi_zip();
        let mut pending = PendingArchiveMidiSelect::default();
        pending.begin(path.clone(), names);

        assert_eq!(pending.cancel(), Some(path), "取消应返回被丢弃的压缩包路径");
        assert!(pending.request.is_none(), "取消后不得残留挂起请求");
        assert!(pending.cancel().is_none(), "重复取消无副作用");
        assert!(
            pending
                .confirm("second.mid")
                .expect("无请求不读压缩包")
                .is_none(),
            "取消后的迟到确认不得解压"
        );
    }

    #[test]
    fn empty_and_single_entry_archives_keep_existing_scan_results() {
        let (_empty_dir, empty_zip) = zip_fixture(&[("readme.txt", b"x")]);
        assert!(
            matches!(
                scan_file_for_midi(&empty_zip),
                ArchiveLoadResult::NoMidiFiles
            ),
            "0 个 MIDI 仍走既有错误提示分支，不开选择对话框"
        );

        let (_one_dir, one_zip) = zip_fixture(&[("only.mid", b"MThd")]);
        let ArchiveLoadResult::SingleMidiFile(extracted) = scan_file_for_midi(&one_zip) else {
            panic!("单 MIDI 压缩包应保持自动解压");
        };
        let temp_root = extracted
            .path()
            .parent()
            .expect("临时目录应存在")
            .to_path_buf();
        assert_eq!(
            std::fs::read(extracted.path()).expect("读取解压文件应成功"),
            b"MThd"
        );
        drop(extracted);
        assert!(!temp_root.exists(), "单条目 guard 仍随 drop 清理");
    }

    #[test]
    fn discard_open_candidate_only_clears_matching_archive() {
        let cancelled = PathBuf::from("cancelled.zip");
        let mut candidate = Some(cancelled.clone());
        discard_open_candidate(&mut candidate, &cancelled);
        assert!(candidate.is_none(), "仍指向被取消压缩包时应清空");

        let newer = PathBuf::from("newer.mid");
        let mut candidate = Some(newer.clone());
        discard_open_candidate(&mut candidate, &cancelled);
        assert_eq!(candidate, Some(newer), "候选已被新选择替换时不得误清");
    }
}
