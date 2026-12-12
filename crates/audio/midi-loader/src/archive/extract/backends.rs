//! 各后端提取实现（unarc-rs、zip crate、GZ/XZ 内容检测）
//!
//! TAR / ISO 在独立的子模块中。

use std::io::Read;
use std::path::{Path, PathBuf};

use lumino_core::trf;

use crate::archive::{ArchiveEntry, ArchiveError};

use super::sanitize::safe_join;

// ── unarc-rs 后端 ──────────────────────────────────────────

#[cfg(not(target_os = "android"))]
/// 使用 unarc-rs 列出压缩包条目
pub(super) fn list_entries_unarc(path: &Path) -> Result<Vec<ArchiveEntry>, ArchiveError> {
    let mut archive = unarc_rs::unified::ArchiveFormat::open_path(path)
        .map_err(|e| ArchiveError::LibraryError(trf!("unarc-rs 打开失败: {e}", e = e)))?;

    let mut entries = Vec::new();
    while let Some(entry) = archive
        .next_entry()
        .map_err(|e| ArchiveError::LibraryError(trf!("unarc-rs 读取条目失败: {e}", e = e)))?
    {
        let name = entry.name().to_string();
        let is_dir = name.ends_with('/');
        entries.push(ArchiveEntry { name, is_dir });
    }

    Ok(entries)
}

#[cfg(not(target_os = "android"))]
/// 使用 unarc-rs 提取指定条目到内存
pub(super) fn extract_entry_data_unarc(
    path: &Path,
    entry_name: &str,
) -> Result<Vec<u8>, ArchiveError> {
    let mut archive = unarc_rs::unified::ArchiveFormat::open_path(path)
        .map_err(|e| ArchiveError::LibraryError(trf!("unarc-rs 打开失败: {e}", e = e)))?;

    let normalized_target = entry_name.replace('\\', "/").to_ascii_lowercase();

    while let Some(entry) = archive
        .next_entry()
        .map_err(|e| ArchiveError::LibraryError(trf!("unarc-rs 读取条目失败: {e}", e = e)))?
    {
        let normalized_name = entry.name().replace('\\', "/").to_ascii_lowercase();

        if normalized_name == normalized_target
            || normalized_name.ends_with(&format!("/{normalized_target}"))
        {
            let entry_data = archive.read(&entry).map_err(|e| {
                ArchiveError::LibraryError(trf!("unarc-rs 读取数据失败: {e}", e = e))
            })?;
            return Ok(entry_data);
        }
    }

    Err(ArchiveError::EntryNotFound(entry_name.to_string()))
}

#[cfg(not(target_os = "android"))]
/// 使用 unarc-rs 批量提取所有文件到目录
pub(super) fn extract_all_unarc(
    path: &Path,
    output_dir: &Path,
) -> Result<Vec<PathBuf>, ArchiveError> {
    let mut archive = unarc_rs::unified::ArchiveFormat::open_path(path)
        .map_err(|e| ArchiveError::LibraryError(trf!("unarc-rs 打开失败: {e}", e = e)))?;

    let mut extracted = Vec::new();

    while let Some(entry) = archive
        .next_entry()
        .map_err(|e| ArchiveError::LibraryError(trf!("unarc-rs 读取条目失败: {e}", e = e)))?
    {
        let name = entry.name();
        if name.ends_with('/') {
            // DEBT-02 #119：条目名不可信，目录同样要过 safe_join
            let dir_path = safe_join(output_dir, name)?;
            std::fs::create_dir_all(&dir_path)?;
            continue;
        }

        let entry_data = archive
            .read(&entry)
            .map_err(|e| ArchiveError::LibraryError(trf!("unarc-rs 读取数据失败: {e}", e = e)))?;

        let entry_path = safe_join(output_dir, name)?;
        if let Some(parent) = entry_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&entry_path, &entry_data)?;
        extracted.push(entry_path);
    }

    Ok(extracted)
}

