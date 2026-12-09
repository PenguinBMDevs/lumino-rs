//! 视频导出面板处理器
//!
//! 事件分发逻辑集中在 `handle_video_export`，辅助函数见 `helpers` 子模块。

mod helpers;

use helpers::*;

use lumino_core::{tr, trf};

use crate::message::{Message, VideoExportAction};
use crate::root::Root;
use crate::root::file_dialog::PathDialogTask;
use crate::state::root_state::VideoExportOverlayState;
use crate::toast::ToastLevel;
use crate::util::parse_uint;

use super::DialogHandler;

impl DialogHandler {
    pub(super) fn handle_video_export(
        &self,
        root: &mut Root,
        action: VideoExportAction,
    ) -> Option<Message> {
        use VideoExportAction as V;
        match action {
            V::OpenPanel | V::ClosePanel => self.video_export_panel(root, action),
            V::StartExport => self.video_export_start(root),
            V::CancelExport | V::ForceFinish | V::DismissOverlay => {
                self.video_export_overlay(root, action)
            }
            V::ContainerChanged(_)
            | V::CodecChanged(_)
            | V::BackendChanged(_)
            | V::QualityChanged(_)
            | V::WidthChanged(_)
            | V::HeightChanged(_)
            | V::RenderModeChanged(_)
            | V::MidiConsoleBackendChanged(_)
            | V::WaterfallSpeedChanged(_)
            | V::FpsChanged(_)
            | V::OutputPathChanged(_)
            | V::MidiPathChanged(_) => self.video_export_basic(root, action),
            V::MiditrailViewModeChanged(_)
            | V::MiditrailNormalSpeedChanged(_)
            | V::MiditrailTopSpeedChanged(_)
            | V::MiditrailZFarChanged(_)
            | V::Miditrail3DNotesChanged(_) => self.video_export_miditrail(root, action),
            V::CounterTextChanged(_)
            | V::CounterAlignmentChanged(_)
            | V::CounterFontSizeChanged(_)
            | V::CounterFontModeChanged(_)
            | V::CounterFontFamilyChanged(_)
            | V::CounterFontPathChanged(_)
            | V::CounterBrowseFont
            | V::CounterUseCommasChanged(_)
            | V::CounterPaddingZeroesChanged(_)
            | V::CounterSaveCsvChanged(_)
            | V::CounterCsvPathChanged(_)
            | V::CounterCsvFormatChanged(_)
            | V::CounterPadChanged { .. }
            | V::CounterResetPadding
            | V::CounterLoadTemplate(_)
            | V::CounterResetText
            | V::CounterBrowseCsv => self.video_export_counter(root, action),
            V::DataCurveNumberChanged { .. }
            | V::DataCurveBoolChanged { .. }
            | V::DataCurveTextChanged { .. }
            | V::DataCurveFontSizeChanged(_)
            | V::DataCurveFontModeChanged(_)
            | V::DataCurveBrowseFont => self.video_export_data_curve(root, action),
            V::BrowseOutput | V::BrowseMidi => self.video_export_browse(root, action),
            V::UpdateProgress { .. }
            | V::ExportCompleted
            | V::ExportFailed(_)
            | V::UpdatePreviewFrame { .. } => self.video_export_progress(root, action),
        }
        None
    }

    /// 打开 / 关闭视频导出面板。
    fn video_export_panel(&self, root: &mut Root, action: VideoExportAction) {
        use VideoExportAction as V;
        match action {
            V::OpenPanel => {
                // CPU 洋葱皮后端：视频导出逐帧渲染依赖 GPU 表面纹理，入口即拒绝。
                // 拦截必须在写 `video_export_visible`/`route` 之前（否则面板会先亮起来）。
                if root.cpu_entry_blocked(tr!("CPU 洋葱皮后端不支持视频导出")) {
                    return;
                }
                root.sidebar.video_export_visible = true;
                root.sidebar.route = crate::sidebar::Route::VideoExport;
            }
            V::ClosePanel => {
                root.sidebar.video_export_visible = false;
                // 出口守卫（与音频导出一致）：GPU 回工程走带（历史行为）；
                // CPU 下走带已被入口闸禁用 → 回钢琴卷帘。当前 CPU 下打不开本面板，
                // 这里防的是未来/时序绕过（例如切后端时面板恰好还没关）。
                root.exit_rendering_panel();
            }
            _ => {}
        }
    }

