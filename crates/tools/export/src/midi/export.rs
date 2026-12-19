//! MIDI 主导出逻辑

use std::path::Path;

use super::MidiExportData;
use super::fast::{self, FastSmfPlan};
use super::tracks::build_midi_smf;
use crate::error::{ExportError, ExportResult};

/// 导出为 MIDI 文件
pub fn export_midi<P: AsRef<Path>>(path: P, data: &MidiExportData) -> ExportResult<()> {
    crate::profiling::tracy_span!("export.midi.write_file");
    if fast::can_use_fast(data)
        && let Some(plan) = FastSmfPlan::build(data)?
    {
        return crate::profiling::tracy_zone!("export.midi.fast_mmap", {
            plan.write_file(path.as_ref())
        });
    }
    let buffer = export_midi_to_bytes_midly(data)?;
    crate::profiling::tracy_zone!("export.midi.file_write", {
        std::fs::write(path.as_ref(), buffer)?;
    });
    Ok(())
}

/// 导出 MIDI 到字节数组
pub fn export_midi_to_bytes(data: &MidiExportData) -> ExportResult<Vec<u8>> {
    crate::profiling::tracy_span!("export.midi.encode");
    if fast::can_use_fast(data)
        && let Some(plan) = FastSmfPlan::build(data)?
    {
        let result = (|| -> ExportResult<Vec<u8>> {
            let total = plan.total_len()?;
            let mut buffer = vec![0u8; total];
            crate::profiling::tracy_zone!("export.midi.fast_encode", {
                plan.encode_into(&mut buffer)?;
            });
            Ok(buffer)
        })();
        plan.drop_parallel();
        return result;
    }
    export_midi_to_bytes_midly(data)
}

/// 旧 `midly` 写出路径（小轨道 / 格式 0 / 无延迟音符源时使用）。
pub(super) fn export_midi_to_bytes_midly(data: &MidiExportData) -> ExportResult<Vec<u8>> {
    // 先收集轨道名称数据到 owned Vec 中，再建立引用切片
    // 利用 Rust drop 顺序（声明的逆序）：smf → name_bytes → name_buffers
    let name_buffers: Vec<Option<Vec<u8>>> = data
        .tracks
        .iter()
        .map(|t| t.name.as_ref().map(|n| n.clone().into_bytes()))
        .collect();

    let name_bytes: Vec<Option<&[u8]>> = name_buffers
        .iter()
        .map(|buf| buf.as_ref().map(|b| b.as_slice()))
        .collect();

    let smf = crate::profiling::tracy_zone!("export.midi.build_smf", {
        build_midi_smf(data, &name_bytes)?
    });

    let mut buffer = Vec::new();
    crate::profiling::tracy_zone!("export.midi.serialize", {
        smf.write(&mut buffer)
            .map_err(|e| ExportError::MidiWrite(e.to_string()))?;
    });

    Ok(buffer)
    // drop 顺序：buffer → smf → name_bytes → name_buffers（安全）
}
