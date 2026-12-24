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
    /// 时为整段选区，否则为右键行自身；保持卷帘选区时为空），`tick`/`track`/`note`
    /// 为右键上下文行，`x`/`y` 为面板局部坐标（菜单定位快照）。
    EventListContextMenuOpened {
        /// 右键行生效选区中的音符目标（非音符行忽略，可为空）
        notes: Vec<EventListNoteTarget>,
        /// 右键行目标 tick
        tick: u32,
        /// 右键行目标文档音轨索引（None = 无音轨）
        track: Option<u16>,
        /// 右键行关联音符（None = 非音符事件；粘贴锚点取其结束 tick）
        note: Option<NoteEvent>,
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
    /// 本轮仅入口占位：处理器只关菜单，不执行真实插入（语义后续定）。
    EventListContextMenuInsertClicked(EventListInsertPosition),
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
