//! 右侧栏面板内容（图片转 MIDI / 素材库 / 钢琴瀑布流 / 事件列表）与动作通道。
//!
//! 面板几何与生产一致：总宽 `panel_width` = 左侧 6px 拖拽手柄 + 内容区
//! `panel_width - 6`，右侧是固定 48px 图标列。内容区整块进入占用列表
//! （拖拽手柄除外），点击不会再落到下层 上一代 的同名控件；滚动由各面板自己的
//! `ScrollArea` 处理。
//!
//! 动作一帧只保留第一个（先到先得），避免面板重排时新控件被同一帧的点击连带
//! 触发；素材拖出只在**按下瞬间**回传 `MaterialDragStarted`，跟随预览与松手
//! 放置继续由 上一代 编辑器状态机驱动。

use egui::{Id, Rect};

use super::model::{
    EventListDetailField, EventListEditableKind, EventListFilterKind, EventListNoteRef,
    EventListRowAnchorModel, EventListRowRef, EventListScopeModel, RightSidebarPanelModel,
};
use crate::icons::IconCache;

mod event_list;
mod hits;
mod i2m;
mod materials;
mod waterfall;
mod widgets;

pub use hits::{button_rect, clear_panel_rect, field_rect, panel_rect, rect};
pub(crate) use hits::{clear_rects, record_rect, set_panel_rect};

/// 便于测试：事件列表当前选中的行下标（按升序；未选中为空）。
pub fn event_list_selected_rows(ctx: &egui::Context) -> Vec<usize> {
    event_list::selected_rows(ctx)
}

const ACTION_ID: &str = "lumino.right-sidebar.action";

/// 右侧栏面板产生的动作（不依赖 上一代）。
#[derive(Debug, Clone, PartialEq)]
pub enum RightSidebarAction {
    /// 点击图标列按钮（切换/展开对应面板）。
    RailClicked(super::model::RightSidebarPanelKind),
    /// 按下 6px 缩放手柄（开始拖拽面板宽度）。
    ResizeStarted,
    /// 松开缩放手柄（结束拖拽）。
    ResizeEnded,
    /// 点击「选择图片文件」。
    SelectImageFile,
    /// 配置文本变化（原样回传，生产负责合法性校验）。
    I2mConfigTextChanged {
        /// 字段。
        field: super::model::I2mField,
        /// 新文本。
        text: String,
    },
    /// 调色板算法切换（兼容旧动作）。
    I2mPaletteChanged(usize),
    /// 算法下拉切换（DRAW-030）。
    I2mSelectionChanged {
        /// 字段。
        field: super::model::I2mSelectField,
        /// 新下标。
        index: usize,
    },
    /// 点击「转换为 MIDI」。
    ConvertClicked,
    /// 开合「添加素材」下拉菜单。
    MaterialAdd,
    /// 选择添加下拉菜单项。
    MaterialMenu(super::model::MaterialMenuKind),
    /// 素材项按下（开始拖出到卷帘）。
    MaterialDragStarted(usize),
    /// 素材项右键（面板局部坐标，用于定位菜单）。
    MaterialContextMenuOpened {
        /// 素材列表索引。
        index: usize,
        /// 面板局部坐标 x。
        x: f32,
        /// 面板局部坐标 y。
        y: f32,
    },
    /// 关闭素材右键菜单（点击空白 / 覆盖背景）。
    MaterialContextMenuClosed,
    /// 点击素材右键菜单项。
    MaterialContextMenuItemClicked {
        /// 素材列表索引。
        index: usize,
        /// 菜单项。
        item: super::model::MaterialContextMenuItem,
    },
    /// 素材重命名输入变化。
    MaterialRenameInput(String),
    /// 确认素材重命名（回车）。
    MaterialRenameConfirmed,
    /// 事件列表作用范围切换。
    EventListScopeChanged(EventListScopeModel),
    /// 事件列表筛选项切换（`enabled` 为目标勾选状态）。
    EventListFilterToggled {
        /// 筛选项类型。
        kind: EventListFilterKind,
        /// 目标勾选状态（当前勾选值的取反）。
        enabled: bool,
    },
    /// 事件列表翻页（−1 = 上一页，+1 = 下一页）。
    EventListPageMoved(i32),
    /// 点击事件列表行（跳转到目标 tick / 音轨，并可按值选中音符）。
    EventListRowClicked {
        /// 目标 tick。
        tick: u32,
        /// 目标音轨。
        track: Option<u16>,
        /// 关联音符摘要。
        note: Option<EventListNoteRef>,
    },
    /// 事件列表行选中变化（拖动框选）：携带选中行中的音符，用于同步卷帘多选。
    EventListSelectionChanged {
        /// 选中行关联的音符目标（非音符行忽略，可为空）。
        notes: Vec<super::model::EventListSelectionNote>,
        /// 是否来自拖动框选（true=批量拖动；false=单点）。
        from_drag: bool,
        /// 是否为本次拖动框选的开始帧（重置自动适配回缩基线）。
        drag_started: bool,
    },
    /// 事件列表行右键：打开上下文菜单。`notes` 为右键行生效选区（行在既有选区内
    /// 时为整段选区，否则为右键行自身；保持卷帘选区时为空），`x`/`y` 为面板局部坐标。
    EventListContextMenuOpened {
        /// 右键行生效选区中的音符目标（非音符行忽略，可为空）。
        notes: Vec<super::model::EventListSelectionNote>,
        /// 右键行目标 tick。
        tick: u32,
        /// 右键行目标音轨（`None` = 全局事件 / 无音轨）。
        track: Option<u16>,
        /// 右键行关联音符摘要（非音符行为 `None`）。
        note: Option<super::model::EventListNoteRef>,
        /// 右键行排序锚（插入建壳落点/通道继承；行无效时为 `None`）。
        anchor: Option<EventListRowAnchorModel>,
        /// 右键行为空壳时的会话 id（删除菜单项据此丢弃空壳）。
        shell: Option<u64>,
        /// 面板局部坐标 x。
        x: f32,
        /// 面板局部坐标 y。
        y: f32,
    },
    /// 关闭事件列表右键菜单（点击空白 / Esc）。
    EventListContextMenuClosed,
    /// 点击事件列表右键菜单项。
    EventListContextMenuItemClicked(super::model::EventListMenuItemKind),
    /// 点击事件列表右键菜单「插入」子菜单项（在前方 / 在后方）。
    EventListContextMenuInsertClicked(super::model::EventListInsertPosition),
    /// 单击类型格选了新类型（真实行转换删原事件转壳；空壳只设待填种类）。
    EventListRowTypeChanged {
        /// 目标行引用。
        target: EventListRowRef,
        /// 目标行排序锚（新空壳紧邻原位置用）。
        anchor: EventListRowAnchorModel,
        /// 选中的新类型。
        to: EventListEditableKind,
    },
    /// 详情格编辑提交（真实行写回、空壳暂存待物化）。
    EventListDetailCellEdited {
        /// 目标行引用。
        target: EventListRowRef,
        /// 被编辑格子字段。
        field: EventListDetailField,
        /// 提交值（UI 已按格 min/max 钳制）。
        value: i32,
    },
}

