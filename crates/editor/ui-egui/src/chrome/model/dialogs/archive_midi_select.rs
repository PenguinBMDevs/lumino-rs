//! 压缩包多文件选择对话框模型（`DialogType::ArchiveMidiSelect`，MIDI-LOADER-001）。
//!
//! 压缩包内包含多个可加载的 MIDI 文件时，由 Runner 列出条目并填写文案；
//! 本模型只承载只读展示数据，打开时默认不选中任何条目（`selected == None`、
//! `can_confirm == false`），文案全部由上层按当前语言填入。

/// 压缩包多文件选择：标题 / 提示 / 条目 / 底部按钮。
#[derive(Debug, Clone, Default)]
pub struct ArchiveMidiSelectModel {
    /// 顶部是否有 30px 自制标题栏（`!use_native_titlebar`）。
    pub titlebar: bool,
    /// 标题文案。
    pub title: String,
    /// 提示文案。
    pub hint: String,
    /// 列表条目（顺序即展示顺序）。
    pub entries: Vec<ArchiveMidiSelectRowModel>,
    /// 空态文案（80 高居中）。
    pub empty: String,
    /// 当前选中条目（打开时默认 `None`）。
    pub selected: Option<ArchiveMidiSelectSelection>,
    /// 是否允许确认加载（= 已有选中条目；未选中时确认按钮置灰）。
    pub can_confirm: bool,
    /// 确认（「加载」）按钮。
    pub confirm: String,
    /// 取消按钮。
    pub cancel: String,
}

/// 列表一行。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchiveMidiSelectRowModel {
    /// 展示用序号（从 1 起）。
    pub index: usize,
    /// 条目完整名（压缩包内路径，已由 DECODE-002 解码）。
    pub name: String,
    /// 是否选中。
    pub selected: bool,
}

/// 选中条目的动作载荷。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchiveMidiSelectSelection {
    /// 所选条目完整名。
    pub name: String,
}