    /// 开始导出：入口守卫 + 数据源判定 + 状态初始化 + 配置下发。
    fn video_export_start(&self, root: &mut Root) {
        // CPU 洋葱皮后端：不置 `Exporting` 状态、不发导出事件（面板/对话框同源）。
        // 主窗口 Root 的 `hires.backend` 与运行时真源一致；独立视频导出对话框
        // 的 Root 取 UiConfig（可能滞后），最终兜底在 Runner 的
        // `handle_start_video_export` 入口。
        if root.cpu_entry_blocked(tr!("CPU 洋葱皮后端不支持视频导出")) {
            return;
        }
        // 输出路径是硬性前提：空串会让 ffmpeg 以 `Error opening output file .`
        // （code -22）退出，而帧生成线程已经白跑一轮。入口拦截并明确提示；
        // 不置 Exporting 状态（否则面板会显示一个注定失败的进度覆盖层）。
        if root
            .state
            .dialogs
            .video_export_dialog
            .basic
            .output_path
            .trim()
            .is_empty()
        {
            root.toast
                .push(ToastLevel::Warning, tr!("请先选择视频输出路径"));
            return;
        }
        // 内存模式优先：从 EditorData.document 克隆快照（ChunkedList Arc 共享）；
        // 否则若指定了 MIDI 路径，进入流式读取模式。
        let document = root
            .editor
            .editor_state
            .data
            .document
            .as_ref()
            .map(|doc| std::sync::Arc::new(doc.clone()));
        let midi_source = {
            let st = &root.state.dialogs.video_export_dialog;
            if document.is_some() {
                tracing::info!("视频导出使用内存 MidiDocument（零拷贝模式）");
                tr!("内存模式").to_string()
            } else if !st.basic.midi_path.is_empty() {
                tracing::info!("视频导出使用 MIDI 文件流式读取: {}", st.basic.midi_path);
                tr!("流式读取").to_string()
            } else {
                tracing::warn!("视频导出未配置 MIDI 数据源");
                tr!("未配置").to_string()
            }
        };

        // 设置导出中状态
        root.state.dialogs.video_export_dialog.basic.overlay = VideoExportOverlayState::Exporting;
        // 清掉上一次导出的尾帧，避免新导出首帧到达前显示陈旧画面。
        root.state.dialogs.video_export_dialog.basic.preview_frame = None;
        root.state.dialogs.video_export_dialog.basic.progress = 0.0;
        root.state.dialogs.video_export_dialog.basic.status_message =
            trf!("正在初始化... [{source}]", source = midi_source);
        root.state.dialogs.video_export_dialog.basic.current_frame = 0;
        root.state.dialogs.video_export_dialog.basic.total_frames = 0;
        root.state.dialogs.video_export_dialog.basic.render_fps = 0.0;

        let st = &root.state.dialogs.video_export_dialog;
        let video_config = build_video_config(
            st,
            root.editor.editor_state.view.ppq,
            root.editor.editor_state.view.visible_key_count,
        );
        let ev = crate::event::window::Event::start_video_export(video_config, document);
        crate::event::emit(crate::event::Event::Window(ev));
    }

    /// 取消 / 强制完成 / 关闭进度覆盖层。
    fn video_export_overlay(&self, root: &mut Root, action: VideoExportAction) {
        use VideoExportAction as V;
        match action {
            V::CancelExport => {
                reset_video_export_overlay(root);
                // 通知 Runner 取消导出（关闭对话框 → 设置取消标志 → 后台线程退出）
                crate::event::emit(crate::event::Event::Window(
                    crate::event::window::Event::close_video_export_dialog(),
                ));
            }
            V::ForceFinish => {
                let st = &root.state.dialogs.video_export_dialog;
                root.state.dialogs.video_export_dialog.basic.overlay =
                    VideoExportOverlayState::Completed {
                        total_frames: st.basic.total_frames,
                        elapsed_secs: st.basic.elapsed_secs,
                        avg_fps: st.basic.render_fps,
                    };
            }
            V::DismissOverlay => {
                reset_video_export_overlay(root);
            }
            _ => {}
        }
    }

