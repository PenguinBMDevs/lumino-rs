//! 右侧栏动作

use lumino_midi_model::NoteEvent;

use crate::context_menu::{MaterialContextMenuItem, PianoRollContextMenuItem};

/// 右侧栏动作
#[derive(Debug, Clone)]
pub enum RightSidebarAction {
    /// 点击图片转 MIDI 按钮（展开/收起面板并亮灯）
    ImageToMidiClicked,
    /// 面板内点击"选择图片文件"按钮（弹出文件对话框）
    SelectImageFile,
    /// 面板内点击"转换为 MIDI"按钮（调用 i2m-rs 转换并进入放置模式）
    ConvertClicked,
    /// 放置模式悬浮按钮：√ 确认（写入 document）
    PlacementConfirm,
    /// 放置模式悬浮按钮：× 取消（还原显示区域）
    PlacementCancel,
    /// 更新 i2m 数字配置项（文本仅接受数字；空串仅保留输入缓冲）
    I2mConfigTextChanged {
        /// 配置字段
        field: I2mConfigField,
        /// 编辑文本
        text: String,
    },
    /// 切换 i2m 下拉选项（索引指向对应算法表）
    I2mSelectionChanged {
        /// 下拉字段
        field: I2mSelectField,
        /// 选项索引
        index: usize,
    },
    /// 开始拖拽调整面板宽度
    ResizeDragStarted,
    /// 拖拽中调整面板宽度
    ResizeDragged,
    /// 结束拖拽调整面板宽度
    ResizeDragEnded,
    /// 点击素材库按钮（展开/收起面板并亮灯）
    MaterialLibraryClicked,
    /// 点击钢琴瀑布流预览按钮（展开/收起面板并亮灯）
    PianoWaterfallClicked,
    /// 点击事件列表按钮（互斥切换/收起面板并亮灯）
    EventListClicked,
    /// 切换事件列表作用范围（全局 / Conductor / 指定文档音轨）
    EventListScopeChanged(EventListScopeTarget),
    /// 切换事件列表筛选项
    EventListFilterChanged {
        /// 筛选项字段
        field: EventListFilterField,
        /// 是否启用该筛选项
        enabled: bool,
    },
    /// 事件列表翻页（增量页数）
    EventListPageMoved(i32),
    /// 点击事件列表行：跳转到目标位置并选中目标音符
    EventListJump {
        /// 目标 tick
        tick: u32,
        /// 目标文档音轨索引（None = 保持当前轨）
        track: Option<u16>,
        /// 目标音符（None = 非音符事件）
        note: Option<NoteEvent>,
    },
    /// 事件列表行选中变化（拖动框选）：同步卷帘音符多选
    EventListSelectionChanged {
        /// 选中行关联的音符目标（非音符行忽略，可为空）
        notes: Vec<EventListNoteTarget>,
        /// 是否来自拖动框选（true=批量拖动，可触发自动适配视图；false=单点）
        from_drag: bool,
        /// 是否为本次拖动框选的开始帧（重置自动适配回缩基线）
        drag_started: bool,
    },
    /// 事件列表行右键：打开上下文菜单。`notes` 为右键行生效选区（行在既有选区内
    /// 时为整段选区，否则为右键行自身；保持卷帘选区时为空），`row` 为右键上下文
    /// 行快照，`x`/`y` 为面板局部坐标（菜单定位快照）。
    EventListContextMenuOpened {
        /// 右键行生效选区中的音符目标（非音符行忽略，可为空）
        notes: Vec<EventListNoteTarget>,
        /// 右键行快照（tick/轨/音符/排序锚/空壳 id，打开时冻结）。
        row: EventListContextMenuRow,
        /// 面板局部坐标 x
        x: f32,
        /// 面板局部坐标 y
        y: f32,
    },
    /// 关闭事件列表右键菜单（点击空白 / Esc）
    EventListContextMenuClosed,
    /// 点击事件列表右键菜单项（条目集与卷帘菜单共用同一来源）
    EventListContextMenuItemClicked(PianoRollContextMenuItem),
    /// 点击事件列表右键菜单「插入」子菜单项（在前方 / 在后方插入）。
    /// 处理器在右键行快照锚点（菜单状态）处创建空壳行（仅会话内存，
    /// 不写入文档；填满详情格后才物化为真实事件）。
    EventListContextMenuInsertClicked(EventListInsertPosition),
    /// 单击行「类型」格改型：真实行选不同类型 = 删除原真实事件并转为
    /// 同位空壳（走历史可撤销）；空壳选类型只设待填种类。
    /// 选与当前相同的类型由处理器无操作处理（不清空详情）。
    EventListRowTypeChanged {
        /// 目标行引用（真实行按值定位；空壳按会话 id）。
        target: EventListRowTarget,
        /// 目标行排序锚（物化新空壳紧邻原位置、通道继承用）。
        anchor: EventListRowAnchor,
        /// 改为的类型（仅音符 / CC / Bend 三种）。
        to: EventListRowKind,
    },
    /// 双击详情格编辑提交：真实行写回原事件，空壳只暂存该格，
    /// 必填格全齐时由处理器统一物化（见空壳语义）。
    EventListDetailCellEdited {
        /// 目标行引用。
        target: EventListRowTarget,
        /// 被编辑的格子字段。
        field: EventListDetailField,
        /// 提交值（已由 UI 按格 min/max 钳制；处理器仍复核一遍）。
        value: i32,
    },
    /// 面板内点击"添加素材"按钮（展开/收起下拉菜单）
    MaterialAddClicked,
    /// 下拉菜单："从 web 下载"（占位实现，仅记录日志）
    MaterialDownloadFromWeb,
    /// 下拉菜单："从本地选取"（文件对话框导入 .lmmaterial 并复制到配置目录）
    MaterialImportFromLocal,
    /// 关闭素材添加下拉菜单
    MaterialAddMenuClosed,
    /// 素材项按下（开始拖出：加载素材到内存并显示跟随预览）
    MaterialDragStarted(usize),
    /// 素材项右键（打开素材右键菜单，index 为素材列表索引）
    MaterialContextMenuOpened(usize),
    /// 素材面板内鼠标移动（面板局部坐标，右键菜单按此位置弹出）
    MaterialCursorMoved(f32, f32),
    /// 关闭素材右键菜单
    MaterialContextMenuClosed,
    /// 点击素材右键菜单项
    MaterialContextMenuItemClicked(usize, MaterialContextMenuItem),
    /// 素材重命名输入框内容变更
    MaterialRenameInputChanged(String),
    /// 确认素材重命名（同步文件与 metadata 名称）
    MaterialRenameConfirmed,
    /// 取消素材重命名
    MaterialRenameCancelled,
    /// 确认删除素材（删除本地文件并重新扫描）
    MaterialDeleteConfirmed(usize),
    /// 取消删除素材确认
    MaterialDeleteCancelled,
}

