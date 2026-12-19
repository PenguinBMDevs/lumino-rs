//! GPU 渲染入口与结果写盘

use std::borrow::Cow;

use lumino_core::{tr, trf};

use super::port_soundfonts::reject_port_soundfonts;
use super::*;

/// 检测 GPU 是否可用（尝试创建 wgpu 适配器）
pub fn is_gpu_available() -> bool {
    lumino_gpu_synth::gpu::create_gpu_context().is_ok()
}

/// GPU 导出入口（决定两条入口各自保留的进度文案与错误文案）。
///
/// 两条入口的**进度百分比序列**与**错误文案**是历史契约，合并骨架时必须逐项保留：
/// - 内存模式：0.05 → 0.10 → **0.15 序列化** → 0.20 → 0.85 → 1.0；
/// - 流式模式：0.05 → 0.10 → 0.20 → 0.85 → 1.0（复用已读入字节，无序列化步骤）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GpuEntry {
    /// 内存模式：`MidiDocument` 序列化为内存 SMF 后渲染。
    InMemory,
    /// 流式模式：复用调用方已读入的 SMF 字节。
    Streaming,
}

/// 进度上报（无回调时静默）。
fn notify_progress(config: &AudioRenderConfig, msg: &str, pct: f64) {
    if let Some(ref cb) = config.progress_callback {
        cb(msg.to_string(), pct);
    }
}

/// 两条 GPU 入口共用的输入校验：音色库非空 → 编码器参数 → 音色库存在性 →
/// 扩展名与 SF2 RIFF 头。
///
/// 存在性提示文案两条入口不同（历史文案保留）；扩展名/RIFF 校验与 CPU 加载
/// 共用 [`crate::audio::event::validate_sf2_file`]。
fn validate_export_inputs(config: &AudioRenderConfig, entry: GpuEntry) -> ExportResult<()> {
    if config.soundfonts.is_empty() {
        return Err(ExportError::AudioWrite(
            tr!("未指定音色库文件，请先在 音色库(SF2) 中选择 .sf2 文件").into(),
        ));
    }
    // 校验编码器参数
    if let Err(msg) = config
        .audio_codec
        .validate(config.sample_rate, config.audio_bitrate)
    {
        return Err(ExportError::AudioWrite(msg));
    }
    // 检查音色库文件存在与格式（SFZ 会直接 panic，需前置拦截）
    let sf_path = &config.soundfonts[0];
    if !sf_path.exists() {
        return Err(ExportError::AudioWrite(match entry {
            GpuEntry::InMemory => trf!(
                "音色库文件不存在: {path}，请检查路径或重新选择",
                path = format!("{sf_path:?}")
            ),
            GpuEntry::Streaming => trf!("音色库文件不存在: {path}", path = format!("{sf_path:?}")),
        }));
    }
    crate::audio::event::validate_sf2_file(sf_path)
}

