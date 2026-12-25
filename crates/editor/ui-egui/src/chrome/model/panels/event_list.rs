//! 右侧栏「事件列表」面板的只读模型。
//!
//! 全部显示文案（作用范围选项、筛选标题、列标题、分页 / 计数标签与空态提示）
//! 以及当前页的事件行由生产侧按当前语言与分页结果预计算，`lumino-ui-egui`
//! 只负责绘制并把用户操作回传为 `RightSidebarAction` 动作。

/// 事件筛选项类型（顺序即生产筛选菜单的展示顺序）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventListFilterKind {
    /// 音符。
    Notes,
    /// 自动化。
    Automation,
    /// ProgramChange（音色切换）。
    ProgramChange,
    /// 文本事件。
    Text,
    /// 速度（Tempo）。
    Tempo,
    /// 拍号。
    TimeSignature,
    /// 调号。
    KeySignature,
    /// 标记。
    Markers,
}

/// 筛选弹层中的一行。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventListFilterItemModel {
    /// 筛选项类型（点击回传动作使用）。
    pub kind: EventListFilterKind,
    /// 显示标签（已按当前语言翻译）。
    pub label: String,
    /// 是否已勾选。
    pub checked: bool,
    /// 该行上方是否绘制分隔线（把筛选分组）。
    pub separator_before: bool,
}

/// 事件列表作用范围。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EventListScopeModel {
    /// 全局（所有音轨 + Conductor 的全部事件）。
    Global,
    /// Conductor 轨道（元事件与 conductor 轨自身事件）。
    Conductor,
    /// 指定普通音轨（生产音轨 ID）。
    Track(u16),
}

/// 作用范围下拉中的一项。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventListScopeChoiceModel {
    /// 该项对应的作用范围。
    pub scope: EventListScopeModel,
    /// 显示标签（已截断前的完整文案，绘制时按控件宽度截断）。
    pub label: String,
}

/// 事件行关联的音符摘要（点击行后供生产侧按值选中目标音符）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct EventListNoteRef {
    /// 音符起始 tick。
    pub start_tick: u32,
    /// 音符结束 tick。
    pub end_tick: u32,
    /// MIDI key。
    pub key: u8,
    /// 按下力度。
    pub velocity: u8,
    /// 释放力度。
    pub release_velocity: u8,
    /// MIDI 通道。
    pub channel: u8,
}

/// 事件列表选中行携带的音符目标（拖动框选后同步卷帘多选用；卷帘选区变化时
/// 生产侧也以此集合回填行选中标记，故需 `Hash` 以便 O(1) 匹配当前页行）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct EventListSelectionNote {
    /// 音符所在文档音轨（`None` = 无音轨）。
    pub track: Option<u16>,
    /// 音符摘要。
    pub note: EventListNoteRef,
}

/// 行编辑可选类型（单击类型格只能在三类间切换；与生产消息层镜像）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventListEditableKind {
    /// 音符。
    Note,
    /// CC 控制器事件。
    Cc,
    /// 弯音（Pitch Bend）。
    Bend,
}

/// 详情格字段（双击编辑按格回传；只读格的 `field` 为 `None`）。
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EventListDetailField {
    /// 音符音高。
    #[default]
    Key,
    /// 音符力度。
    Velocity,
    /// 音符时长（tick）。
    Gate,
    /// CC 号。
    CcNumber,
    /// CC 值。
    CcValue,
    /// 弯音值（带符号口径）。
    BendValue,
}

/// 详情列的一格（音符为 key/vel/gate、CC 为号/值、Bend 为一格；其它事件一格整文本）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventListDetailCellModel {
    /// 格内左侧小类别文字（如 key/vel/gate/CC/val/Bend；空串 = 无标签整文本）。
    pub label: String,
    /// 格内显示文本（空壳未填格为空串；可编辑格为纯数字/带符号数）。
    pub text: String,
    /// 可编辑字段（只读格为 `None`，双击不进编辑）。
    pub field: Option<EventListDetailField>,
    /// 输入下限（提交钳制用；只读格无意义）。
    pub min: i32,
    /// 输入上限（提交钳制用；只读格无意义）。
    pub max: i32,
}