// ── Android：unarc-rs 无 android 后端 ────────────────────────
//
// unarc-rs 0.6.1 无条件依赖 `unrar`（其 C++ 源码含 Windows 专属 isnt.cpp，引用
// wbemidl.h / DWORD），在 android 上**构建期**就失败，故该依赖只在非 android 目标引入
// （见 Cargo.toml）。这里保留同名签名 + 明确的「格式不支持」错误，让 RAR/7Z/LZH 走
// 可预期的失败路径，而不是让整个 crate 编不过。ZIP/TAR/GZ/XZ/ISO 各有独立的可移植
// 后端，不受影响。
#[cfg(target_os = "android")]
pub(super) fn list_entries_unarc(_path: &Path) -> Result<Vec<ArchiveEntry>, ArchiveError> {
    Err(unarc_unsupported())
}

#[cfg(target_os = "android")]
pub(super) fn extract_entry_data_unarc(
    _path: &Path,
    _entry_name: &str,
) -> Result<Vec<u8>, ArchiveError> {
    Err(unarc_unsupported())
}

#[cfg(target_os = "android")]
pub(super) fn extract_all_unarc(
    _path: &Path,
    _output_dir: &Path,
) -> Result<Vec<PathBuf>, ArchiveError> {
    Err(unarc_unsupported())
}

#[cfg(target_os = "android")]
fn unarc_unsupported() -> ArchiveError {
    ArchiveError::LibraryError(trf!(
        "该压缩格式（RAR/7Z/LZH）在 Android 上暂不支持：unarc-rs 无 android 后端"
    ))
}
// ── ZIPX 后端（zip crate，只处理 ZIPX 格式）─────────────

/// 使用 zip crate 列出 ZIPX 文件条目
pub(super) fn list_entries_zip(path: &Path) -> Result<Vec<ArchiveEntry>, ArchiveError> {
    let file = std::fs::File::open(path)?;
    let mut archive = zip::ZipArchive::new(file)
        .map_err(|e| ArchiveError::LibraryError(trf!("zip 打开失败: {e}", e = e)))?;

    let mut entries = Vec::new();
    for i in 0..archive.len() {
        let entry = archive
            .by_index(i)
            .map_err(|e| ArchiveError::LibraryError(trf!("zip 读取条目失败: {e}", e = e)))?;
        let name = entry
            .name()
            .map_err(|e| ArchiveError::LibraryError(trf!("zip 条目名解码失败: {e}", e = e)))?
            .to_string();
        let is_dir = name.ends_with('/');
        entries.push(ArchiveEntry { name, is_dir });
    }
    Ok(entries)
}

/// 从 ZIPX 中提取指定条目
pub(super) fn extract_entry_data_zip(
    path: &Path,
    entry_name: &str,
) -> Result<Vec<u8>, ArchiveError> {
    let file = std::fs::File::open(path)?;
    let mut archive = zip::ZipArchive::new(file)
        .map_err(|e| ArchiveError::LibraryError(trf!("zip 打开失败: {e}", e = e)))?;

    let normalized_target = entry_name.replace('\\', "/");

    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .map_err(|e| ArchiveError::LibraryError(trf!("zip 读取条目失败: {e}", e = e)))?;
        let entry_name_decoded = entry
            .name()
            .map_err(|e| ArchiveError::LibraryError(trf!("zip 条目名解码失败: {e}", e = e)))?;
        let normalized_name = entry_name_decoded.replace('\\', "/");

        if normalized_name == normalized_target
            || normalized_name.ends_with(&format!("/{normalized_target}"))
        {
            let mut entry_data = Vec::new();
            entry
                .read_to_end(&mut entry_data)
                .map_err(|e| ArchiveError::LibraryError(trf!("zip 读取数据失败: {e}", e = e)))?;
            return Ok(entry_data);
        }
    }

    Err(ArchiveError::EntryNotFound(entry_name.to_string()))
}

