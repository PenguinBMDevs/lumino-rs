//! 文字工具状态（文本框 + 输入文字 + 采样模式）
//!
//! 文字工具在钢琴卷帘上拉出一个文本框（Y 向精度 = key 范围，X 向 = 音符精度范围），
//! 用户输入文字后，按两种采样模式之一把字形占位转换为音符：
//! - `Normal`：逐格点生成音符，长度 = 音符精度（网格采样；曲线工具已改为
//!   蜘蛛网式逐音高行解析，文字工具尚未对齐）；
//! - `KeyRangeMerged`：每个 key 行内连续的墨水采样点合并为一个音符
//!   （颜料桶填充式实心区，任意空隙断开，不合并本应分开的笔画）。

/// 文字工具采样模式
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TextToolMode {
    /// 正常采样：逐格点生成音符，长度 = 音符精度（网格采样）
    #[default]
    Normal,
    /// key 范围单文字单个音符采样：每个 key 行内连续墨水合并为一个音符
    KeyRangeMerged,
}

impl TextToolMode {
    /// 是否「按 key 行合并连续采样点」模式
    pub fn is_merged(&self) -> bool {
        matches!(self, TextToolMode::KeyRangeMerged)
    }
}

/// 文字工具状态
#[derive(Debug, Clone, Default)]
pub struct TextToolState {
    /// 排版路径：默认 LegacyBox，保持现有像素行为
    pub layout_mode: lumino_core::TextLayoutMode,
    /// 参数化排版参数（LegacyBox 下不参与渲染）
    pub params: lumino_core::TextParams,
    /// 框起点 tick（绘制时记录的精确值，确认时吸附音符精度）
    pub start_tick: f32,
    /// 框当前/终点 tick（绘制中实时更新）
    pub end_tick: f32,
    /// 框起点 key（绘制时记录的精确值，确认时吸附 key 线）
    pub start_key: u16,
    /// 框当前/终点 key
    pub end_key: u16,
    /// 是否已拉出框（进入编辑/预览态）
    pub active: bool,
    /// 是否正在文字输入（画布上显示 TextInput 覆盖层）
    pub editing: bool,
    /// 输入的文字
    pub text: String,
    /// 采样模式
    pub mode: TextToolMode,
    /// 字体家族默认值（UI-023 起**不再参与渲染**：渲染源是 `params.font`，
    /// 本字段仅保留默认值与旧调用兼容）
    pub font_family: &'static str,
    /// 拖拽移动文本框时记录的抓取点（鼠标 tick / key 浮点），None 表示非移动中
    pub drag_grab: Option<(f32, f32)>,
    /// 拖拽移动开始时的原始框边界（start_tick, end_tick, start_key, end_key）
    pub drag_origin: Option<(f32, f32, u16, u16)>,
}

impl TextToolState {
    /// 创建带默认字体（微软雅黑，支持中文）的状态
    pub fn new() -> Self {
        Self {
            font_family: "Microsoft YaHei",
            params: lumino_core::TextParams::default(),
            ..Default::default()
        }
    }

    /// 清空文本框/输入会话，但保留用户刚调好的参数与排版模式
    pub fn reset(&mut self) {
        let params = self.params.clone();
        let layout_mode = self.layout_mode;
        let font_family = self.font_family;
        *self = Self::new();
        self.params = params;
        self.layout_mode = layout_mode;
        self.font_family = font_family;
    }

    /// 设置输入框文字（仅在文本框激活时生效）
    pub fn set_text(&mut self, text: String) {
        if self.active {
            self.text = text;
        }
    }

    /// 写入排版参数并**自动切到 Parametric**
    ///
    /// 自动切换是既有行为：面板 Mode 行即时显示当前路径，用户看得见，不算静默。
    pub fn set_params(&mut self, params: lumino_core::TextParams) {
        self.params = params;
        self.layout_mode = lumino_core::TextLayoutMode::Parametric;
    }