    /// 基础参数：容器 / 编码 / 分辨率 / 帧率 / 路径。
    fn video_export_basic(&self, root: &mut Root, action: VideoExportAction) {
        use VideoExportAction as V;
        match action {
            V::ContainerChanged(v) => {
                root.state.dialogs.video_export_dialog.basic.container = v;
            }
            V::CodecChanged(v) => {
                root.state.dialogs.video_export_dialog.basic.codec = v;
            }
            V::BackendChanged(v) => {
                root.state.dialogs.video_export_dialog.basic.backend = v;
            }
            V::QualityChanged(v) => {
                root.state.dialogs.video_export_dialog.basic.quality = v;
            }
            V::WidthChanged(v) => {
                if let Some(w) = parse_uint(&v) {
                    root.state.dialogs.video_export_dialog.basic.width = w;
                }
            }
            V::HeightChanged(v) => {
                if let Some(h) = parse_uint(&v) {
                    root.state.dialogs.video_export_dialog.basic.height = h;
                }
            }
            V::RenderModeChanged(v) => {
                root.state.dialogs.video_export_dialog.basic.render_mode = v;
            }
            V::MidiConsoleBackendChanged(v) => {
                root.state
                    .dialogs
                    .video_export_dialog
                    .basic
                    .midi_console_backend = v;
            }
            V::WaterfallSpeedChanged(v) => {
                root.state.dialogs.video_export_dialog.basic.waterfall_speed = v;
            }
            V::FpsChanged(v) => {
                root.state.dialogs.video_export_dialog.basic.fps = v;
            }
            V::OutputPathChanged(v) => {
                root.state.dialogs.video_export_dialog.basic.output_path = v;
            }
            V::MidiPathChanged(v) => {
                root.state.dialogs.video_export_dialog.basic.midi_path = v;
            }
            _ => {}
        }
    }

    /// Miditrail 视图参数。
    fn video_export_miditrail(&self, root: &mut Root, action: VideoExportAction) {
        use VideoExportAction as V;
        match action {
            V::MiditrailViewModeChanged(v) => {
                // 仅接受 Normal/Top，非预期值回退 Normal（防两套设置污染）。
                root.state.dialogs.video_export_dialog.miditrail.view_mode = match v.as_str() {
                    "Top" => "Top".to_string(),
                    _ => "Normal".to_string(),
                };
            }
            V::MiditrailNormalSpeedChanged(v) => {
                root.state
                    .dialogs
                    .video_export_dialog
                    .miditrail
                    .normal_speed = v;
            }
            V::MiditrailTopSpeedChanged(v) => {
                root.state.dialogs.video_export_dialog.miditrail.top_speed = v;
            }
            V::MiditrailZFarChanged(v) => {
                root.state.dialogs.video_export_dialog.miditrail.z_far = v;
            }
            V::Miditrail3DNotesChanged(v) => {
                root.state.dialogs.video_export_dialog.miditrail.notes_3d = v;
            }
            _ => {}
        }
    }