/// 事件列表「插入」子菜单位置（相对被右键的选中行）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventListInsertPosition {
    /// 在选中行前方插入
    Before,
    /// 在选中行后方插入
    After,
}

/// 事件列表行编辑可选类型（单击类型格只能在三类间切换）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventListRowKind {
    /// 音符。
    Note,
    /// CC 控制器事件。
    Cc,
    /// 弯音（Pitch Bend）。
    Bend,
}

/// 事件列表详情格字段（双击编辑按格回传；每格 min/max 由模型下发）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventListDetailField {
    /// 音符音高（key，范围 0..=最大键，256 键模式为 255）。
    Key,
    /// 音符力度（0..=127）。
    Velocity,
    /// 音符时长 gate（tick，≥1）。
    Gate,
    /// CC 号（0..=127）。
    CcNumber,
    /// CC 值（0..=127）。
    CcValue,
    /// 弯音值（-8192..=8191，带符号口径）。
    BendValue,
}

/// 事件列表行排序锚：新建空壳紧邻原行所需的总序分量与通道继承值。
///
/// 空壳在归并总序中以原行排序键为锚、附加前后偏置定位（见查询层），
/// `channel` 为物化新事件时继承的 MIDI 通道。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EventListRowAnchor {
    /// 锚行 tick。
    pub tick: u32,
    /// 锚行所属文档音轨（None = 全局/元事件，建壳时回退当前轨）。
    pub track: Option<u16>,
    /// 锚行通道（物化时新事件继承；未知时为 0）。
    pub channel: u8,
    /// 锚行类型排序 rank（与查询层 type_rank 同口径）。
    pub kind_rank: u8,
    /// 锚行次序分量（音符为 key、CC/PB 为值、PC 为 program 等）。
    pub secondary: u32,
    /// 锚行时长分量（音符为 gate，其余为 0）。
    pub duration: u32,
}

