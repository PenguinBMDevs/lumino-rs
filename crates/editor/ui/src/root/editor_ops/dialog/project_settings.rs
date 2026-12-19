//! 工程设置对话框数据管理

use lumino_core::tr;
use lumino_midi_model::multi_port::PortSoundfontMap;

use crate::root::Root;

/// 工程设置对话框的只读数据源（从 `Root` 读出，供多窗口对话框填充）。
///
/// 不复用 [`ProjectSettingsDialogData`]：音符总量与端口音色映射由对话框窗口
/// 单独注入，数据源只负责工程元数据，避免把 UI 展示字段带进读取路径。
#[derive(Debug, Clone, Default)]
pub struct ProjectSettingsSnapshot {
    /// 项目标题
    pub title: String,
    /// 速度（BPM）
    pub tempo: String,
    /// 版权信息
    pub copyright: String,
    /// 作者
    pub author: String,
    /// 创建时间显示文本
    pub created_display: String,
    /// 累计编辑时长（秒）
    pub total_editing_time_seconds: f64,
    /// 拍号变化列表 (tick, 分子, 分母)
    pub time_signatures: Vec<(u32, u8, u8)>,
    /// 启用通道 10（DRAW-032）：区域着色色号上限 15 → 16
    pub use10: bool,
}

/// 工程设置对话框数据包（消除 `set_project_settings_data` 的 8 个参数）
#[derive(Debug, Clone, Default)]
pub struct ProjectSettingsDialogData {
    /// 项目标题
    pub title: String,
    /// 速度（BPM）
    pub tempo: String,
    /// 版权信息
    pub copyright: String,
    /// 作者
    pub author: String,
    /// 创建时间显示文本
    pub created_display: String,
    /// 累计编辑时长（秒）
    pub total_editing_time_seconds: f64,
    /// 音符总量（UI-015；只读展示）
    pub note_count: usize,
    /// 音符总量显示位置（UI-015；两位置互斥）
    pub note_count_display: lumino_core::storage::config::NoteCountDisplay,
    /// 拍号变化列表 (tick, 分子, 分母)
    pub time_signatures: Vec<(u32, u8, u8)>,
    /// 启用通道 10（DRAW-032）：区域着色色号上限 15 → 16
    pub use10: bool,
    /// 端口音色库映射（REND-005；仅用于对话框内摘要展示与「编辑…」入口）
    pub port_soundfonts: PortSoundfontMap,
}

impl Root {
    /// 重置工程设置对话框状态到默认值。
    ///
    /// 工程设置（标题/作者/版权/BPM/拍号）属于工程级数据，关闭工程、
    /// 新建工程或加载新文件时必须重置，防止旧工程数据残留在
    /// 程序全局状态中（修复：关闭工程后工程设置面板仍显示旧工程数据）。
    pub fn reset_project_settings(&mut self) {
        self.state.dialogs.project_settings_dialog.reset();
        // 工程级「启用通道 10」同样属于工程数据：关闭/新建工程必须归零，
        // 否则上一工程的色号上限会污染下一工程的生成结果。
        self.editor.editor_state.use10 = false;
        // 图片转 MIDI 参数（DRAW-030）同属工程数据：重置到默认，
        // 打开工程时再由 `apply_loaded_project_metadata` 回填。
        self.right_sidebar.config = crate::right_sidebar::I2mConfig::default();
        // REND-005：端口音色库映射同属工程数据，关闭/新建工程必须归零，
        // 否则上一工程的覆盖会污染下一工程的实时/导出结果。
        self.port_soundfonts = lumino_midi_model::multi_port::PortSoundfontMap::default();
    }

