//! 计数器模式 CPU 帧渲染
//!
//! 参考 Zenith-MIDI NoteCountRender（`Render.cs`）与 fmr NoteCounter（`Renderer.cs`）：
//! - 黑色背景（fmr 用 `FillRectangle(Black)` 清屏）
//! - 统计数值 + 模板替换（Zenith 全套占位符，见 `counter_template.rs`）
//! - 六种对齐方式（Zenith `Alignments`：TopLeft/TopRight/BottomLeft/BottomRight/
//!   TopSpread/BottomSpread），对齐布局见 `counter_frame_layout.rs`
//! - 白色前景文本（fmr 用 `DrawString(text, White)`），字号可配置
//!
//! 本模式不需要卷帘/键盘/标尺，仅绘制变化的数据文本。

use lumino_message::events::window::video::CounterAlignment;
use lumino_midi_loader::MidiDocument;

use super::counter_font::CounterFontRenderer;
use super::counter_frame_layout::draw_aligned_text;
use super::counter_stats::{CounterRenderConfig, CounterStats};
use super::counter_template::{TemplateContext, render_template};
use super::waterfall_frame::fill_bgra_black;

/// 单帧渲染输出。
pub struct CounterFrameOutput {
    /// 渲染到画面的文本（已替换占位符）
    pub text: String,
    /// CSV 行（启用 CSV 导出时由调用方写入文件）
    pub csv_line: Option<String>,
}

/// 绘制一个计数器帧（BGRA 像素，in-place 修改）。
///
/// 返回渲染文本与可选的 CSV 行；统计状态 `stats` 每帧推进一次。
/// `renderer` 为字体渲染器（TTF 后端内置 glyph 缓存，跨帧复用）。
pub struct CounterFrameInput<'a> {
    pub frame: &'a mut [u8],
    pub frame_width: u32,
    pub frame_height: u32,
    pub document: &'a MidiDocument,
    pub tick: u32,
    pub ppq: u32,
    pub fps: u32,
    pub duration_secs: f64,
    pub config: &'a CounterRenderConfig,
    pub stats: &'a mut CounterStats,
    pub renderer: &'a mut CounterFontRenderer,
    /// 是否整帧清黑一次（EXP-008 #160）：首次使用的帧缓冲 / 分辨率变化时为 true；
    /// 复用缓冲时为 false，仅清文本行带并保留带外黑底。
    pub full_clear: bool,
}

/// 只清黑当前对齐方向上的文本行带（高度 = `band_lines × line_height`，夹在帧高内）。
///
/// 六种对齐的文本都落在顶部或底部：TopLeft / TopRight / TopSpread 在顶部，其余在底部；
/// 行带高度取模板与渲染文本的最大行数，覆盖旧帧与当前帧所有可能行位置，防文本变短残留。
fn clear_text_band(
    frame: &mut [u8],
    frame_width: u32,
    frame_height: u32,
    band_lines: u32,
    line_height: u32,
    alignment: CounterAlignment,
) {
    let fw = frame_width as usize;
    let fh = frame_height as usize;
    let row_bytes = fw.saturating_mul(4);
    let Some(frame_bytes) = fh.checked_mul(row_bytes) else {
        fill_bgra_black(frame);
        return;
    };
    if fw == 0 || fh == 0 || frame.len() != frame_bytes {
        // 尺寸异常 / 调用方传入非常规帧切片：退回整帧清黑，保持旧入口语义。
        fill_bgra_black(frame);
        return;
    }
    let band_rows = (band_lines as usize)
        .saturating_mul(line_height as usize)
        .min(fh);
    let top_aligned = matches!(
        alignment,
        CounterAlignment::TopLeft | CounterAlignment::TopRight | CounterAlignment::TopSpread
    );
    let start_row = if top_aligned { 0 } else { fh - band_rows };
    let start = start_row * row_bytes;
    let end = start + band_rows * row_bytes;
    fill_bgra_black(&mut frame[start..end]);
}