/// 解压 ZIPX 中所有文件到目录
pub(super) fn extract_all_zip(
    path: &Path,
    output_dir: &Path,
) -> Result<Vec<PathBuf>, ArchiveError> {
    let file = std::fs::File::open(path)?;
    let mut archive = zip::ZipArchive::new(file)
        .map_err(|e| ArchiveError::LibraryError(trf!("zip 打开失败: {e}", e = e)))?;

    let mut extracted = Vec::new();
    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .map_err(|e| ArchiveError::LibraryError(trf!("zip 读取条目失败: {e}", e = e)))?;

        let name = entry
            .name()
            .map_err(|e| ArchiveError::LibraryError(trf!("zip 条目名解码失败: {e}", e = e)))?
            .to_string();
        // DEBT-02 #119：zip crate 的 enclosed_name 已拒绝 `../` 与绝对路径；
        // 返回 None 说明条目名不安全，直接拒绝而不是静默跳过。
        let Some(rel) = entry.enclosed_name() else {
            return Err(ArchiveError::UnsafeEntryName(name));
        };
        if name.ends_with('/') {
            std::fs::create_dir_all(output_dir.join(rel))?;
            continue;
        }

        let entry_path = output_dir.join(rel);
        if let Some(parent) = entry_path.parent() {
            std::fs::create_dir_all(parent)?;
        }

        let mut entry_data = Vec::new();
        entry
            .read_to_end(&mut entry_data)
            .map_err(|e| ArchiveError::LibraryError(trf!("zip 读取数据失败: {e}", e = e)))?;
        std::fs::write(&entry_path, &entry_data)?;
        extracted.push(entry_path);
    }
    Ok(extracted)
}

// ── 纯 GZ / 纯 XZ 内容检测 ─────────────────────────────

/// 单文件流式压缩格式（纯 GZ / 纯 XZ，非 TAR 容器）。
#[derive(Clone, Copy, PartialEq, Eq)]
enum SingleStreamFormat {
    /// GZ（`MultiGzDecoder`：支持多 member）
    Gz,
    /// XZ
    Xz,
}

impl SingleStreamFormat {
    /// 打开解压流。
    fn decoder(self, file: std::fs::File) -> Box<dyn Read> {
        match self {
            Self::Gz => Box::new(flate2::read::MultiGzDecoder::new(file)),
            Self::Xz => Box::new(xz2::read::XzDecoder::new(file)),
        }
    }

    /// 解压失败的错误（两条 i18n key 各自独立，历史文案保留）。
    fn decompress_error(self, e: std::io::Error) -> ArchiveError {
        ArchiveError::LibraryError(match self {
            Self::Gz => trf!("GZ 解压失败: {e}", e = e),
            Self::Xz => trf!("XZ 解压失败: {e}", e = e),
        })
    }
}

/// 检查前 4 字节是否为 MIDI 文件魔数
pub(super) fn is_midi_magic_bytes(bytes: &[u8; 4]) -> bool {
    bytes == b"MThd" || bytes == b"RIFF"
}

/// 从文件名中提取适合做 MIDI 条目的名称
pub(super) fn virtual_midi_name(path: &Path) -> String {
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("content");
    if crate::archive::is_midi_extension(stem) {
        stem.to_string()
    } else {
        format!("{stem}.mid")
    }
}

/// 列出单文件压缩流的条目（带内容检测回退）。
///
/// GZ 可被 unarc-rs 打开，先尝试列出条目；条目名不含 MIDI 扩展名（或格式不支持）
/// 时解压前 4 字节检查魔数，命中则创建虚拟 MIDI 条目。XZ 直接走解码器。
fn list_entries_single_stream(
    path: &Path,
    format: SingleStreamFormat,
) -> Result<Vec<ArchiveEntry>, ArchiveError> {
    if format == SingleStreamFormat::Gz
        && let Ok(entries) = list_entries_unarc(path)
        && entries
            .iter()
            .any(|e| crate::archive::is_midi_extension(&e.name))
    {
        return Ok(entries);
    }

    let file = std::fs::File::open(path)?;
    let mut decoder = format.decoder(file);
    let mut magic = [0u8; 4];
    if decoder.read_exact(&mut magic).is_ok() && is_midi_magic_bytes(&magic) {
        let name = virtual_midi_name(path);
        return Ok(vec![ArchiveEntry {
            name,
            is_dir: false,
        }]);
    }

    Ok(Vec::new())
}

/// 列出纯 GZ 文件条目（带内容检测回退）
pub(super) fn list_entries_gz_with_content_check(
    path: &Path,
) -> Result<Vec<ArchiveEntry>, ArchiveError> {
    list_entries_single_stream(path, SingleStreamFormat::Gz)
}