    /// 回填从已加载 `.lmpj` 工程文件恢复的作者与版权。
    ///
    /// 加载工程时 `reset_project_settings` 会清空对话框状态；本方法在重置之后
    /// 调用，将磁盘元数据中的作者/版权写入对话框状态，使关闭工程后再次打开
    /// 工程设置面板仍能看到之前保存的值（修复：版权/作者保存后重新打开显示空白）。
    pub fn apply_loaded_project_metadata(
        &mut self,
        author: String,
        copyright: String,
        use10: bool,
        i2m: Option<lumino_core::I2mSettings>,
    ) {
        self.state.dialogs.project_settings_dialog.author = author;
        self.state.dialogs.project_settings_dialog.copyright = copyright;
        self.state.dialogs.project_settings_dialog.use10 = use10;
        // 生成侧读的是编辑器状态，必须同步，否则「保存了但生成不变」
        self.editor.editor_state.use10 = use10;
        // DRAW-030：图片转 MIDI 参数随工程恢复；旧工程无该段时保持默认
        if let Some(settings) = i2m {
            self.right_sidebar.config = crate::right_sidebar::I2mConfig::from_settings(&settings);
        }
    }

    /// 轻量更新音符总量（UI-015：工程设置对话框打开期间同步刷新）。
    ///
    /// 返回是否有变化——调用方据此决定是否请求对话框重绘（避免每帧无效重绘）。
    pub fn set_project_settings_note_count(&mut self, count: usize) -> bool {
        let state = &mut self.state.dialogs.project_settings_dialog;
        if state.note_count == count {
            return false;
        }
        state.note_count = count;
        true
    }

    /// 设置工程设置对话框数据
    pub fn set_project_settings_data(&mut self, data: ProjectSettingsDialogData) {
        self.state.dialogs.project_settings_dialog.title = data.title;
        self.state.dialogs.project_settings_dialog.tempo = data.tempo;
        self.state.dialogs.project_settings_dialog.copyright = data.copyright;
        self.state.dialogs.project_settings_dialog.author = data.author;
        self.state.dialogs.project_settings_dialog.created_display = data.created_display;
        self.state
            .dialogs
            .project_settings_dialog
            .total_editing_time_seconds = data.total_editing_time_seconds;
        self.state.dialogs.project_settings_dialog.note_count = data.note_count;
        self.state
            .dialogs
            .project_settings_dialog
            .note_count_display = data.note_count_display;
        let (numerator, denominator) = data
            .time_signatures
            .first()
            .map(|(_, n, d)| (*n, *d))
            .unwrap_or((4, 4));
        self.state
            .dialogs
            .project_settings_dialog
            .time_signature_numerator = numerator.to_string();
        self.state
            .dialogs
            .project_settings_dialog
            .time_signature_denominator = denominator.to_string();
        self.state.dialogs.project_settings_dialog.use10 = data.use10;
        // REND-005：对话框是独立 Root，映射快照由 Runner 注入；摘要/入口据此展示
        self.port_soundfonts = data.port_soundfonts;
    }

    /// 应用工程设置到主窗口
    pub fn apply_project_settings(
        &mut self,
        title: String,
        tempo: f64,
        copyright: String,
        author: String,
        time_signatures: Vec<(u32, u8, u8)>,
        use10: bool,
    ) {
        tracing::info!(
            "应用工程设置: 标题={}, BPM={}, 版权={}, 作者={}, 拍号变化数={}",
            title,
            tempo,
            copyright,
            author,
            time_signatures.len()
        );

        // 持久化标题、版权和作者
        self.state.dialogs.project_settings_dialog.title = title.clone();
        self.state.dialogs.project_settings_dialog.copyright = copyright;
        self.state.dialogs.project_settings_dialog.author = author;
        self.state.dialogs.project_settings_dialog.tempo = format!("{:.0}", tempo);
        // DRAW-032：工程级「启用通道 10」由对话框确认后写入生成侧
        self.state.dialogs.project_settings_dialog.use10 = use10;
        self.editor.editor_state.use10 = use10;

        // 同步到编辑器 tempo 数据（用户编辑的源，同时同步 document.tempo_changes）
        //
        // 重要：工程设置里的 BPM 只代表**初始速度**（tick 0），不能把整条
        // 变速轨压成一个点——否则用户只改标题/作者再点确定，导入的多次变速
        // 就会全部丢失（导出音频随之变成恒速）。
        let mut tempo_points: Vec<crate::editor::editor_state::TempoPoint> = self
            .editor
            .editor_state
            .data
            .tempo_points
            .iter()
            .filter(|point| point.tick > 0.0)
            .copied()
            .collect();
        tempo_points.insert(
            0,
            crate::editor::editor_state::TempoPoint {
                tick: 0.0,
                bpm: tempo,
            },
        );
        let tempo_micros: Vec<(u32, u32)> = tempo_points
            .iter()
            .map(|point| {
                (
                    point.tick.max(0.0) as u32,
                    lumino_midi_loader::bpm_to_tempo(point.bpm),
                )
            })
            .collect();
        self.editor.editor_state.data.set_tempo_points(tempo_points);

        // 同步拍号变化到编辑器数据（经统一入口，同时同步 document.time_signatures）
        //
        // 同样只更新 tick 0 的拍号，保留后续拍号变化；不能整体替换。
        let (numerator, denominator) = time_signatures
            .iter()
            .find(|(tick, _, _)| *tick == 0)
            .map(|(_, n, d)| (*n, *d))
            .or_else(|| time_signatures.first().map(|(_, n, d)| (*n, *d)))
            .unwrap_or((4, 4));
        let mut merged_time_signatures: Vec<(u32, u8, u8)> = self
            .editor
            .editor_state
            .data
            .time_signatures
            .iter()
            .copied()
            .filter(|(tick, _, _)| *tick > 0)
            .collect();
        merged_time_signatures.insert(0, (0, numerator, denominator));
        merged_time_signatures.sort_by_key(|(tick, _, _)| *tick);
        self.editor
            .editor_state
            .data
            .set_time_signatures(merged_time_signatures);
        // 拍号变化可能影响网格，清空相关缓存

        // 同步到播放管理器：必须下发完整变速轨，而不是单点 BPM。
        self.load_tempo_changes(tempo_micros);
    }

