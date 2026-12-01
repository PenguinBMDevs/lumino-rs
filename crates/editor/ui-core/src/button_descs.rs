//! 工具栏按钮描述配置（外置）
//!
//! 底部状态栏在鼠标悬停工具栏按钮时，于左侧描述区显示
//! `按钮名 - {解释说明}` 格式的文本。
//!
//! - `按钮名` 取自项目既有 i18n 体系（`MainTranslations`），随语言切换。
//! - `{解释说明}` 由本文件的 `DESC_ZH` / `DESC_EN` 表提供，目前以 `{...}`
//!   占位，**留待人工填写**（中英文均需填写）。
//!
//! 新增工具栏按钮时，只需在此处补充 `ButtonId` 变体并填写对应描述，
//! 编译期即可保证不漏配。

use lumino_core::i18n::{Language, MainTranslations, main_translations, tr};

/// 工具栏按钮的稳定角色标识
///
/// 与具体按钮实例一一对应。动态文本按钮（如循环开/关、移调 ±1/±12）
/// 使用中性角色名（见 `button_name`），以保证 i18n 下名称稳定。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ButtonId {
    /// 跳到上一个小节 / 全曲开头（Ctrl）
    SkipBackward,
    /// 播放
    Play,
    /// 暂停
    Pause,
    /// 跳到下一个小节 / 全曲末尾（Ctrl）
    SkipForward,
    /// 开始录音
    Record,
    /// 停止录音
    RecordStop,
    /// 指针选择工具
    Pointer,
    /// Y 向框选工具
    PointerYSelect,
    /// 铅笔工具
    Pencil,
    /// 橡皮擦工具
    Eraser,
    /// 曲线工具
    Curve,
    /// 填充工具
    Fill,
    /// 量化工具
    Quantize,
    /// 变速工具
    Speed,
    /// 垂直翻转
    FlipVertical,
    /// 水平翻转
    FlipHorizontal,
    /// 拆分
    Split,
    /// 粘连/合并
    Glue,
    /// 连音
    Tie,
    /// 向下移调
    TransposeDown,
    /// 向上移调
    TransposeUp,
    /// 撤销
    Undo,
    /// 重做
    Redo,
    /// 撤销历史面板
    History,
    /// 精度（吸附）选择
    Precision,
    /// 循环开关
    Loop,
    /// 自动滚动开关
    AutoScroll,
    /// 洋葱皮全局显示开关（其它音轨的幽灵音符）
    OnionSkin,
    /// 协作面板
    Collaboration,
    /// 更多工具菜单
    More,
    /// 图片转 MIDI
    ImageToMidi,
    /// 音符画工具箱开关（工具栏入口按钮，开合悬浮工具条）
    ToolPanel,
}

/// 按钮名（实际显示文本），随语言切换
fn button_name(id: ButtonId, translations: &MainTranslations) -> &'static str {
    match id {
        ButtonId::SkipBackward => translations.skip_backward,
        ButtonId::Play => translations.play,
        ButtonId::Pause => translations.pause,
        ButtonId::SkipForward => translations.skip_forward,
        ButtonId::Record => translations.record_start,
        ButtonId::RecordStop => translations.record_stop,
        ButtonId::Pointer => translations.tool_pointer,
        ButtonId::PointerYSelect => translations.tool_pointer_y_select,
        ButtonId::Pencil => translations.tool_pencil,
        ButtonId::Eraser => translations.tool_eraser,
        ButtonId::Curve => translations.tool_curve,
        ButtonId::Fill => translations.tool_fill,
        ButtonId::Quantize => translations.tool_quantize,
        ButtonId::Speed => translations.tool_speed,
        ButtonId::FlipVertical => translations.tool_flip_vertical,
        ButtonId::FlipHorizontal => translations.tool_flip_horizontal,
        ButtonId::Split => translations.tool_split,
        ButtonId::Glue => translations.tool_glue,
        ButtonId::Tie => translations.tool_tie,
        ButtonId::TransposeDown => translations.tool_transpose_down,
        ButtonId::TransposeUp => translations.tool_transpose_up,
        ButtonId::Undo => translations.undo,
        ButtonId::Redo => translations.redo,
        ButtonId::History => tr!("撤销历史"),
        ButtonId::Precision => tr!("精度"),
        // 动态按钮使用中性角色名，保证 i18n 下稳定
        ButtonId::Loop => translations.toggle_loop_tooltip,
        ButtonId::AutoScroll => translations.auto_scroll_tooltip,
        ButtonId::OnionSkin => translations.onion_skin,
        ButtonId::Collaboration => translations.collaboration_tooltip,
        ButtonId::More => translations.toolbar_more,
        ButtonId::ImageToMidi => translations.tool_image_to_midi,
        ButtonId::ToolPanel => translations.tool_panel_tooltip,
    }
}