/// 列出纯 XZ 文件条目（unarc-rs 不支持，直接用 xz2 解压检查）
pub(super) fn list_entries_xz_with_content_check(
    path: &Path,
) -> Result<Vec<ArchiveEntry>, ArchiveError> {
    list_entries_single_stream(path, SingleStreamFormat::Xz)
}

/// 解压单文件压缩流（忽略 entry_name）。
fn extract_entry_data_single_stream(
    path: &Path,
    format: SingleStreamFormat,
) -> Result<Vec<u8>, ArchiveError> {
    let file = std::fs::File::open(path)?;
    let mut decoder = format.decoder(file);
    let mut decompressed_data = Vec::new();
    decoder
        .read_to_end(&mut decompressed_data)
        .map_err(|e| format.decompress_error(e))?;
    Ok(decompressed_data)
}

/// 从纯 GZ 文件中提取数据（单文件压缩，忽略 entry_name）
pub(super) fn extract_entry_data_gz(path: &Path) -> Result<Vec<u8>, ArchiveError> {
    extract_entry_data_single_stream(path, SingleStreamFormat::Gz)
}

/// 从纯 XZ 文件中提取数据（单文件压缩，忽略 entry_name）
pub(super) fn extract_entry_data_xz(path: &Path) -> Result<Vec<u8>, ArchiveError> {
    extract_entry_data_single_stream(path, SingleStreamFormat::Xz)
}

/// 解压单文件压缩流到目录（虚拟 MIDI 文件名）。
fn extract_all_single_stream(
    path: &Path,
    output_dir: &Path,
    format: SingleStreamFormat,
) -> Result<Vec<PathBuf>, ArchiveError> {
    let extracted_data = extract_entry_data_single_stream(path, format)?;
    let name = virtual_midi_name(path);
    let output_path = safe_join(output_dir, &name)?;
    if let Some(parent) = output_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(&output_path, &extracted_data)?;
    Ok(vec![output_path])
}

/// 解压纯 GZ 文件到目录
pub(super) fn extract_all_gz(path: &Path, output_dir: &Path) -> Result<Vec<PathBuf>, ArchiveError> {
    extract_all_single_stream(path, output_dir, SingleStreamFormat::Gz)
}

/// 解压纯 XZ 文件到目录
pub(super) fn extract_all_xz(path: &Path, output_dir: &Path) -> Result<Vec<PathBuf>, ArchiveError> {
    extract_all_single_stream(path, output_dir, SingleStreamFormat::Xz)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write as _;

    fn write_zip(path: &Path, entries: &[(&str, &[u8])]) {
        let file = std::fs::File::create(path).expect("创建 zip 失败");
        let mut writer = zip::ZipWriter::new(file);
        let options = zip::write::SimpleFileOptions::default();
        for (name, data) in entries {
            writer
                .start_file(*name, options)
                .expect("写入 zip 条目失败");
            writer.write_all(data).expect("写入 zip 数据失败");
        }
        writer.finish().expect("完成 zip 失败");
    }

    /// DEBT-02 #119：`../` 条目必须被拒绝，且不得写出目标目录。
    #[test]
    fn zip_slip_entry_is_rejected() {
        let dir = tempfile::tempdir().expect("创建临时目录失败");
        let zip_path = dir.path().join("evil.zipx");
        let out = dir.path().join("out");
        std::fs::create_dir_all(&out).expect("创建输出目录失败");
        write_zip(&zip_path, &[("../evil.mid", b"MThdAAAA")]);

        let result = extract_all_zip(&zip_path, &out);

        assert!(result.is_err(), "路径穿越条目必须报错");
        assert!(
            !dir.path().join("evil.mid").exists(),
            "不得在目标目录之外写出文件"
        );
    }

    /// 正常相对路径条目必须照常解压（零回归）。
    #[test]
    fn zip_normal_entry_still_extracts() {
        let dir = tempfile::tempdir().expect("创建临时目录失败");
        let zip_path = dir.path().join("ok.zipx");
        let out = dir.path().join("out");
        std::fs::create_dir_all(&out).expect("创建输出目录失败");
        write_zip(&zip_path, &[("sub/a.mid", b"MThd")]);

        let files = extract_all_zip(&zip_path, &out).expect("正常条目应解压成功");

        assert_eq!(files.len(), 1);
        assert!(out.join("sub/a.mid").exists(), "应解压到子目录内");
    }
}