/// 行编辑目标引用（真实行按值定位原事件；空壳按会话 id 定位）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventListRowTarget {
    /// 真实音符行（按文档音轨 + 音符值定位）。
    Note {
        /// 文档音轨。
        track: u16,
        /// 音符值。
        note: NoteEvent,
    },
    /// 真实 CC 行（按轨 + CC 号 + tick + 值定位 lane 事件）。
    Cc {
        /// 文档音轨。
        track: u16,
        /// MIDI 通道。
        channel: u8,
        /// 事件 tick。
        tick: u32,
        /// CC 号（0..=127）。
        controller: u8,
        /// 事件值（0..=127）。
        value: u16,
    },
    /// 真实 Bend 行（同 tick 跳变对靠 value 消歧）。
    Bend {
        /// 文档音轨。
        track: u16,
        /// MIDI 通道。
        channel: u8,
        /// 事件 tick。
        tick: u32,
        /// 原始值（0..=16383，带符号显示值 +8192）。
        value: u16,
    },
    /// 会话空壳行（id 由 EventListState 分配；不落盘、不进文档）。
    Shell(u64),
}

/// 右键上下文行快照（菜单打开时冻结：粘贴锚点、插入建壳锚与空壳 id 同源）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EventListContextMenuRow {
    /// 右键行目标 tick。
    pub tick: u32,
    /// 右键行目标文档音轨索引（None = 无音轨）。
    pub track: Option<u16>,
    /// 右键行关联音符（None = 非音符事件；粘贴锚点取其结束 tick）。
    pub note: Option<NoteEvent>,
    /// 右键行排序锚（插入建壳落点/通道继承；行无效时为 None）。
    pub anchor: Option<EventListRowAnchor>,
    /// 右键行为空壳时的会话 id（删除菜单项据此丢弃空壳；真实行为 None）。
    pub shell: Option<u64>,
}

/// 事件列表选中行携带的音符目标（同步卷帘多选用）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EventListNoteTarget {
    /// 音符所在文档音轨（None = 无音轨）
    pub track: Option<u16>,
    /// 音符值
    pub note: NoteEvent,
}

/// 事件列表作用范围目标
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventListScopeTarget {
    /// 全局：所有音轨 + Conductor 的全部事件
    Global,
    /// Conductor 轨道
    Conductor,
    /// 文档音轨索引
    Track(u16),
}

/// 事件列表筛选项（顺序与 UI 模型一致）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventListFilterField {
    /// 音符
    Notes,
    /// 自动化
    Automation,
    /// 音色切换
    ProgramChange,
    /// 文本
    Text,
    /// 速度
    Tempo,
    /// 拍号
    TimeSignature,
    /// 调号
    KeySignature,
    /// 标记
    Markers,
}

/// i2m 转换配置中的数字编辑字段
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum I2mConfigField {
    /// 最低 MIDI key（0-127）
    StartKey,
    /// 最高 MIDI key（0-127）
    EndKey,
    /// 目标高度（像素，0=保持宽高比）
    TargetHeight,
    /// 每像素行对应的 MIDI tick（>0）
    TicksPerPixel,
    /// 调色板颜色数（=生成音轨数）
    ColorCount,
    /// 最长音符（像素行，0=不限）
    MaxNoteLength,
    /// 亮度百分比（-100..=100）
    Brightness,
    /// 对比度百分比（-100..=100）
    Contrast,
    /// 饱和度百分比（-100..=100）
    Saturation,
    /// 锐化百分比（0..=100）
    Sharpen,
}

/// i2m 转换配置中的下拉字段
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum I2mSelectField {
    /// 调色板算法
    Palette,
    /// key 映射
    KeyMode,
    /// 音符长度策略
    NoteLengthMode,
    /// 重采样算法
    ResizeAlgorithm,
    /// 颜色匹配口径
    ColorIdMethod,
    /// 混合模式
    Blend,
}