/// 两条 GPU 入口共用的渲染骨架（校验通过后的全部步骤）。
///
/// `prepare` 负责在「音色库已加载、渲染尚未开始」的同一位置产出 SMF 字节：
/// 内存模式在此序列化（对应 0.15 进度与空文档检查），流式模式直接复用调用方
/// 已读入的字节（`Cow::Borrowed`，不复制大文件）。
fn render_gpu_bytes<'a>(
    config: &AudioRenderConfig,
    entry: GpuEntry,
    prepare: impl FnOnce(&AudioRenderConfig) -> ExportResult<Cow<'a, [u8]>>,
) -> ExportResult<()> {
    use lumino_gpu_synth::GpuSynth;

    notify_progress(config, tr!("GPU 初始化中..."), 0.05);
    check_control(config)?;
    let synth_config = build_synth_config(config);
    // REND-019 #152：离线导出使用 offline 语义上下文（丢失只置本地标志、
    // 不触发实时 LGS 重建链路）
    let mut synth = GpuSynth::new_offline(synth_config).map_err(|e| match entry {
        GpuEntry::InMemory => ExportError::AudioWrite(trf!(
            "GPU 初始化失败（可能无可用 Vulkan/Metal 适配器）: {e}",
            e = e
        )),
        GpuEntry::Streaming => ExportError::AudioWrite(trf!("GPU 初始化失败: {e}", e = e)),
    })?;

    notify_progress(config, tr!("GPU 加载音色库..."), 0.10);
    check_control(config)?;
    let sf_path = &config.soundfonts[0];
    synth.load_soundfont(sf_path, 0, 0).map_err(|e| {
        ExportError::AudioWrite(trf!(
            "GPU 音色库加载失败 {sf_path}: {e}",
            sf_path = format!("{sf_path:?}"),
            e = e
        ))
    })?;
    // REF-LGS-020：与实时 LGS 一致，解析临时期已 drop，主动归还 mimalloc 空闲页。
    let rss_before = lumino_diagnostics::MemoryMonitor::global().current_rss();
    lumino_diagnostics::memtrace::purge_free_pages();
    let rss_after = lumino_diagnostics::MemoryMonitor::global().current_rss();
    tracing::info!(
        "GPU 导出: 音色库加载后回收空闲页 RSS {} MB -> {} MB",
        rss_before / (1024 * 1024),
        rss_after / (1024 * 1024)
    );

    let midi_bytes = prepare(config)?;

    notify_progress(
        config,
        match entry {
            GpuEntry::InMemory => tr!("GPU 渲染中（可能耗时，黑 MIDI 请耐心）..."),
            GpuEntry::Streaming => tr!("GPU 渲染中..."),
        },
        0.20,
    );
    check_control(config)?;
    // 渲染循环内的协作式暂停/中止检查点：GPU 渲染是长时间阻塞调用，
    // 没有它 UI 的"暂停/停止"要等整段渲染结束才生效。
    if let Some(ctrl) = config.control.clone() {
        synth.set_render_checkpoint(Some(std::sync::Arc::new(move || {
            ctrl.wait_if_paused();
            !ctrl.is_aborted()
        })));
    }
    attach_render_progress(&mut synth, config);
    // REND-019 #152：导出边界兜底——wgpu facade 在设备丢失竞态下可能 panic
    // （失效缓冲上的 map/unmap/write 校验失败）；catch 后转明确错误收场，
    // 杜绝导出线程静默死亡导致的 UI 卡死。
    let render_outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        synth.render_midi_bytes(&midi_bytes)
    }));
    match render_outcome {
        Ok(Ok(result)) => {
            check_control(config)?;

            notify_progress(config, tr!("GPU 写入输出..."), 0.85);
            // 通过 Sink 写入目标文件（支持 WAV/MP3/FLAC 等）
            write_gpu_result_to_sink(config, result.samples, result.sample_rate, result.channels)?;

            notify_progress(config, tr!("GPU 完成"), 1.0);
            Ok(())
        }
        Ok(Err(lumino_gpu_synth::SynthError::Cancelled)) => Err(ExportError::Aborted),
        Ok(Err(other)) => Err(ExportError::AudioWrite(trf!(
            "GPU 渲染失败: {other}",
            other = other
        ))),
        Err(_) => {
            tracing::error!("GPU 音频导出异常中断（设备丢失竞态，已兜底）");
            Err(ExportError::AudioWrite(
                tr!("GPU 渲染异常中断（设备丢失），请重试导出").into(),
            ))
        }
    }
}

/// 使用 GPU 后端从 MidiDocument 渲染到 Sink（内存模式）
pub fn render_audio_gpu_from_document(
    config: &AudioRenderConfig,
    doc: &MidiDocument,
) -> ExportResult<()> {
    // REND-002 #87 防御：直接调用方（example/测试）可能未预填端口布局，
    // 合成通道空间必须以文档实际端口为准（外层 `render_audio_from_document`
    // 已填，此处 `max` 幂等）。
    let mut config = config.clone();
    config.midi_max_port = config.midi_max_port.max(doc.max_port());
    let config = &config;

    check_control(config)?;
    validate_export_inputs(config, GpuEntry::InMemory)?;
    reject_port_soundfonts(config)?;

    render_gpu_bytes(config, GpuEntry::InMemory, |config| {
        notify_progress(config, tr!("GPU 序列化 MIDI（内存）..."), 0.15);
        check_control(config)?;
        // 空文档直接报错，交由上层回退到文件模式
        let total_notes: usize = doc.notes.iter().map(|v| v.len()).sum();
        if total_notes == 0 && doc.control_events.is_empty() {
            return Err(ExportError::AudioWrite(
                tr!("MIDI 文档中没有可渲染的事件（0 notes），请检查 MIDI 是否已加载").into(),
            ));
        }
        // EXP-002：SMF 序列化只发生在内存，直喂 GPU —— 全程无临时 MIDI 文件、无重复导出
        let export_data = build_export_data(doc, config);
        let midi_bytes = crate::midi::export_midi_to_bytes(&export_data)?;
        Ok(Cow::Owned(midi_bytes))
    })
}