/// 行编辑引用（真实行按值定位原事件；空壳按会话 id；其它事件为 `Other`）。
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum EventListRowRef {
    /// 真实音符行。
    Note {
        /// 文档音轨。
        track: u16,
        /// 音符摘要。
        note: EventListNoteRef,
    },
    /// 真实 CC 行。
    Cc {
        /// 文档音轨。
        track: u16,
        /// MIDI 通道。
        channel: u8,
        /// 事件 tick。
        tick: u32,
        /// CC 号。
        controller: u8,
        /// 事件值。
        value: u16,
    },
    /// 真实 Bend 行（value 为原始 0..=16383）。
    Bend {
        /// 文档音轨。
        track: u16,
        /// MIDI 通道。
        channel: u8,
        /// 事件 tick。
        tick: u32,
        /// 原始值。
        value: u16,
    },
    /// 会话空壳行（id 由生产侧 EventListState 分配）。
    Shell(u64),
    /// 非三类事件行（类型格/详情格不可编辑）。
    #[default]
    Other,
}

/// 行排序锚（插入建壳/改型转壳紧邻原位置 + 通道继承；与生产消息层镜像）。
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct EventListRowAnchorModel {
    /// 锚行 tick。
    pub tick: u32,
    /// 锚行所属文档音轨（`None` = 全局/元事件）。
    pub track: Option<u16>,
    /// 锚行通道（物化时新事件继承）。
    pub channel: u8,
    /// 锚行类型排序 rank（与查询层 type_rank 同口径）。
    pub kind_rank: u8,
    /// 锚行次序分量（音符为 key、CC/PB 为值等）。
    pub secondary: u32,
    /// 锚行时长分量（音符为 gate，其余为 0）。
    pub duration: u32,
}

/// 事件列表中的一行。
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct EventListRowModel {
    /// 位置列（如小节:拍:tick 或时间文本）。
    pub position: String,
    /// 类型列（如「音符」「速度」）。
    pub kind: String,
    /// 详情格（按类型分格；表头「详情」不拆，格间绘制分隔对齐）。
    pub cells: Vec<EventListDetailCellModel>,
    /// 目标 tick（点击跳转）。
    pub tick: u32,
    /// 目标音轨（`None` = 全局事件 / 无音轨）。
    pub track: Option<u16>,
    /// 关联音符（非音符事件为 `None`）。
    pub note: Option<EventListNoteRef>,
    /// 该行音符当前是否被卷帘选区选中（生产侧按值匹配回填；非音符行恒为 `false`）。
    pub selected: bool,
    /// 当前可编辑类型（真实三类行与已定型空壳为 `Some`；未定型空壳与其它行为 `None`）。
    pub editable_kind: Option<EventListEditableKind>,
    /// 该行轨是否允许 Bend 类型（指挥轨为 `false`，类型选择器据此隐藏 Bend）。
    pub allow_bend: bool,
    /// 行编辑引用（改型/改格时定位目标行）。
    pub row_ref: EventListRowRef,
    /// 排序锚（插入建壳、改型转壳时紧邻原行用）。
    pub anchor: EventListRowAnchorModel,
}

