//! LGS (GPU) 后端异步初始化
//!
//! 从 `midi_manager.rs` 零逻辑变更拆分而来。

use super::*;
use lumino_core::storage::config::{LGS_AUTO_MAX_VOICES, LGS_SAMPLE_RATE_FOLLOW_DEVICE};
use lumino_core::{tr, trf};

impl MidiManager {
    /// 启动 LGS (GPU) 异步初始化。
    ///
    /// 返回 `true` = 软件后端初始化路径已接管（调用方**不要**回退 System）；
    /// 返回 `false` = 提前 bail（无音色库/文件缺失），调用方应立即回退 System。
    /// 返工 #149：软件后端在途期间启动路径不触碰 System(WinMM)。
    pub(super) fn start_lgs_async_init(&mut self, ui_config: &UiConfig) -> bool {
        if matches!(self.pending_init, Some(PendingInit::Lgs(_))) {
            // 已在进行中：路径已接管，调用方不得回退 System
            return true;
        }

        if ui_config.soundfont_path.is_empty() {
            tracing::warn!("LGS (GPU) 异步初始化: 音色库路径未设置");
            // #127 问题1：不得静默降级——生成可见提示（Runner 每帧写入状态栏）。
            self.pending_backend_notice = Some(
                tr!("LGS 未生效：未设置音色库，当前使用 System 后端；请在设置中加载音色库（.sf2/.sfz）")
                    .to_string(),
            );
            return false;
        }

        let path = PathBuf::from(&ui_config.soundfont_path);
        if !path.exists() {
            tracing::warn!("LGS (GPU) 异步初始化: 音色库文件不存在: {:?}", path);
            self.pending_backend_notice = Some(trf!(
                "LGS 未生效：音色库文件不存在（{path}），当前使用 System 后端",
                path = path.display()
            ));
            return false;
        }

        tracing::info!("LGS (GPU): 启动后台初始化...");

        let (tx, rx) = channel();
        self.pending_init = Some(PendingInit::Lgs(rx));

        // REND-002：把当前文档期望的端口布局带入异步初始化（初始化期间可能尚未
        // 装载文档，装载后由 apply_midi_port_layout 再对齐）。
        let desired_midi_max_port = self.desired_midi_max_port;
        self.spawned_midi_max_port = desired_midi_max_port;

        let ui_config_clone = ui_config.clone();
        std::thread::spawn(move || {
            tracing::info!("LGS (GPU): 后台线程开始初始化");

            let lgs_result = Self::init_lgs_blocking(&ui_config_clone, desired_midi_max_port);

            match &lgs_result {
                Ok(_) => tracing::info!("LGS (GPU): 后台初始化成功"),
                Err(e) => tracing::warn!("LGS (GPU): 后台初始化失败: {}", e),
            }

            let init_result = match lgs_result {
                Ok((api, output)) => LgsInitResult::Success { api, output },
                Err(e) => LgsInitResult::Failed(e),
            };

            let _ = tx.send(init_result);
        });

        true
    }

    /// 阻塞式初始化 LGS (GPU)（用于后台线程）
    fn init_lgs_blocking(ui_config: &UiConfig, midi_max_port: u8) -> MidiInitResult {
        use lumino_midi_io::ApiKind;

        let path = PathBuf::from(&ui_config.soundfont_path);
        let api_kind = ApiKind::Lgs {
            soundfont_path: path,
            sample_rate: resolve_lgs_sample_rate(ui_config),
            block_size: ui_config.lgs_block_size,
            max_voices_per_key: ui_config.lgs_max_voices_per_key,
            // REND-016 #139：全局复音上限透传（None = 自动 16384）
            max_voices: resolve_lgs_max_voices(ui_config.lgs_global_voice_limit),
            // REND-016 #139：防爆闸（发送端软 NPS 闸）开关
            soft_nps_gate: ui_config.lgs_soft_nps_gate,
            use_sinc: ui_config.lgs_use_sinc,
            velocity_filter_threshold: ui_config.lgs_velocity_filter_threshold,
            audio_output_device: ui_config.audio_output_device.clone(),
            // REND-002：文档端口布局（0 = 单端口/16 通道）
            midi_max_port,
        };

        let api = lumino_midi_io::new_api(&api_kind).map_err(|e| {
            trf!(
                "初始化 LGS (GPU) MIDI API 失败: {e}",
                e = format!("{:?}", e)
            )
        })?;

        if let Some(version) = api.version() {
            tracing::info!("LGS (GPU): 音频后端已初始化 (version: {})", version);
        }

        let outputs = api
            .outputs()
            .map_err(|e| trf!("获取 LGS (GPU) 输出设备失败: {e}", e = format!("{:?}", e)))?;

        let output = outputs
            .first()
            .ok_or(tr!("未找到可用的 LGS (GPU) MIDI 输出设备"))?;

        let conn = api
            .open_output(output.id)
            .map_err(|e| trf!("打开 LGS (GPU) 输出连接失败: {e}", e = format!("{:?}", e)))?;

        Ok((api, conn))
    }
}

