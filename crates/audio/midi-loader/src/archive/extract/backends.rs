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
///
/// **DECODE-002 已知限制**：unarc-rs 0.6.1 只暴露 `entry.name() -> &str`，
/// **没有原始字节名 API**（无 `name_raw` / `raw_name`），因此 RAR / 7Z / LZH 的
/// GBK 条目名本期无法修复——只能沿用上游已解码的字符串。ZIP / TAR 走各自后端的
/// 原始字节路径，不受此限制。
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

/// ZIP 条目名解码（DECODE-002）。
///
/// 国产压缩工具打包的 GBK 条目名（无 UTF-8 flag）此前被 zip crate 按 CP437 解成乱码，
/// 「该压缩包中包含多个 MIDI 文件」弹窗列表与临时文件名全是乱码。
///
/// 口径：先按多编码探测（与轨名解码同一事实源
/// [`lumino_midi_model::try_decode_midi_text`]），探测失败回退 zip crate 既有解码。
/// zip 9 起 `entry.name()` 返回 `Result`；当前锁定的 zip 9.9.0 对任意原始字节都
/// 返回 `Ok`（非法 UTF-8 按 CP437 逐字节映射），所以下面的错误分支只是面向依赖
/// 行为变化的防御，正常 ZIP 路径不会命中。若上游真的返回 `Err`，仍按原语义经
/// `ArchiveError::LibraryError` 传播，不静默吞掉。
///
/// **一致性约束**：列表显示名、匹配名、解压写出名三处必须都走本函数，
/// 不得各自解码（防止「显示对、匹配错」的分裂）。
fn decode_zip_entry_name<R: Read>(
    entry: &zip::read::ZipFile<'_, R>,
) -> Result<String, ArchiveError> {
    if let Some(decoded) = lumino_midi_model::try_decode_midi_text(entry.name_raw()) {
        return Ok(decoded);
    }
    entry
        .name()
        .map(|name| name.into_owned())
        .map_err(|e| ArchiveError::LibraryError(trf!("zip 条目名解码失败: {e}", e = e)))
}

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
        let name = decode_zip_entry_name(&entry)?;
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
        // DECODE-002：匹配名与列表显示名共享同一解码结果。
        let normalized_name = decode_zip_entry_name(&entry)?.replace('\\', "/");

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

        // DECODE-002：写出名与列表显示名共享同一解码结果。
        let name = decode_zip_entry_name(&entry)?;
        // DEBT-02 #119：条目名不可信，路径拼接必须走 `safe_join`——基于**解码后**的
        // 名字做安全检查与拼接，避免「安全检查用 CP437、写出用 GBK」的分裂。
        if name.ends_with('/') {
            let dir_path = safe_join(output_dir, &name)?;
            std::fs::create_dir_all(&dir_path)?;
            continue;
        }

        let entry_path = safe_join(output_dir, &name)?;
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

    // ── DECODE-002：GBK 条目名 ──────────────────────────────────

    /// CRC-32（IEEE），手工构造 ZIP 时计算条目校验和。
    fn crc32(data: &[u8]) -> u32 {
        let mut crc = 0xFFFF_FFFF_u32;
        for &byte in data {
            crc ^= u32::from(byte);
            for _ in 0..8 {
                let mask = (crc & 1).wrapping_neg();
                crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
            }
        }
        !crc
    }

    /// 构造条目名为**原始字节**的最小 ZIP（store 模式）。
    ///
    /// zip crate 的 `start_file` 只接受 UTF-8 `&str`，无法直接写 GBK 字节名，
    /// 故手工拼 local header + central directory + EOCD（flags 不置 UTF-8 位，
    /// 模拟国产压缩工具的无 flag 条目）。
    fn build_zip_with_raw_name(raw_name: &[u8], data: &[u8]) -> Vec<u8> {
        let crc = crc32(data);
        let name_len = u16::try_from(raw_name.len()).expect("测试条目名长度应远小于 u16 上限");
        let data_len = u32::try_from(data.len()).expect("测试数据长度应远小于 u32 上限");
        let mut out = Vec::new();

        // local file header
        out.extend_from_slice(&0x0403_4b50_u32.to_le_bytes());
        out.extend_from_slice(&20_u16.to_le_bytes()); // version needed
        out.extend_from_slice(&0_u16.to_le_bytes()); // flags（无 UTF-8 位）
        out.extend_from_slice(&0_u16.to_le_bytes()); // method：store
        out.extend_from_slice(&0_u16.to_le_bytes()); // mod time
        out.extend_from_slice(&0_u16.to_le_bytes()); // mod date
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&data_len.to_le_bytes()); // compressed
        out.extend_from_slice(&data_len.to_le_bytes()); // uncompressed
        out.extend_from_slice(&name_len.to_le_bytes());
        out.extend_from_slice(&0_u16.to_le_bytes()); // extra len
        out.extend_from_slice(raw_name);
        out.extend_from_slice(data);

        // central directory
        let cd_offset = u32::try_from(out.len()).expect("偏移应在 u32 内");
        out.extend_from_slice(&0x0201_4b50_u32.to_le_bytes());
        out.extend_from_slice(&20_u16.to_le_bytes()); // version made
        out.extend_from_slice(&20_u16.to_le_bytes()); // version needed
        out.extend_from_slice(&0_u16.to_le_bytes()); // flags
        out.extend_from_slice(&0_u16.to_le_bytes()); // method
        out.extend_from_slice(&0_u16.to_le_bytes()); // time
        out.extend_from_slice(&0_u16.to_le_bytes()); // date
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&data_len.to_le_bytes());
        out.extend_from_slice(&data_len.to_le_bytes());
        out.extend_from_slice(&name_len.to_le_bytes());
        out.extend_from_slice(&0_u16.to_le_bytes()); // extra
        out.extend_from_slice(&0_u16.to_le_bytes()); // comment
        out.extend_from_slice(&0_u16.to_le_bytes()); // disk start
        out.extend_from_slice(&0_u16.to_le_bytes()); // internal attrs
        out.extend_from_slice(&0_u32.to_le_bytes()); // external attrs
        out.extend_from_slice(&0_u32.to_le_bytes()); // local header offset
        out.extend_from_slice(raw_name);
        let cd_size = u32::try_from(out.len()).expect("偏移应在 u32 内") - cd_offset;

        // EOCD
        out.extend_from_slice(&0x0605_4b50_u32.to_le_bytes());
        out.extend_from_slice(&0_u16.to_le_bytes()); // disk number
        out.extend_from_slice(&0_u16.to_le_bytes()); // disk with cd
        out.extend_from_slice(&1_u16.to_le_bytes()); // entries on disk
        out.extend_from_slice(&1_u16.to_le_bytes()); // total entries
        out.extend_from_slice(&cd_size.to_le_bytes());
        out.extend_from_slice(&cd_offset.to_le_bytes());
        out.extend_from_slice(&0_u16.to_le_bytes()); // comment len
        out
    }

    /// GBK「钢琴.mid」的原始字节——由 `encoding_rs` 生成，**不手抄字节**
    /// （手抄过一次，把「钢」记成了「感」的码位，被本测试当场抓出）。
    fn gbk_piano_mid() -> Vec<u8> {
        encoding_rs::GBK.encode("钢琴.mid").0.into_owned()
    }

    /// GBK 条目名（无 UTF-8 flag）：列表、匹配、解压三处必须解出同一中文名。
    #[test]
    fn gbk_entry_name_decodes_to_chinese_in_all_three_paths() {
        let dir = tempfile::tempdir().expect("创建临时目录失败");
        let zip_path = dir.path().join("gbk.zipx");
        std::fs::write(
            &zip_path,
            build_zip_with_raw_name(&gbk_piano_mid(), b"MThdAAAA"),
        )
        .expect("写入 zip 失败");

        // 1. 列表显示名
        let entries = list_entries_zip(&zip_path).expect("列出条目");
        assert_eq!(entries[0].name, "钢琴.mid", "GBK 条目名应解为中文");

        // 2. 匹配名（与列表共享同一解码结果）
        let data = extract_entry_data_zip(&zip_path, "钢琴.mid").expect("按中文名应能匹配");
        assert_eq!(data, b"MThdAAAA", "匹配到的条目数据应一致");

        // 3. 解压写出名
        let out = dir.path().join("out");
        std::fs::create_dir_all(&out).expect("创建输出目录失败");
        let files = extract_all_zip(&zip_path, &out).expect("解压");
        assert_eq!(files.len(), 1, "应解压出一个文件");
        assert!(out.join("钢琴.mid").exists(), "应写出中文文件名");
    }

    /// UTF-8 条目名零回归（zip crate 写 UTF-8 名时置 flag）。
    #[test]
    fn utf8_entry_name_still_decodes_unchanged() {
        let dir = tempfile::tempdir().expect("创建临时目录失败");
        let zip_path = dir.path().join("utf8.zipx");
        write_zip(&zip_path, &[("钢琴.mid", b"MThd")]);

        let entries = list_entries_zip(&zip_path).expect("列出条目");

        assert_eq!(entries[0].name, "钢琴.mid", "UTF-8 条目名零回归");
    }
}