/// 中文解释说明占位表（待人工填写）
///
/// 格式约定：`{一句话解释该按钮的作用}`。当前为占位，请替换为实际说明。
const DESC_ZH: &[(&str, &str)] = &[
    (
        "SkipBackward",
        "退到上一个小节（本小节前 1/2 退上一小节，后 1/2 回本小节开头；Ctrl 回全曲开头）",
    ),
    ("Play", "开始播放"),
    ("Pause", "暂停播放"),
    ("SkipForward", "跳到下一个小节（按住 Ctrl 跳到全曲末尾）"),
    ("Record", "开始录制 MIDI 输入"),
    ("RecordStop", "停止录制"),
    ("Pointer", "选择/移动音符"),
    (
        "PointerYSelect",
        "Y向框选工具（Y维度自动全选，X维度按精度框选）",
    ),
    ("Pencil", "绘制音符"),
    ("Eraser", "擦除音符"),
    ("Curve", "绘制自动化曲线"),
    (
        "Fill",
        "颜料桶：填充曲线围成的封闭区域为实心（仅曲线工具激活时可用）",
    ),
    ("Quantize", "将选中音符量化到网格"),
    ("Speed", "变速（按ctrl点击打开面板）"),
    ("FlipVertical", "垂直翻转选中音符"),
    (
        "FlipHorizontal",
        "水平翻转选中音符（Shift 向右对齐，Ctrl 向左对齐）",
    ),
    ("Split", "分割音符（对齐演奏指示线分割）"),
    ("Glue", "合并选中的相邻音符"),
    ("Tie", "连奏选中音符"),
    ("TransposeDown", "下移选中音符音高（按住ctrl进行八度移动）"),
    ("TransposeUp", "上移选中音符音高（按住ctrl进行八度移动）"),
    ("Undo", "撤销上一步操作"),
    ("Redo", "重做已撤销操作"),
    ("History", "查看并跳转到任意撤销步骤"),
    ("Precision", "设置音符吸附到网格的精度"),
    ("Loop", "开关循环播放（在循环区间内反复播放）"),
    ("AutoScroll", "切换自动滚动模式"),
    (
        "OnionSkin",
        "切换洋葱皮显示：显示其它音轨的幽灵音符（默认关闭）",
    ),
    ("Collaboration", "打开多人协作面板"),
    ("More", "打开更多工具菜单"),
    ("ImageToMidi", "图片转MIDI（功能开发中）"),
    (
        "ToolPanel",
        "开合音符画工具箱（鼠标/颜料桶/画刷/形状/文字）",
    ),
];