/// AUD-003：解析 LGS 内部渲染采样率。
///
/// `0` = 跟随输出设备的默认采样率；探测失败回退 48000。`SynthConfig::validate`
/// 拒绝 0，因此必须在进入引擎前解析。
fn resolve_lgs_sample_rate(ui_config: &UiConfig) -> u32 {
    if ui_config.lgs_sample_rate != LGS_SAMPLE_RATE_FOLLOW_DEVICE {
        return ui_config.lgs_sample_rate;
    }
    match lumino_midi_io::audio_devices::default_output_sample_rate(
        ui_config.audio_output_device.as_deref(),
    ) {
        Some(rate) => {
            tracing::info!("LGS (GPU): 跟随设备采样率 = {rate} Hz");
            rate
        }
        None => {
            tracing::warn!("LGS (GPU): 无法探测输出设备采样率，回退 48000 Hz");
            48_000
        }
    }
}

/// REND-016 #139：解析 LGS 全局复音上限。
///
/// 配置 `None` = 自动（[`LGS_AUTO_MAX_VOICES`] = 16384）；显式值夹紧到
/// [64, 1_000_000]（上限与 GPU `SynthConfig::validate` 一致，防止手改配置
/// 产生无效值导致 GPU 初始化失败）。
fn resolve_lgs_max_voices(configured: Option<usize>) -> usize {
    configured
        .unwrap_or(LGS_AUTO_MAX_VOICES)
        .clamp(64, 1_000_000)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// REND-016 #139：自动 / 显式 / 越界三种配置的解析口径。
    #[test]
    fn test_resolve_lgs_max_voices_covers_auto_and_clamp() {
        assert_eq!(resolve_lgs_max_voices(None), LGS_AUTO_MAX_VOICES);
        assert_eq!(resolve_lgs_max_voices(Some(8192)), 8192);
        assert_eq!(
            resolve_lgs_max_voices(Some(0)),
            64,
            "0 视为非法下界，夹紧到 64"
        );
        assert_eq!(
            resolve_lgs_max_voices(Some(usize::MAX)),
            1_000_000,
            "上限对齐 SynthConfig::validate"
        );
    }

    /// AUD-003：显式档位原样透传，不被设备探测覆盖。
    #[test]
    fn test_resolve_lgs_sample_rate_passes_explicit_value() {
        let config = UiConfig {
            lgs_sample_rate: 96_000,
            ..UiConfig::default()
        };
        assert_eq!(resolve_lgs_sample_rate(&config), 96_000);
    }

    /// AUD-003：跟随设备必须解析为合法采样率；无设备时回退 48000，绝不把 0 交给引擎。
    #[test]
    fn test_resolve_lgs_sample_rate_follow_device_is_non_zero() {
        let config = UiConfig {
            lgs_sample_rate: LGS_SAMPLE_RATE_FOLLOW_DEVICE,
            ..UiConfig::default()
        };
        let rate = resolve_lgs_sample_rate(&config);
        assert!(rate > 0, "跟随设备必须解析为合法采样率，实际 {rate}");
    }
}