    /// 显式切换排版路径 LegacyBox / Parametric
    pub fn set_layout_mode(&mut self, mode: lumino_core::TextLayoutMode) {
        self.layout_mode = mode;
    }

    /// 参数面板 Reset：恢复默认排版参数，保留当前字体与排版模式
    ///
    /// 字体是面板 Font 行的显式选择，重置参数不该顺带换字体；排版模式是独立控件。
    pub fn reset_params(&mut self) {
        let font = self.params.font.clone();
        self.params = lumino_core::TextParams {
            font,
            ..lumino_core::TextParams::default()
        };
    }

    /// 切换采样模式（正常 / key 范围合并）
    pub fn toggle_mode(&mut self) {
        self.mode = if self.mode.is_merged() {
            TextToolMode::Normal
        } else {
            TextToolMode::KeyRangeMerged
        };
    }

    /// 仅收敛**未完成的输入/拖动会话**（收起输入焦点、结束文本框拖动），
    /// 保留文本框几何与已输入文字
    ///
    /// 供切换工具时调用：文本框与文字是用户的成果，不因切换工具被丢弃
    /// （见 `EditorState::set_tool`）；停在 `active && !editing` 是可恢复态——
    /// 切回文字工具后点击框内会重新进入输入（见 `handle_text_tool_pressed`）。
    pub fn cancel_interaction(&mut self) {
        self.editing = false;
        self.drag_grab = None;
        self.drag_origin = None;
    }

    /// 从拖拽矩形设置框（精确坐标，确认时再吸附）
    pub fn set_drag(&mut self, start_tick: f32, end_tick: f32, start_key: u16, end_key: u16) {
        self.start_tick = start_tick;
        self.end_tick = end_tick;
        self.start_key = start_key;
        self.end_key = end_key;
    }

    /// 确认拉框后进入编辑态：吸附到网格并清空文字
    pub fn begin_editing(&mut self, snap: f32) {
        let (tick_lo, tick_hi) = self.normalized_ticks();
        self.start_tick = (tick_lo / snap).round() * snap;
        self.end_tick = (tick_hi / snap).round() * snap;
        if self.end_tick <= self.start_tick {
            self.end_tick = self.start_tick + snap;
        }
        let (key_lo, key_hi) = self.normalized_keys();
        self.start_key = key_lo;
        self.end_key = key_hi;
        self.active = true;
        self.editing = true;
        self.text.clear();
    }

    /// 规范化后的 (tick_min, tick_max)
    pub fn normalized_ticks(&self) -> (f32, f32) {
        (
            self.start_tick.min(self.end_tick),
            self.start_tick.max(self.end_tick),
        )
    }

    /// 规范化后的 (key_min, key_max)
    pub fn normalized_keys(&self) -> (u16, u16) {
        if self.start_key <= self.end_key {
            (self.start_key, self.end_key)
        } else {
            (self.end_key, self.start_key)
        }
    }

    /// 框宽对应的采样列数（**横向卷帘**语义：X 向 = 音符精度 → 时间格数）
    ///
    /// 只回答"框内有多少格"；**列挂到哪个逻辑轴**由 `ui-editor` 的
    /// `GlyphGrid::from_state` 决定——纵向卷帘会把它当作**音高**格数（列→key）。
    pub fn cols(&self, snap: f32) -> usize {
        let (lo, hi) = self.normalized_ticks();
        let snap = snap.max(1.0);
        ((hi - lo) / snap).round().max(1.0) as usize
    }

    /// 框高对应的 key 行数（**横向卷帘**语义：Y 向 = key 范围 → 音高格数）
    ///
    /// 纵向卷帘下它被当作**时间**格数使用（见 `GlyphGrid::from_state`）。
    pub fn rows(&self) -> usize {
        let (lo, hi) = self.normalized_keys();
        (hi - lo + 1) as usize
    }