pub fn render_counter_frame(input: CounterFrameInput<'_>) -> CounterFrameOutput {
    let CounterFrameInput {
        frame,
        frame_width,
        frame_height,
        document,
        tick,
        ppq,
        fps,
        duration_secs,
        config,
        stats,
        renderer,
        full_clear,
    } = input;
    stats.advance(document, tick, fps);

    let ctx = TemplateContext {
        config,
        stats,
        document,
        tick,
        ppq,
        fps,
        duration_secs,
    };
    let text = render_template(&ctx);
    let csv_line = if config.save_csv && !config.csv_output.as_os_str().is_empty() {
        Some(render_template(&TemplateContext {
            config: &CounterRenderConfig {
                text: config.csv_format.clone(),
                ..config.clone()
            },
            stats,
            document,
            tick,
            ppq,
            fps,
            duration_secs,
        }))
    } else {
        None
    };

    // 黑色背景（fmr：FillRectangle(Black)）× EXP-008 #160：
    // 首次使用缓冲时整帧清黑；之后只清对齐方向上的文本行带（行高 × 模板最大行数），
    // 带外黑底保持不变，与旧「每帧整帧清屏」输出逐字节一致。
    let template_lines = config.text.split('\n').count().max(1) as u32;
    let rendered_lines = text.split('\n').count().max(1) as u32;
    let band_lines = template_lines.max(rendered_lines);
    crate::profiling::tracy_zone!("app.cf.fill", {
        if full_clear || frame_width == 0 || frame_height == 0 {
            fill_bgra_black(frame);
        } else {
            clear_text_band(
                frame,
                frame_width,
                frame_height,
                band_lines,
                renderer.line_height(),
                config.alignment,
            );
        }
    });
    if frame_width == 0 || frame_height == 0 || text.is_empty() {
        return CounterFrameOutput { text, csv_line };
    }

    // 白色前景（fmr：DrawString(text, White)），BGRA 白 = [255, 255, 255, 255]
    const WHITE: [u8; 4] = [255, 255, 255, 255];
    crate::profiling::tracy_zone!("app.cf.text", {
        draw_aligned_text(
            frame,
            frame_width,
            frame_height,
            &text,
            config,
            renderer,
            WHITE,
        );
    });

    CounterFrameOutput { text, csv_line }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lumino_message::events::window::video::{CounterAlignment, CounterSeparator};
    use lumino_midi_loader::{NoteEvent, TrackManager};

    fn make_doc() -> MidiDocument {
        let notes = [(0u32, 480u32, 60u8), (480, 960, 62), (960, 1920, 64)];
        let mut list: Vec<NoteEvent> = notes
            .iter()
            .map(|&(s, e, k)| NoteEvent::new(s, e, k, 100, 0))
            .collect();
        list.sort_unstable_by_key(|n| n.start_tick);
        MidiDocument {
            notes: vec![lumino_midi_loader::ChunkedList::from_sorted(list)],
            tempo_changes: vec![(0, 120.0)],
            time_signatures: vec![(0, 4, 4)],
            key_signatures: vec![(0, 0, false)],
            control_events: lumino_midi_loader::ChunkedList::new(),
            lyrics: vec![],
            markers: vec![],
            text_events: vec![],
            sys_ex: vec![],
            track_names: vec![Some("T1".into())],
            total_ticks: 1920,
            track_count: 1,
            tracks: TrackManager::new(1),
            division: 480,
            track_ports: vec![],
            track_max_end_ticks: vec![],
        }
    }

    fn test_config() -> CounterRenderConfig {
        CounterRenderConfig {
            text: "Notes: {nc} / {tn}".to_string(),
            alignment: CounterAlignment::TopLeft,
            font_size: 14,
            font: lumino_message::events::window::video::CounterFont::Bitmap,
            separator: CounterSeparator::Nothing,
            padding_zeroes: false,
            bpm_int_pad: 3,
            bpm_dec_pad: 2,
            note_count_pad: 5,
            polyphony_pad: 3,
            nps_pad: 3,
            ticks_pad: 5,
            bars_pad: 3,
            frames_pad: 5,
            save_csv: false,
            csv_output: std::path::PathBuf::new(),
            csv_format: String::new(),
        }
    }

    /// 帧渲染：黑底 + 文本像素出现；统计推进生效
    #[test]
    fn test_render_counter_frame_basic() {
        let doc = make_doc();
        let config = test_config();
        let mut stats = CounterStats::default();
        stats.reset(&doc);

        let mut frame = vec![0u8; 200 * 40 * 4];
        let mut renderer =
            CounterFontRenderer::new(&config.font, config.font_size).expect("渲染器");
        let out = render_counter_frame(CounterFrameInput {
            frame: &mut frame,
            frame_width: 200,
            frame_height: 40,
            document: &doc,
            tick: 480,
            ppq: 480,
            fps: 60,
            duration_secs: 2.0,
            config: &config,
            stats: &mut stats,
            renderer: &mut renderer,
            full_clear: true,
        });
        // tick=480：0/480 两个音符已开始；test_config 未启用补零
        assert!(out.text.contains("Notes: 2 / 3"), "out={}", out.text);
        assert!(out.csv_line.is_none(), "未启用 CSV 时不应输出行");

        // 背景为黑色（取远离文本的右下角像素）
        let corner = ((39 * 200 + 199) * 4) as usize;
        assert_eq!(&frame[corner..corner + 4], &[0, 0, 0, 255]);
        // 文本像素存在（白色）
        assert!(frame.as_chunks::<4>().0.contains(&[255, 255, 255, 255]));
        // 统计推进
        assert_eq!(stats.frames, 1);
        assert_eq!(stats.note_count, 2);
    }

    /// CSV：启用时输出 csv_format 替换行
    #[test]
    fn test_render_counter_frame_csv() {
        let doc = make_doc();
        let mut config = test_config();
        config.save_csv = true;
        config.csv_output = std::path::PathBuf::from("out.csv");
        config.csv_format = "{nc},{nps}".to_string();

        let mut stats = CounterStats::default();
        stats.reset(&doc);
        let mut frame = vec![0u8; 200 * 40 * 4];
        let mut renderer =
            CounterFontRenderer::new(&config.font, config.font_size).expect("渲染器");
        let out = render_counter_frame(CounterFrameInput {
            frame: &mut frame,
            frame_width: 200,
            frame_height: 40,
            document: &doc,
            tick: 480,
            ppq: 480,
            fps: 60,
            duration_secs: 2.0,
            config: &config,
            stats: &mut stats,
            renderer: &mut renderer,
            full_clear: true,
        });
        let line = out.csv_line.expect("启用 CSV 应输出行");
        // 未补零：nc=2, nps=2
        assert_eq!(line, "2,2", "line={line}");
    }

    /// 对齐：TopRight 与 TopLeft 首行文本像素位置不同
    #[test]
    fn test_alignment_top_right_moves_text() {
        let doc = make_doc();
        let mut stats = CounterStats::default();
        stats.reset(&doc);

        // TopLeft
        let mut config = test_config();
        config.alignment = CounterAlignment::TopLeft;
        let mut frame_l = vec![0u8; 200 * 40 * 4];
        let mut renderer =
            CounterFontRenderer::new(&config.font, config.font_size).expect("渲染器");
        render_counter_frame(CounterFrameInput {
            frame: &mut frame_l,
            frame_width: 200,
            frame_height: 40,
            document: &doc,
            tick: 480,
            ppq: 480,
            fps: 60,
            duration_secs: 2.0,
            config: &config,
            stats: &mut stats,
            renderer: &mut renderer,
            full_clear: true,
        });

        // TopRight
        let mut frame_r = vec![0u8; 200 * 40 * 4];
        config.alignment = CounterAlignment::TopRight;
        render_counter_frame(CounterFrameInput {
            frame: &mut frame_r,
            frame_width: 200,
            frame_height: 40,
            document: &doc,
            tick: 480,
            ppq: 480,
            fps: 60,
            duration_secs: 2.0,
            config: &config,
            stats: &mut stats,
            renderer: &mut renderer,
            full_clear: true,
        });

        // 右上对齐：右侧区域应有像素，左上区域无
        assert!(
            frame_r[0..4] == [0, 0, 0, 255] || frame_r[0..4] == [0, 0, 0, 0],
            "右上对齐时左上角应为背景"
        );
        let right_has_pixel = (0..8).any(|y| {
            let idx = (y * 200 + 190) * 4;
            frame_r[idx..idx + 4] == [255, 255, 255, 255]
        });
        assert!(right_has_pixel, "右上对齐时右侧应有文本像素");
    }

    fn make_doc_with_notes(count: u32) -> MidiDocument {
        let notes: Vec<NoteEvent> = (0..count)
            .map(|_| NoteEvent::new(0, 10, 60, 100, 0))
            .collect();
        let mut doc = make_doc();
        doc.notes = vec![lumino_midi_loader::ChunkedList::from_sorted(notes)];
        doc
    }

    /// 测试辅助：固定 200×48、tick 0 渲染一帧。
    fn render_text_frame(
        frame: &mut [u8],
        doc: &MidiDocument,
        cfg: &CounterRenderConfig,
        stats: &mut CounterStats,
        renderer: &mut CounterFontRenderer,
        full_clear: bool,
    ) {
        render_counter_frame(CounterFrameInput {
            frame,
            frame_width: 200,
            frame_height: 48,
            document: doc,
            tick: 0,
            ppq: 480,
            fps: 60,
            duration_secs: 2.0,
            config: cfg,
            stats,
            renderer,
            full_clear,
        });
    }

    /// EXP-008 #160：六种对齐下复用缓冲只清行带，长文本→短文本切换后必须与
    /// 全新缓冲整帧清黑的参考帧逐字节一致（旧字无残留、带外黑底不丢）。
    #[test]
    fn test_counter_band_clear_matches_full_clear_without_residual() {
        let alignments = [
            CounterAlignment::TopLeft,
            CounterAlignment::TopRight,
            CounterAlignment::BottomLeft,
            CounterAlignment::BottomRight,
            CounterAlignment::TopSpread,
            CounterAlignment::BottomSpread,
        ];
        let doc_long = make_doc_with_notes(10_000);
        let doc_short = make_doc_with_notes(7);
        for alignment in alignments {
            let mut cfg = test_config();
            cfg.alignment = alignment;
            cfg.text = "Notes {tn}\nLine2 {nc}".to_string();
            let mut renderer = CounterFontRenderer::new(&cfg.font, cfg.font_size).expect("渲染器");
            let mut reused = vec![0u8; 200 * 48 * 4];
            let mut stats_long = CounterStats::default();
            stats_long.reset(&doc_long);
            render_text_frame(
                &mut reused,
                &doc_long,
                &cfg,
                &mut stats_long,
                &mut renderer,
                true,
            );

            let mut stats_short = CounterStats::default();
            stats_short.reset(&doc_short);
            render_text_frame(
                &mut reused,
                &doc_short,
                &cfg,
                &mut stats_short,
                &mut renderer,
                false,
            );

            let mut reference = vec![0u8; 200 * 48 * 4];
            let mut stats_ref = CounterStats::default();
            stats_ref.reset(&doc_short);
            render_text_frame(
                &mut reference,
                &doc_short,
                &cfg,
                &mut stats_ref,
                &mut renderer,
                true,
            );
            assert_eq!(
                reused, reference,
                "对齐 {alignment:?}：复用缓冲行带清除后应与整帧清黑逐字节一致"
            );
        }
    }

    /// 空文本 / 空文档不 panic
    #[test]
    fn test_render_counter_frame_edge() {
        let doc = make_doc();
        let mut config = test_config();
        config.text = String::new();
        let mut stats = CounterStats::default();
        stats.reset(&doc);
        let mut frame = vec![0u8; 64 * 64 * 4];
        let mut renderer =
            CounterFontRenderer::new(&config.font, config.font_size).expect("渲染器");
        let out = render_counter_frame(CounterFrameInput {
            frame: &mut frame,
            frame_width: 64,
            frame_height: 64,
            document: &doc,
            tick: 0,
            ppq: 480,
            fps: 60,
            duration_secs: 2.0,
            config: &config,
            stats: &mut stats,
            renderer: &mut renderer,
            full_clear: true,
        });
        assert!(out.text.is_empty());
    }

    /// TTF 字体渲染中文模板端到端（系统微软雅黑；跳过条件：无系统字体）
    #[test]
    fn test_render_counter_frame_chinese_ttf() {
        let msyh = std::path::Path::new("C:\\Windows\\Fonts\\msyh.ttc");
        if !msyh.is_file() {
            eprintln!("跳过：系统缺少 msyh.ttc");
            return;
        }
        let doc = make_doc();
        let mut config = test_config();
        config.text = "音符: {nc} / {tn}".to_string();
        config.font = lumino_message::events::window::video::CounterFont::System {
            family: "微软雅黑".to_string(),
        };
        let mut stats = CounterStats::default();
        stats.reset(&doc);

        let mut frame = vec![0u8; 200 * 40 * 4];
        let mut renderer =
            CounterFontRenderer::new(&config.font, config.font_size).expect("渲染器");
        let out = render_counter_frame(CounterFrameInput {
            frame: &mut frame,
            frame_width: 200,
            frame_height: 40,
            document: &doc,
            tick: 480,
            ppq: 480,
            fps: 60,
            duration_secs: 2.0,
            config: &config,
            stats: &mut stats,
            renderer: &mut renderer,
            full_clear: true,
        });
        assert!(out.text.contains("音符: 2 / 3"), "out={}", out.text);
        // 中文模板渲染后应有非零前景像素
        assert!(
            frame.as_chunks::<4>().0.iter().any(|p| p[0] > 0),
            "TTF 渲染中文应有像素"
        );
    }

    /// TTF 字体文件不存在：渲染器构造失败（调用方回退）
    #[test]
    fn test_renderer_invalid_font_fails() {
        let missing = std::env::temp_dir().join("__lumino_no_such_font_9f3a.ttf");
        let res = CounterFontRenderer::new(
            &lumino_message::events::window::video::CounterFont::File {
                path: missing.to_string_lossy().to_string(),
            },
            40,
        );
        assert!(res.is_err(), "无效字体路径应报错");
    }
}