    /// 计数器：文本 / 字体 / CSV / 补零模板。
    fn video_export_counter(&self, root: &mut Root, action: VideoExportAction) {
        use VideoExportAction as V;
        match action {
            V::CounterTextChanged(text) => {
                let st = &mut root.state.dialogs.video_export_dialog;
                st.counter.text = text;
            }
            V::CounterAlignmentChanged(v) => {
                root.state.dialogs.video_export_dialog.counter.alignment = v;
            }
            V::CounterFontSizeChanged(v) => {
                root.state.dialogs.video_export_dialog.counter.font_size = v.clamp(7, 512);
            }
            V::CounterFontModeChanged(v) => {
                root.state.dialogs.video_export_dialog.counter.font_mode = v;
            }
            V::CounterFontFamilyChanged(v) => {
                root.state.dialogs.video_export_dialog.counter.font_family = v;
            }
            V::CounterFontPathChanged(v) => {
                root.state.dialogs.video_export_dialog.counter.font_path = v;
            }
            V::CounterBrowseFont => {
                // 浏览字体文件（TTF/OTF/TTC）：后台线程打开对话框（防 UI 冻结）
                root.request_path_dialog(PathDialogTask::VideoCounterFont, || {
                    lumino_platform::dialog::FileDialog::new()
                        .add_filter(tr!("字体文件"), &["ttf", "otf", "ttc"])
                        .pick_file()
                });
            }
            V::CounterUseCommasChanged(v) => {
                root.state.dialogs.video_export_dialog.counter.use_commas = v;
            }
            V::CounterPaddingZeroesChanged(v) => {
                root.state
                    .dialogs
                    .video_export_dialog
                    .counter
                    .padding_zeroes = v;
            }
            V::CounterSaveCsvChanged(v) => {
                root.state.dialogs.video_export_dialog.counter.save_csv = v;
            }
            V::CounterCsvPathChanged(v) => {
                root.state.dialogs.video_export_dialog.counter.csv_output = v;
            }
            V::CounterCsvFormatChanged(v) => {
                root.state.dialogs.video_export_dialog.counter.csv_format = v;
            }
            V::CounterPadChanged { field, value } => {
                let st = &mut root.state.dialogs.video_export_dialog;
                match field.as_str() {
                    "bpm_int" => st.counter.bpm_int_pad = value,
                    "bpm_dec" => st.counter.bpm_dec_pad = value.min(12),
                    "nc" => st.counter.note_count_pad = value,
                    "plph" => st.counter.polyphony_pad = value,
                    "nps" => st.counter.nps_pad = value,
                    "ticks" => st.counter.ticks_pad = value,
                    "bars" => st.counter.bars_pad = value,
                    "frames" => st.counter.frames_pad = value,
                    _ => {}
                }
            }
            V::CounterResetPadding => {
                let st = &mut root.state.dialogs.video_export_dialog;
                st.counter.bpm_int_pad = 3;
                st.counter.bpm_dec_pad = 2;
                st.counter.note_count_pad = 5;
                st.counter.polyphony_pad = 3;
                st.counter.nps_pad = 3;
                st.counter.ticks_pad = 5;
                st.counter.bars_pad = 3;
                st.counter.frames_pad = 5;
            }
            V::CounterLoadTemplate(name) => {
                let st = &mut root.state.dialogs.video_export_dialog;
                let template = match name.as_str() {
                    "full" => crate::state::root_state::COUNTER_FULL_TEXT,
                    _ => crate::state::root_state::COUNTER_DEFAULT_TEXT,
                };
                st.counter.text = template.to_string();
            }
            V::CounterResetText => {
                let st = &mut root.state.dialogs.video_export_dialog;
                st.counter.text = crate::state::root_state::COUNTER_DEFAULT_TEXT.to_string();
            }
            V::CounterBrowseCsv => {
                root.request_path_dialog(PathDialogTask::VideoCounterCsv, || {
                    lumino_platform::dialog::FileDialog::new()
                        .set_file_name("notecounter.csv")
                        .add_filter(tr!("CSV 数据文件"), &["csv"])
                        .save_file()
                });
            }
            _ => {}
        }
    }