/// 右侧栏「事件列表」面板模型。
#[derive(Debug, Clone, PartialEq)]
pub struct EventListPanelModel {
    /// 当前选中的作用范围。
    pub scope: EventListScopeModel,
    /// 作用范围下拉选项（按生产顺序；可含全部音轨，数量可达 25k）。
    /// 以 `Arc` 共享：行选中标记变化时面板模型需整体克隆（见生产侧 overlay），
    /// 深克隆 25k 条标签会把卷帘框选拖拽变成每帧数万次字符串分配。
    pub scope_choices: std::sync::Arc<Vec<EventListScopeChoiceModel>>,
    /// 筛选弹层选项（最多 8 项，含分组分隔线标记）。
    pub filter_items: Vec<EventListFilterItemModel>,
    /// 是否有筛选条件生效（决定筛选按钮是否用强调色）。
    pub filter_active: bool,
    /// 筛选按钮文字。
    pub filter_title: String,
    /// 位置列表头。
    pub column_position: String,
    /// 类型列表头。
    pub column_kind: String,
    /// 详情列表头。
    pub column_detail: String,
    /// 类型选择器「音符」项文案。
    pub type_note_label: String,
    /// 类型选择器「CC」项文案。
    pub type_cc_label: String,
    /// 类型选择器「Bend」项文案。
    pub type_bend_label: String,
    /// 当前页事件行（已按当前页截取）。
    pub rows: Vec<EventListRowModel>,
    /// 空态提示（无行时居中绘制）。
    pub empty_hint: Option<String>,
    /// 当前页号（生产侧计算，模型只读）。
    pub page: usize,
    /// 总页数。
    pub total_pages: usize,
    /// 总行数。
    pub total_rows: usize,
    /// 页码标签（如「第 1 / 3 页」）。
    pub page_label: String,
    /// 计数标签（如「共 120 条」）。
    pub count_label: String,
    /// 上一页按钮文字。
    pub prev_label: String,
    /// 下一页按钮文字。
    pub next_label: String,
    /// 是否有上一页（`false` 时按钮置灰且不动作）。
    pub has_prev: bool,
    /// 是否有下一页（`false` 时按钮置灰且不动作）。
    pub has_next: bool,
    /// 当前页内容版本（生产侧按缓存键与页号生成；变化时 UI 侧清空行选中状态）。
    pub view_key: u64,
    /// 卷帘选区外部变化代次（仅卷帘侧选区变化时递增，列表自身拖拽不递增）；
    /// 变化时 UI 侧丢弃列表临时选中区间，改以行 `selected` 标记为准。
    pub selection_epoch: u64,
    /// 需滚动显露的行下标（当前页内，生产侧在选区作用域切换时给出）；
    /// UI 侧每个 `selection_epoch` 至多应用一次，`None` 表示不显露。
    pub reveal_row: Option<usize>,
    /// 行右键上下文菜单（`None` = 关闭；由生产侧持有状态、打开时快照条目集）。
    pub context_menu: Option<EventListContextMenuModel>,
}

/// 事件列表右键菜单项种类（与钢琴卷帘菜单条目一一对应，生产侧映射）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventListMenuItemKind {
    /// 剪切（与卷帘完全同一系统剪贴板路径）。
    Cut,
    /// 复制。
    Copy,
    /// 粘贴（锚点行为为列表专属：右键行音符结束 tick，见生产侧处理）。
    Paste,
    /// 删除选中音符。
    Delete,
    /// 「插入」子菜单父项（点击/悬停展开子菜单，本身不回传点击）。
    Insert,
    /// 在选中行前方插入（子菜单项；回传插入位置动作而非条目动作）。
    InsertBefore,
    /// 在选中行后方插入（子菜单项；回传插入位置动作而非条目动作）。
    InsertAfter,
    /// 打开批量编辑面板（作用于已同步的编辑器选区）。
    BatchEdit,
}

/// 事件列表「插入」子菜单位置（相对被右键的选中行；与生产消息层镜像）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventListInsertPosition {
    /// 在选中行前方插入
    Before,
    /// 在选中行后方插入
    After,
}

/// 右键菜单中的一项（文案与可用性由生产侧在打开时快照）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventListMenuItemModel {
    /// 条目种类（点击回传使用）。
    pub kind: EventListMenuItemKind,
    /// 显示文本（已按当前语言翻译）。
    pub label: String,
    /// 是否可点（不可点时置灰并显示 `hint` 说明）。
    pub enabled: bool,
    /// 置灰原因说明（可用时为空；作为悬停提示展示）。
    pub hint: String,
    /// 子菜单项（一级，仅「插入」父项非空；子项自身的该字段应为空）。
    pub submenu: Vec<EventListMenuItemModel>,
}

/// 事件列表右键上下文菜单（面板局部坐标快照）。
#[derive(Debug, Clone, PartialEq)]
pub struct EventListContextMenuModel {
    /// 面板局部坐标 x（弹出位置快照）。
    pub x: f32,
    /// 面板局部坐标 y。
    pub y: f32,
    /// 菜单条目（固定顺序绘制）。
    pub items: Vec<EventListMenuItemModel>,
}