    /// 当前框是否含有可采样的内容
    pub fn has_content(&self) -> bool {
        self.active && !self.text.is_empty()
    }

    /// 是否正在拖拽移动文本框
    pub fn is_dragging(&self) -> bool {
        self.drag_grab.is_some()
    }

    /// 开始拖拽移动：记录抓取点与当前框原始边界
    pub fn begin_move(&mut self, grab_tick: f32, grab_key: f32) {
        self.drag_origin = Some((self.start_tick, self.end_tick, self.start_key, self.end_key));
        self.drag_grab = Some((grab_tick, grab_key));
    }

    /// 结束拖拽移动（释放时调用，清除临时状态）
    pub fn end_move(&mut self) {
        self.drag_grab = None;
        self.drag_origin = None;
    }

    /// 按当前鼠标位置平移文本框：X 向按音符精度、Y 向按 key 行吸附，
    /// 框尺寸保持不变（整体平移）。tick 下限 0，key 限制在 0..=255。
    pub fn move_to(&mut self, cur_tick: f32, cur_key: f32, snap: f32) {
        let Some((g_tick, g_key)) = self.drag_grab else {
            return;
        };
        let Some((o_st, o_et, o_sk, o_ek)) = self.drag_origin else {
            return;
        };
        let snap = snap.max(1.0);
        let d_tick = ((cur_tick - g_tick) / snap).round() * snap;
        let d_key = (cur_key - g_key).round() as i32;
        let width = o_et - o_st;
        let new_start = (o_st + d_tick).max(0.0);
        let new_end = new_start + width;
        let height = (o_ek as i32) - (o_sk as i32);
        let new_sk = ((o_sk as i32) + d_key).clamp(0, 255 - height) as u16;
        let new_ek = (new_sk as i32 + height) as u16;
        self.start_tick = new_start;
        self.end_tick = new_end;
        self.start_key = new_sk;
        self.end_key = new_ek;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_mode_default_normal() {
        assert!(matches!(TextToolMode::default(), TextToolMode::Normal));
        assert!(!TextToolMode::Normal.is_merged());
        assert!(TextToolMode::KeyRangeMerged.is_merged());
    }

    #[test]
    fn test_state_default_font() {
        let s = TextToolState::new();
        assert_eq!(s.font_family, "Microsoft YaHei");
        assert!(!s.active);
    }

    #[test]
    fn test_layout_defaults_to_legacy_and_params_exist() {
        let s = TextToolState::new();
        assert_eq!(
            s.layout_mode,
            lumino_core::TextLayoutMode::LegacyBox,
            "默认必须保持现有框填充行为"
        );
        assert_eq!(s.params, lumino_core::TextParams::default());
    }

    #[test]
    fn test_reset_keeps_text_params_and_layout_mode() {
        let mut s = TextToolState::new();
        s.params.threshold = 72.0;
        s.layout_mode = lumino_core::TextLayoutMode::Parametric;
        s.reset();
        assert_eq!(s.params.threshold, 72.0, "确认/取消不得丢参数");
        assert_eq!(s.layout_mode, lumino_core::TextLayoutMode::Parametric);
        assert!(!s.active && !s.editing);
    }

    #[test]
    fn test_normalized_and_dims() {
        let mut s = TextToolState::new();
        // 反向拖拽也应正确归一化
        s.set_drag(3840.0, 0.0, 64, 60);
        assert_eq!(s.normalized_ticks(), (0.0, 3840.0));
        assert_eq!(s.normalized_keys(), (60, 64));
        assert_eq!(s.rows(), 5);
        assert_eq!(s.cols(1920.0), 2);
    }

    #[test]
    fn test_begin_editing_snaps() {
        let mut s = TextToolState::new();
        // 精确坐标（非吸附），snap=1920
        s.set_drag(100.0, 4000.0, 60, 63);
        s.begin_editing(1920.0);
        // tick 吸附到 0 与 3840（>= 4000 方向 round）
        assert_eq!(s.start_tick, 0.0);
        assert_eq!(s.end_tick, 3840.0);
        assert!(s.active && s.editing);
        assert_eq!(s.rows(), 4);
    }

    #[test]
    fn test_set_text_only_when_active() {
        let mut s = TextToolState::new();
        s.set_text("草稿".into());
        assert!(s.text.is_empty(), "未激活时不接收输入");
        s.active = true;
        s.set_text("歌词".into());
        assert_eq!(s.text, "歌词");
    }

    #[test]
    fn test_set_params_switches_to_parametric() {
        let mut s = TextToolState::new();
        s.set_layout_mode(lumino_core::TextLayoutMode::LegacyBox);
        s.set_params(lumino_core::TextParams {
            size: 12.0,
            ..lumino_core::TextParams::default()
        });
        assert_eq!(s.params.size, 12.0);
        assert_eq!(s.layout_mode, lumino_core::TextLayoutMode::Parametric);
    }

    #[test]
    fn test_reset_params_keeps_font_and_mode() {
        let mut s = TextToolState::new();
        s.params.font = "测试字体".into();
        s.params.size = 40.0;
        s.set_layout_mode(lumino_core::TextLayoutMode::LegacyBox);
        s.reset_params();
        assert_eq!(s.params.font, "测试字体", "Reset 保留字体");
        assert_eq!(s.params.size, lumino_core::TextParams::default().size);
        assert_eq!(s.layout_mode, lumino_core::TextLayoutMode::LegacyBox);
    }

    #[test]
    fn test_toggle_mode_roundtrip() {
        let mut s = TextToolState::new();
        assert_eq!(s.mode, TextToolMode::Normal);
        s.toggle_mode();
        assert_eq!(s.mode, TextToolMode::KeyRangeMerged);
        s.toggle_mode();
        assert_eq!(s.mode, TextToolMode::Normal);
    }

    #[test]
    fn test_move_box_translates_and_snaps() {
        let mut s = TextToolState::new();
        // 既有框：start(480,60) → end(960,64)，snap=480
        s.set_drag(480.0, 960.0, 60, 64);
        s.active = true;
        // 抓取点 (grab_tick=600, grab_key=62)
        s.begin_move(600.0, 62.0);
        // 拖到鼠标 (1100, 62)：X 位移 500 → 吸附到 480（一个精度单元）
        s.move_to(1100.0, 62.0, 480.0);
        assert_eq!(s.start_tick, 960.0, "整体右移一个精度单元");
        assert_eq!(s.end_tick, 1440.0, "宽度保持不变");
        assert_eq!(s.start_key, 60);
        assert_eq!(s.end_key, 64, "Y 未动时 key 行不变");

        // 再下移 2 个 key 行（grab_key 不变，cur_key=64）
        s.move_to(1100.0, 64.0, 480.0);
        assert_eq!(s.start_key, 62);
        assert_eq!(s.end_key, 66, "高度保持不变，整体下移 2 行");
        assert!(s.is_dragging());
        s.end_move();
        assert!(!s.is_dragging(), "释放后清除拖拽状态");
    }

    #[test]
    fn test_move_box_clamps_bounds() {
        let mut s = TextToolState::new();
        s.set_drag(100.0, 580.0, 250, 254); // 靠近底部
        s.active = true;
        s.begin_move(300.0, 252.0);
        // 试图大幅下移，应被限制在 key<=255 且保持高度（4 行）
        s.move_to(300.0, 300.0, 480.0);
        assert_eq!(s.start_key, 251, "下移被钳制在 255-高度(4)=251");
        assert_eq!(s.end_key, 255);
        // 尝试左移越过 0
        s.begin_move(100.0, 252.0);
        s.move_to(-5000.0, 252.0, 480.0);
        assert!(s.start_tick >= 0.0, "左移不能越过 tick=0");
    }
}