/// 使用 GPU 后端从磁盘 MIDI **字节**渲染（流式模式，无 MidiDocument）
///
/// 2026-10-17（审计 §6.2）：入参从「文件路径」改为「已读入的 SMF 字节」。
/// 旧实现内部 `MidiFile::load(config.midi_path)` 会**再读一次磁盘**，
/// 而调用方（`render_loops::render_audio`）已经 mmap 过同一文件取端口/tempo
/// —— 同一次导出把同一个文件解析两遍。改为复用调用方已持有的字节后：
/// - 文件只读一次、只解析一次；
/// - 导出链路统一走 `GpuSynth::render_midi_bytes`（与内存模式同一个解析入口）。
pub fn render_audio_gpu_streaming(
    config: &AudioRenderConfig,
    midi_bytes: &[u8],
) -> ExportResult<()> {
    check_control(config)?;
    validate_export_inputs(config, GpuEntry::Streaming)?;
    reject_port_soundfonts(config)?;

    if !config.midi_path.exists() {
        return Err(ExportError::AudioWrite(trf!(
            "MIDI 文件不存在: {midi_path}",
            midi_path = format!("{:?}", config.midi_path)
        )));
    }
    // 防呆：调用方必须传入实际读到的字节（空字节视为未读取，避免静默渲染出静音）
    if midi_bytes.is_empty() {
        return Err(ExportError::AudioWrite(
            tr!("MIDI 文件内容为空，无法渲染").into(),
        ));
    }

    // 复用调用方已 mmap 的字节：不复制大文件。
    render_gpu_bytes(config, GpuEntry::Streaming, |_| {
        Ok(Cow::Borrowed(midi_bytes))
    })
}

/// 将 GPU 渲染结果写入 Sink（处理声道数、净化与限幅）
fn write_gpu_result_to_sink(
    config: &AudioRenderConfig,
    mut samples: Vec<f32>,
    sample_rate: u32,
    channels: u32,
) -> ExportResult<()> {
    // GPU 输出采样率应与 config 一致（SynthConfig 已按 config 构造），若不一致则告警
    if sample_rate != config.sample_rate {
        tracing::warn!(
            "GPU 渲染采样率 {} 与配置 {} 不一致，以渲染结果为准",
            sample_rate,
            config.sample_rate
        );
    }
    // 通道数校验（DEBT-04 #121：Mono 请求改为写前真降混，不再静默交错写出）
    let expected_ch = config.channels.channel_count() as u32;
    let needs_downmix = expected_ch == 1 && channels == 2;
    if channels != expected_ch && !needs_downmix {
        tracing::warn!("GPU 渲染声道 {} 与配置 {} 不一致", channels, expected_ch);
    }

    // DEBT-07 #124：与 CPU 导出口径对齐——写 sink 前净化非有限样本（按静音），
    // 并按用户开关应用同一 AudioLimiter。旧实现原样写 WAV：GPU 后端勾选
    // "限幅器"静默无效，且 NaN/Inf 会直接落盘。
    let (bad, _) = crate::audio::event::processor::purify_non_finite(&mut samples);
    if bad > 0 {
        tracing::warn!("GPU 导出：净化 {bad} 个非有限样本（NaN/Inf → 静音）");
    }
    let mut limiter = if config.apply_limiter {
        Some(crate::audio::limiter::AudioLimiter::new(
            sample_rate,
            expected_ch as u16,
            0.95,
        ))
    } else {
        None
    };

    let mut sink = create_output_sink(config)?;

    // 分块写入，避免单次过大；进度从 0.85 映射到 1.0
    const CHUNK_FRAMES: usize = 4096;
    let ch = channels as usize;
    let mut offset = 0;
    while offset < samples.len() {
        check_control(config)?;
        let end = (offset + CHUNK_FRAMES * ch).min(samples.len());
        if needs_downmix {
            // 真降混：mono = 0.5 * (L + R)（分块，避免整曲临时副本）
            let mut mono = Vec::with_capacity((end - offset) / 2);
            downmix_stereo_to_mono(&samples[offset..end], &mut mono);
            if let Some(limiter) = limiter.as_mut() {
                limiter.process(&mut mono);
            }
            sink.write_samples(&mono)?;
        } else {
            let chunk = &mut samples[offset..end];
            if let Some(limiter) = limiter.as_mut() {
                limiter.process(chunk);
            }
            sink.write_samples(chunk)?;
        }
        offset = end;
        // 进度回调（按样本进度估算 0.85→1.0）
        if let Some(ref cb) = config.progress_callback {
            let inner = offset as f64 / samples.len().max(1) as f64;
            let pct = 0.85 + inner * 0.15;
            cb(
                trf!("GPU 写入 {pct}%", pct = format!("{:.1}", inner * 100.0)),
                pct,
            );
        }
    }
    sink.finalize()?;
    Ok(())
}