// 记录 / 取走本帧要回传给生产的动作（一帧只保留第一个）。
crate::action_slot::define_action_channel!(RightSidebarAction, ACTION_ID);

/// 绘制 6px 缩放手柄并接管拖拽（按下/松开 → 生产侧 start/end_resize）。
///
/// 宽度跟随由宿主处理：宿主在 `CursorMoved` 里调
/// `RightSidebar::update_resize_position`，这里只需正确发出起止信号。
pub fn show_handle(ui: &egui::Ui, rect: Rect, resizing: bool) {
    ui.painter().rect_filled(
        rect,
        0,
        if resizing {
            crate::theme::accent_strong()
        } else {
            crate::theme::panel_bg()
        },
    );
    let response = ui.interact(
        rect,
        Id::unique("lumino.right-sidebar.handle"),
        egui::Sense::click_and_drag(),
    );
    let response = response.on_hover_cursor(egui::CursorIcon::ResizeHorizontal);

    // 起止信号必须**成对**发出：不能依赖生产状态 `resizing` 的时序——宿主在鼠标
    // 松开时会先走释放兜底直接 `end_resize()`，等到下一帧 `resizing` 已经是 false，
    // 就再也发不出 Ended。这里用 egui 自己的边沿状态。
    let dragging_id = Id::unique("lumino.right-sidebar.handle.dragging");
    let started = ui
        .ctx()
        .data(|d| d.get_temp::<bool>(dragging_id))
        .unwrap_or(false);
    let down = response.is_pointer_button_down_on();
    if down && !started {
        ui.ctx().data_mut(|d| d.insert_temp(dragging_id, true));
        push_action(ui.ctx(), RightSidebarAction::ResizeStarted);
    } else if !down && started {
        ui.ctx().data_mut(|d| d.insert_temp(dragging_id, false));
        push_action(ui.ctx(), RightSidebarAction::ResizeEnded);
    }

    // 手柄由 egui 独占（本函数末尾把它计入占用列表），按下/松开只发一次起止信号。
    super::menu::extend_blocked(ui.ctx(), [rect]);
}

/// 绘制面板内容（`rect` = 手柄右侧的内容区）。
pub fn show(ui: &mut egui::Ui, rect: Rect, panel: &RightSidebarPanelModel, icons: &mut IconCache) {
    ui.painter().rect_filled(rect, 0, crate::theme::panel_bg());
    clear_rects(ui.ctx());
    match panel {
        RightSidebarPanelModel::ImageToMidi(model) => i2m::show(ui, rect, model),
        RightSidebarPanelModel::Materials(model) => materials::show(ui, rect, model, icons),
        RightSidebarPanelModel::PianoWaterfall(model) => waterfall::show(ui, rect, model),
        RightSidebarPanelModel::EventList(model) => event_list::show(ui, rect, model, icons),
    }
    // 内容区整块占用：点击 / 滚轮只给 egui。拖拽手柄（内容区左侧 6px）由
    // `show_handle` 单独占用并发信号，不在本矩形内。
    super::menu::extend_blocked(ui.ctx(), [rect]);
}