/// 英文解释说明占位表（待人工填写）
///
/// 格式约定：`{one-line explanation}`。当前为占位，请替换为实际说明。
/// 根据按钮角色与语言，返回 `(按钮名, 解释说明占位)`。
///
/// 解释说明当前为 `{...}` 占位，待人工填写。
const DESC_EN: &[(&str, &str)] = &[
    (
        "SkipBackward",
        "Rewind one measure (first half: previous measure, second half: current start; Ctrl: start)",
    ),
    ("Play", "Start playback"),
    ("Pause", "Pause playback"),
    ("SkipForward", "Seek to next measure (Ctrl: seek to end)"),
    ("Record", "Start MIDI recording"),
    ("RecordStop", "Stop recording"),
    ("Pointer", "Select/move notes"),
    (
        "PointerYSelect",
        "Y-axis box select (auto full Y, X by precision)",
    ),
    ("Pencil", "Draw notes"),
    ("Eraser", "Erase notes"),
    ("Curve", "Draw velocity curve"),
    (
        "Fill",
        "Paint bucket: fill enclosed regions as solid (curve tool only)",
    ),
    ("Quantize", "Quantize selected notes to grid"),
    ("Speed", "Change speed (Ctrl+click to open panel)"),
    ("FlipVertical", "Flip selected notes vertically"),
    (
        "FlipHorizontal",
        "Flip selected notes horizontally (Shift aligns right, Ctrl aligns left)",
    ),
    ("Split", "Split notes at playhead"),
    ("Glue", "Glue selected adjacent notes"),
    ("Tie", "Tie selected notes"),
    (
        "TransposeDown",
        "Transpose selected notes down (Ctrl for octave)",
    ),
    (
        "TransposeUp",
        "Transpose selected notes up (Ctrl for octave)",
    ),
    ("Undo", "Undo last action"),
    ("Redo", "Redo undone action"),
    ("History", "View and jump to any undo step"),
    ("Precision", "Set the note snap grid precision"),
    (
        "Loop",
        "Toggle loop playback (repeat inside the loop region)",
    ),
    ("AutoScroll", "Toggle auto-scroll"),
    (
        "OnionSkin",
        "Toggle onion skin: ghost notes of other tracks (off by default)",
    ),
    ("Collaboration", "Open realtime collaboration panel"),
    ("More", "Open more tools menu"),
    ("ImageToMidi", "Image to MIDI (coming soon)"),
    (
        "ToolPanel",
        "Toggle note drawing toolbox (mouse/fill/brush/shape/text)",
    ),
];

/// 获取按钮在指定语言下的名称与说明描述
///
/// 返回 `(按钮名, 解释说明)`，名称随语言切换，解释说明来自描述表。
pub fn button_desc(id: ButtonId, lang: Language) -> (&'static str, &'static str) {
    let name = button_name(id, main_translations(lang));
    let table = match lang {
        Language::ZhCn => DESC_ZH,
        Language::EnUs => DESC_EN,
    };
    let desc = table
        .iter()
        .find(|(key, _)| *key == id.as_str())
        .map(|(_, d)| *d)
        .unwrap_or(tr!("未配置说明"));
    (name, desc)
}

impl ButtonId {
    /// 角色标识的字符串键（用于匹配描述表）
    pub fn as_str(self) -> &'static str {
        match self {
            ButtonId::SkipBackward => "SkipBackward",
            ButtonId::Play => "Play",
            ButtonId::Pause => "Pause",
            ButtonId::SkipForward => "SkipForward",
            ButtonId::Record => "Record",
            ButtonId::RecordStop => "RecordStop",
            ButtonId::Pointer => "Pointer",
            ButtonId::PointerYSelect => "PointerYSelect",
            ButtonId::Pencil => "Pencil",
            ButtonId::Eraser => "Eraser",
            ButtonId::Curve => "Curve",
            ButtonId::Fill => "Fill",
            ButtonId::Quantize => "Quantize",
            ButtonId::Speed => "Speed",
            ButtonId::FlipVertical => "FlipVertical",
            ButtonId::FlipHorizontal => "FlipHorizontal",
            ButtonId::Split => "Split",
            ButtonId::Glue => "Glue",
            ButtonId::Tie => "Tie",
            ButtonId::TransposeDown => "TransposeDown",
            ButtonId::TransposeUp => "TransposeUp",
            ButtonId::Undo => "Undo",
            ButtonId::Redo => "Redo",
            ButtonId::History => "History",
            ButtonId::Precision => "Precision",
            ButtonId::Loop => "Loop",
            ButtonId::AutoScroll => "AutoScroll",
            ButtonId::OnionSkin => "OnionSkin",
            ButtonId::Collaboration => "Collaboration",
            ButtonId::More => "More",
            ButtonId::ImageToMidi => "ImageToMidi",
            ButtonId::ToolPanel => "ToolPanel",
        }
    }
}