/// 立体声交错 → 单声道真降混：`mono = 0.5 * (L + R)`（DEBT-04 #121）。
///
/// 供写 sink 前调用；分块调用避免整曲临时副本。
pub(crate) fn downmix_stereo_to_mono(stereo: &[f32], out: &mut Vec<f32>) {
    out.clear();
    out.reserve(stereo.len() / 2);
    for pair in stereo.as_chunks::<2>().0 {
        out.push(0.5 * (pair[0] + pair[1]));
    }
}

/// 供调用方查询 GPU 后端是否可用
pub fn gpu_backend_available() -> bool {
    is_gpu_available()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn config_with_soundfont(path: PathBuf) -> AudioRenderConfig {
        AudioRenderConfig {
            soundfonts: vec![path],
            ..Default::default()
        }
    }

    /// 内存模式保留「请检查路径或重新选择」提示（历史文案）。
    #[test]
    fn memory_entry_keeps_path_hint_for_missing_soundfont() {
        let config = config_with_soundfont(PathBuf::from("definitely_missing.sf2"));
        let err = validate_export_inputs(&config, GpuEntry::InMemory)
            .expect_err("不存在的音色库必须被拒绝");
        let msg = err.to_string();
        assert!(msg.contains("音色库文件不存在"), "{msg}");
        assert!(msg.contains("请检查路径或重新选择"), "{msg}");
    }

    /// 流式模式只给路径，不带额外提示（历史文案）。
    #[test]
    fn streaming_entry_keeps_plain_missing_soundfont_error() {
        let config = config_with_soundfont(PathBuf::from("definitely_missing.sf2"));
        let err = validate_export_inputs(&config, GpuEntry::Streaming)
            .expect_err("不存在的音色库必须被拒绝");
        let msg = err.to_string();
        assert!(msg.contains("音色库文件不存在"), "{msg}");
        assert!(!msg.contains("请检查路径"), "{msg}");
    }

    /// 空音色库列表的错误两条入口一致。
    #[test]
    fn empty_soundfont_list_error_is_shared() {
        let config = AudioRenderConfig::default();
        let memory = validate_export_inputs(&config, GpuEntry::InMemory)
            .expect_err("空音色库必须被拒绝")
            .to_string();
        let streaming = validate_export_inputs(&config, GpuEntry::Streaming)
            .expect_err("空音色库必须被拒绝")
            .to_string();
        assert_eq!(memory, streaming);
        assert!(memory.contains("未指定音色库文件"), "{memory}");
    }

    /// 非 .sf2/.sfz 扩展名被统一 helper 拒绝（两条入口同文案）。
    #[test]
    fn unsupported_extension_is_rejected_for_both_entries() {
        let dir = tempfile::tempdir().expect("创建临时目录失败");
        let path = dir.path().join("sound.txt");
        std::fs::write(&path, b"not a soundfont").expect("写入夹具失败");
        for entry in [GpuEntry::InMemory, GpuEntry::Streaming] {
            let config = config_with_soundfont(path.clone());
            let msg = validate_export_inputs(&config, entry)
                .expect_err("非法扩展名必须被拒绝")
                .to_string();
            assert!(msg.contains("仅支持 .sf2/.sfz"), "{msg}");
        }
    }

    /// 假 SF2（RIFF 头不符）被统一 helper 拒绝。
    #[test]
    fn non_riff_sf2_is_rejected() {
        let dir = tempfile::tempdir().expect("创建临时目录失败");
        let path = dir.path().join("broken.sf2");
        std::fs::write(&path, b"NOPE1234").expect("写入夹具失败");
        let config = config_with_soundfont(path);
        let msg = validate_export_inputs(&config, GpuEntry::InMemory)
            .expect_err("非 RIFF 头必须被拒绝")
            .to_string();
        assert!(msg.contains("头应为 RIFF"), "{msg}");
    }

    /// DEBT-04 #121：Mono 导出必须是真降混（0.5*(L+R)），不是丢掉右声道。
    #[test]
    fn downmix_averages_both_channels() {
        let stereo = [1.0f32, -1.0, 0.5, 0.25, 0.0, 1.0];
        let mut mono = Vec::new();
        downmix_stereo_to_mono(&stereo, &mut mono);
        assert_eq!(mono.len(), 3);
        assert!((mono[0] - 0.0).abs() < 1e-6, "L+R 反相应抵消");
        assert!((mono[1] - 0.375).abs() < 1e-6);
        assert!((mono[2] - 0.5).abs() < 1e-6);
    }

    /// 小切片（分块边界）仍正确。
    #[test]
    fn downmix_handles_small_slices() {
        let mut mono = Vec::new();
        downmix_stereo_to_mono(&[0.25, 0.75], &mut mono);
        assert_eq!(mono, vec![0.5]);
    }
}