    /// 数据曲线：数值 / 开关 / 文本 / 字体。
    fn video_export_data_curve(&self, root: &mut Root, action: VideoExportAction) {
        use VideoExportAction as V;
        match action {
            V::DataCurveNumberChanged { field, value } => {
                let st = &mut root.state.dialogs.video_export_dialog;
                match field.as_str() {
                    "graph_duration" => st.data_curve.graph_duration = fmt_num(value, 2),
                    "zoom_smoothness" => st.data_curve.zoom_smoothness = fmt_num(value, 2),
                    "graph_smoothness" => st.data_curve.graph_smoothness = fmt_num(value, 0),
                    "padding_mul" => st.data_curve.padding_mul = fmt_num(value, 2),
                    "line_thickness" => st.data_curve.line_thickness = fmt_num(value, 0),
                    "bar_thickness" => st.data_curve.bar_thickness = fmt_num(value, 0),
                    "text_x_offset" => st.data_curve.text_x_offset = fmt_num(value, 0),
                    "text_y_offset" => st.data_curve.text_y_offset = fmt_num(value, 0),
                    "milestone_scale_mul" => st.data_curve.milestone_scale_mul = fmt_num(value, 2),
                    "abbreviate_digits" => st.data_curve.abbreviate_digits = fmt_num(value, 0),
                    _ => {}
                }
            }
            V::DataCurveBoolChanged { field, value } => {
                let st = &mut root.state.dialogs.video_export_dialog;
                match field.as_str() {
                    "abbreviate" => st.data_curve.abbreviate = value,
                    "show_text" => st.data_curve.show_text = value,
                    "show_bars" => st.data_curve.show_bars = value,
                    _ => {}
                }
            }
            V::DataCurveTextChanged { field, value } => {
                let st = &mut root.state.dialogs.video_export_dialog;
                match field.as_str() {
                    "metric" => st.data_curve.metric = value,
                    "bg_color" => st.data_curve.bg_color = value,
                    "line_color" => st.data_curve.line_color = value,
                    "text_color" => st.data_curve.text_color = value,
                    "bar_color" => st.data_curve.bar_color = value,
                    "font_family" => st.data_curve.font_family = value,
                    "font_path" => st.data_curve.font_path = value,
                    _ => {}
                }
            }
            V::DataCurveFontSizeChanged(v) => {
                root.state.dialogs.video_export_dialog.data_curve.font_size = v.clamp(7, 256);
            }
            V::DataCurveFontModeChanged(v) => {
                root.state.dialogs.video_export_dialog.data_curve.font_mode = v;
            }
            V::DataCurveBrowseFont => {
                root.request_path_dialog(PathDialogTask::VideoDataCurveFont, || {
                    lumino_platform::dialog::FileDialog::new()
                        .add_filter(tr!("字体文件"), &["ttf", "otf", "ttc"])
                        .pick_file()
                });
            }
            _ => {}
        }
    }

    /// 文件选择：输出视频 / MIDI 源。
    fn video_export_browse(&self, root: &mut Root, action: VideoExportAction) {
        use VideoExportAction as V;
        match action {
            V::BrowseOutput => {
                let st = &root.state.dialogs.video_export_dialog;
                let container = st.basic.container.clone();
                let ext = container.to_lowercase();
                let default_name = format!("output.{ext}");
                root.request_path_dialog(PathDialogTask::VideoExportOutput, move || {
                    lumino_platform::dialog::FileDialog::new()
                        .set_file_name(&default_name)
                        .add_filter(&container, &[ext.as_str()])
                        .save_file()
                });
            }
            V::BrowseMidi => {
                root.request_path_dialog(PathDialogTask::VideoExportMidi, || {
                    lumino_platform::dialog::FileDialog::new()
                        .add_filter(tr!("音乐文件"), &["mid", "midi", "lmpj"])
                        .add_filter(tr!("MIDI 文件"), &["mid", "midi"])
                        .add_filter(tr!("Lumino 项目"), &["lmpj"])
                        .add_filter(tr!("所有文件"), &["*"])
                        .pick_file()
                });
            }
            _ => {}
        }
    }

    /// 进度 / 完成 / 失败 / 预览帧。
    fn video_export_progress(&self, root: &mut Root, action: VideoExportAction) {
        use VideoExportAction as V;
        match action {
            V::UpdateProgress {
                message,
                progress,
                current_frame,
                total_frames,
                fps,
            } => {
                let st = &mut root.state.dialogs.video_export_dialog;
                st.basic.status_message = message;
                st.basic.progress = progress;
                st.basic.current_frame = current_frame;
                st.basic.total_frames = total_frames;
                st.basic.render_fps = fps;
            }
            V::ExportCompleted => {
                // 由 Runner 回调设置具体字段，此处不处理
            }
            V::ExportFailed(err) => {
                root.state.dialogs.video_export_dialog.basic.overlay =
                    VideoExportOverlayState::Error(err);
            }
            V::UpdatePreviewFrame { .. } => {
                // 由 Host 直接处理，此处不需要
            }
            _ => {}
        }
    }
}