    /// 当前工程级图片转 MIDI 参数（保存 `.lmpj` / 云保存时写入 metadata）
    pub fn get_project_i2m_config(&self) -> lumino_core::I2mSettings {
        self.right_sidebar.config.to_settings()
    }

    /// 已保存的项目标题（不含「无标题」回退，用于对话框窗口标题）
    pub fn get_project_settings_title(&self) -> String {
        self.state.dialogs.project_settings_dialog.title.clone()
    }

    /// 当前工程的作者（工程设置对话框填写，保存 LMPJ/素材时写入 metadata）
    pub fn get_project_author(&self) -> String {
        self.state.dialogs.project_settings_dialog.author.clone()
    }

    /// 当前工程的版权信息（工程设置对话框填写）
    pub fn get_project_copyright(&self) -> String {
        self.state.dialogs.project_settings_dialog.copyright.clone()
    }

    /// 工程级「启用通道 10」（DRAW-032）
    ///
    /// 以编辑器状态为唯一权威源（生成侧实时读取同一字段）。
    pub fn get_project_use10(&self) -> bool {
        self.editor.editor_state.use10
    }

    /// 获取当前项目设置数据（用于填充工程设置对话框）
    pub fn get_project_settings_data(&self) -> ProjectSettingsSnapshot {
        let dialog = &self.state.dialogs.project_settings_dialog;
        // 从编辑器 tempo_points 读取当前 BPM（反映工程设置和指挥轨道编辑的变更）
        let tempo = self
            .editor
            .editor_state
            .data
            .tempo_points
            .first()
            .map(|tp| format!("{:.1}", tp.bpm))
            .unwrap_or_else(|| dialog.tempo.clone());
        let created_display = dialog.created_display.clone();
        let editing_time = dialog.total_editing_time_seconds;
        let time_signatures = self.editor.editor_state.data.time_signatures.clone();

        // 从 MIDI 文档获取标题和版权（如果有）
        // 2026-08 单一权威源：以 EditorData.document 是否存在判断（midi_state 不再持有）。
        let (title, copyright) = if self.editor.editor_state.data.document.is_some() {
            // 尝试从文件名获取标题
            let title = if dialog.title.is_empty() {
                // 使用默认标题
                tr!("无标题").to_string()
            } else {
                dialog.title.clone()
            };
            (title, dialog.copyright.clone())
        } else {
            (dialog.title.clone(), dialog.copyright.clone())
        };

        ProjectSettingsSnapshot {
            title,
            tempo,
            copyright,
            author: dialog.author.clone(),
            created_display,
            total_editing_time_seconds: editing_time,
            time_signatures,
            use10: self.editor.editor_state.use10,
        }
    }
}
