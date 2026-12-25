//! 通用右键菜单模板：参数化生成 + 统一行为/样式（钢琴卷帘为参照实现）。
//!
//! 调用方只给：锚点位置、可用矩形、分组条目（文案/图标/可用性/说明）、
//! 模式与盐值；模板负责独立前景图层绘制、实测宽度、贴边翻转、hover/按下
//! 底色、禁用光标与说明、键盘焦点环、溢出滚轮滚动条、外点/Esc 关闭与
//! 占用登记。菜单打开状态（位置/条目/可用性快照）仍归各调用方持有。
//! 配色跟随当前主题（见 `palette.rs`）：面板底/正文/hover/置灰/选中等
//! 全部从主题色板派生，暗色亮色主题自动黑白翻转，不再硬编码深色。
//!
//! 内置重开：菜单打开期间在可用区内任意位置再次右键单击，模板把锚点
//! 移到本次光标处原地重开（目标/条目不变，焦点与滚动归零），随后淡入
//! 动画（与首次打开同一路径）。面板外点选其他目标的换目标重开仍由各
//! 子控件既有路径负责；模板不重定向目标。
//!
//! 一级子菜单内置：条目 `submenu` 非空即父项，悬停 / 点击 / 键盘
//! `Enter`·`→` 展开（子面板紧贴右侧、贴边翻转，配色与主面板同源），
//! `Enter` 于子项确认、回车于父项只展开不回传；子项仅一层、不滚动。
//!
//! 延后收编：标题栏菜单栏（带悬停切换标签语义）暂未迁入。
//!
//! DEBT-22：本模块是全部右键菜单的唯一实现（绘制逻辑单份），
//! 新增右键菜单必须经此模板，禁止再手写第五套背板/翻转/置灰逻辑。

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::time::Duration;

use egui::{FontId, Pos2, Rect, Vec2};

use crate::chrome::right_panel::record_rect;
use crate::icons::{Icon, IconCache};

mod geometry;
mod palette;
mod render;
mod submenu;

pub use geometry::{GroupLayout, MenuGeometryParams, MenuLayout, item_rect, place, submenu_place};
pub(crate) use palette::MenuPalette;

/// 文字行高（钢琴卷帘同款）。
pub(crate) const ROW_H: f32 = 24.0;
/// 行内左右留白。
pub(crate) const ROW_PAD: f32 = 6.0;
/// 文字行内图标边长。
pub(crate) const ICON: f32 = 16.0;
/// 图标与文字的间距。
pub(crate) const ICON_GAP: f32 = 8.0;
/// 面板内边距。
pub(crate) const PADDING: f32 = 8.0;
/// 组间分隔线占位（1px 线 + 上下各 4px）。
pub(crate) const SEPARATOR_H: f32 = 9.0;
/// 弹出位置相对光标锚点的偏移（全部右键菜单统一：面板左上角落在光标东南 16px）。
pub(crate) const OFFSET: f32 = 16.0;
/// 菜单文字字号。
pub(crate) const TEXT_SIZE: f32 = 12.0;
/// 打开 / 重开淡入动画时长（秒；与开关动画同档 120ms）。
pub(crate) const OPEN_ANIM_SECS: f64 = 0.12;
/// 图标列模式的单列行宽（按钮宽，与既有侧栏/素材菜单一致）。
const ICON_COLUMN_WIDTH: f32 = 40.0;

/// 全部右键菜单配色一律由 [`MenuPalette`] 从当前主题派生（见 `palette.rs`）；
/// 此处仅保留与颜色无关的几何常量。
/// 滚动条宽度。
pub(crate) const SCROLL_BAR_W: f32 = 3.0;
/// 滚动条与内容右缘的间距。
pub(crate) const SCROLL_BAR_GAP: f32 = 3.0;

/// 菜单外形模式。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuMode {
    /// 图标 + 文字行（全部右键菜单现行形态）：宽度按最长文案实测。
    Text,
    /// 纯图标列：固定窄宽，文案为悬停提示（保留模式，当前无调用方）。
    IconColumn,
}

/// 单条菜单项（由调用方在打开时快照）。
#[derive(Debug, Clone, PartialEq)]
pub struct MenuItemSpec {
    /// 显示文本（文字行式直接显示；图标列式为悬停提示）。
    pub label: String,
    /// 图标（`None` = 纯文字行；图标列式应给出）。
    pub icon: Option<Icon>,
    /// 是否可点（不可点时置灰 + 不响应点击）。
    pub enabled: bool,
    /// 是否为当前值行（强调色填充底，优先于悬停/按下底色；数值选择器用）。
    pub selected: bool,
    /// 置灰原因说明（可用时应为空；非空时悬停展示）。
    pub hint: String,
    /// 矩形记录键（bands 测试 / 诊断查询用；`None` = 不记录）。
    pub record_key: Option<String>,
    /// 一级子菜单（非空 = 父项：行尾画展开指示，悬停/点击展开；子项不再展开）。
    pub submenu: Vec<MenuItemSpec>,
}

impl MenuItemSpec {
    /// 构造条目（记录键默认不记，测试需要时用 [`Self::with_record_key`] 设置）。
    pub fn new(label: String, icon: Option<Icon>, enabled: bool, hint: String) -> Self {
        Self {
            label,
            icon,
            enabled,
            selected: false,
            hint,
            record_key: None,
            submenu: Vec::new(),
        }
    }

    /// 设置一级子菜单后返回自身（仅文字模式生效）。
    pub fn with_submenu(mut self, submenu: Vec<MenuItemSpec>) -> Self {
        self.submenu = submenu;
        self
    }

    /// 标记为当前值行（强调色填充底）后返回自身。
    pub fn with_selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    /// 设置矩形记录键后返回自身。
    pub fn with_record_key(mut self, key: impl Into<String>) -> Self {
        self.record_key = Some(key.into());
        self
    }
}

/// 一次菜单打开请求（全部为窗口逻辑坐标）。
pub struct MenuRequest<'a> {
    /// 锚点（光标点或期望角点对应的点；面板落点 = 锚点 + `offset`，贴边翻转）。
    pub position: Pos2,
    /// 可放置菜单的区域（窗口坐标；高度不足时面板钳高并滚动）。
    pub available: Rect,
    /// 分组条目（组间画分隔线；空组应由调用方过滤，模板亦会跳过）。
    pub groups: &'a [Vec<MenuItemSpec>],
    /// 外形模式。
    pub mode: MenuMode,
    /// 盐值：图层 id / 焦点状态 / 布局缓存的命名空间（同一浮层跨帧必须一致）。
    pub salt: &'static str,
    /// 锚点到面板左上角的偏移（右键菜单统一用 [`OFFSET`]：光标东南 16px；
    /// 仅数值选择器这类非右键子弹层按行锚定，可传其他值）。
    pub offset: f32,
    /// 面板矩形记录键（`None` = 不记录）。
    pub panel_record_key: Option<&'static str>,
    /// 背板（`available`）矩形记录键（`None` = 不记录）。
    pub backdrop_record_key: Option<&'static str>,
}

/// 菜单本帧结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuOutcome {
    /// 条目被点中 / 键盘确认（下标为分组摊平序）。
    Clicked(usize),
    /// 子菜单项被点中 / 键盘确认（`parent`/`child` 均为摊平序下标）。
    SubmenuClicked {
        /// 父项下标（分组摊平序）。
        parent: usize,
        /// 子项下标（父项 `submenu` 内的顺序）。
        child: usize,
    },
    /// 应关闭（面板外主键点击 / Esc）。
    Closed,
}

/// 键盘焦点、滚动位置与模板内置重开状态（位置 / 条目指纹变了整项归零；
/// 同一打开态保持；产出点击/关闭结果的帧由调用方清掉本项，防同指纹
/// 重开时残留上次的锚点覆盖）。
#[derive(Debug, Clone, Copy, PartialEq, Default)]
struct MenuFocus {
    fingerprint: u64,
    row: usize,
    /// 是否用过键盘（鼠标浏览时不画聚焦框）。
    keyboard: bool,
    /// 内容滚动偏移（像素）。
    scroll: f32,
    /// 内置重开锚点覆盖（本次右键光标；调用方位置不变时生效，
    /// 调用方位置一变指纹即变、整项归零，覆盖自动失效）。
    anchor_override: Option<Pos2>,
    /// 本次打开 / 重开的时刻（egui 时间，秒；淡入动画起点）。
    opened_at: f64,
    /// 当前展开的子菜单父项下标（摊平序；`None` = 全收起）。
    open_submenu: Option<usize>,
    /// 子菜单键盘焦点行（父项内下标）。
    submenu_row: usize,
}

fn focus_id(salt: &str) -> egui::Id {
    egui::Id::unique(("lumino.context-menu.focus", salt))
}

fn layout_id(salt: &str) -> egui::Id {
    egui::Id::unique(("lumino.context-menu.layout", salt))
}

/// 条目集指纹：盐值 + 锚点 + 各条文案/图标/可用性（任一变化即重置焦点）。
fn fingerprint(salt: &str, position: Pos2, flat: &[&MenuItemSpec]) -> u64 {
    let mut hasher = DefaultHasher::new();
    salt.hash(&mut hasher);
    position.x.to_bits().hash(&mut hasher);
    position.y.to_bits().hash(&mut hasher);
    for spec in flat {
        spec.label.hash(&mut hasher);
        spec.icon.hash(&mut hasher);
        spec.enabled.hash(&mut hasher);
        spec.selected.hash(&mut hasher);
        spec.submenu.len().hash(&mut hasher);
        for child in &spec.submenu {
            child.label.hash(&mut hasher);
            child.icon.hash(&mut hasher);
            child.enabled.hash(&mut hasher);
            child.selected.hash(&mut hasher);
        }
    }
    hasher.finish()
}

fn load_focus(ctx: &egui::Context, salt: &str, key: u64, now: f64) -> MenuFocus {
    ctx.data(|d| d.get_temp::<MenuFocus>(focus_id(salt)))
        .filter(|focus| focus.fingerprint == key)
        .unwrap_or(MenuFocus {
            fingerprint: key,
            opened_at: now,
            ..MenuFocus::default()
        })
}

fn store_focus(ctx: &egui::Context, salt: &str, focus: &MenuFocus) {
    ctx.data_mut(|d| d.insert_temp(focus_id(salt), *focus));
}

fn clear_focus(ctx: &egui::Context, salt: &str) {
    ctx.data_mut(|d| d.remove_temp::<MenuFocus>(focus_id(salt)));
}

/// 淡入进度（ease-out 三次）：打开 / 重开后 [`OPEN_ANIM_SECS`] 内 0→1。
fn anim_alpha(now: f64, opened_at: f64) -> f32 {
    let t = ((now - opened_at) / OPEN_ANIM_SECS).clamp(0.0, 1.0) as f32;
    1.0 - (1.0 - t).powi(3)
}

/// 内置重开探测：可用区内的副键按下（本帧 `secondary_pressed`）。
///
/// 不认松开帧的 `secondary_clicked`：宿主的刷新帧会在按下后立刻结算一帧
/// （`about_to_wait` 排空补帧 / 播放期连续重绘），松开判定随即要跨帧满足
/// egui 的按压时长（0.8s）与漂移（6pt）门槛——持键稍偏即被作废，表现为
/// 「右键有时不开菜单」。按下帧判定与画布右键开菜单（宿主按下直连）同口径，
/// 对刷新帧插入免疫。开菜单那一次右键的按下若在本帧菜单出现之前已被下层
/// 消费，不会被重放（锚点覆盖同位，见 `show` 的指纹重置）；与外点关闭同理。
fn secondary_reopen_pos(ctx: &egui::Context, available: Rect) -> Option<Pos2> {
    ctx.input(|input| {
        input
            .pointer
            .secondary_pressed()
            .then(|| input.pointer.interact_pos())
            .flatten()
            .filter(|pos| available.contains(*pos))
    })
}

/// 本帧菜单几何（供测试与诊断取用；盐值与 `show` 的请求一致）。
pub fn cached_layout(ctx: &egui::Context, salt: &str) -> Option<MenuLayout> {
    ctx.data(|d| d.get_temp::<MenuLayout>(layout_id(salt)))
}

/// 单列行宽：文字行式按最长文案 galley 实测（CJK / 拉丁同一套度量）；
/// 图标列式固定钮宽。
fn row_width(ui: &egui::Ui, mode: MenuMode, flat: &[&MenuItemSpec]) -> f32 {
    match mode {
        MenuMode::IconColumn => ICON_COLUMN_WIDTH,
        MenuMode::Text => {
            let mut text = 0.0_f32;
            for spec in flat {
                let galley = ui.painter().layout_no_wrap(
                    spec.label.clone(),
                    FontId::proportional(TEXT_SIZE),
                    // 仅借其度量版面：颜色取主题正文色，与最终绘制同源。
                    crate::theme::text(),
                );
                // 父项行尾另有展开指示位（图标 + 间距须提前让宽，防裁切）。
                let slot = if spec.submenu.is_empty() {
                    0.0
                } else {
                    ICON + ICON_GAP
                };
                text = text.max(galley.size().x + slot);
            }
            let icon_slot = if flat.iter().any(|spec| spec.icon.is_some()) {
                ICON + ICON_GAP
            } else {
                0.0
            };
            ROW_PAD * 2.0 + icon_slot + text
        }
    }
}

/// 指针在面板上时用滚轮滚动菜单（面板放得下时不拦截）。
fn apply_wheel(ctx: &egui::Context, layout: &MenuLayout, focus: &mut MenuFocus) {
    if layout.max_scroll() <= 0.0 {
        return;
    }
    let Some(pointer) = ctx.input(|i| i.pointer.hover_pos()) else {
        return;
    };
    if !layout.panel.contains(pointer) {
        return;
    }
    // 读取后清零（与 `ScrollArea` 同口径）：不消费的话，滚动量会在后续帧
    // 反复生效，滚一格就连滚 150ms。
    let delta = ctx.input_mut(|i| {
        let delta = i.smooth_scroll_delta.y;
        i.smooth_scroll_delta = Vec2::ZERO;
        delta
    });
    if delta != 0.0 {
        focus.scroll = (focus.scroll - delta).clamp(0.0, layout.max_scroll());
        // 焦点跟着视口走：滚轮之后按上下键应从看见的第一行继续，而不是跳回顶部。
        focus.row = layout.row_at(focus.scroll);
    }
}

/// 键盘导航：上下移动、回车触发；置灰行可停留但回车无效（与钢琴卷帘一致）。
/// 子菜单展开时方向键改在子项内移动：`←` 收起、`Enter` 确认子项；
/// 主菜单层 `Enter`/`→` 命中父项只展开不回传点击。
///
/// 返回主菜单焦点行是否被方向键移动（只有移动时才需要把焦点行滚进视口；
/// 否则滚轮滚动会被"焦点行在视口外"误判成需要回滚）。
fn apply_keyboard(
    ctx: &egui::Context,
    flat: &[&MenuItemSpec],
    focus: &mut MenuFocus,
    outcome: &mut Option<MenuOutcome>,
) -> bool {
    if flat.is_empty() {
        return false;
    }
    let (down, up, left, right, confirm) = ctx.input(|i| {
        (
            i.key_pressed(egui::Key::ArrowDown),
            i.key_pressed(egui::Key::ArrowUp),
            i.key_pressed(egui::Key::ArrowLeft),
            i.key_pressed(egui::Key::ArrowRight),
            // 只认回车：空格在编辑器里另有语义（播放 / 停止），不能拿来确认菜单。
            i.key_pressed(egui::Key::Enter),
        )
    });
    if !(down || up || left || right || confirm) {
        return false;
    }
    focus.keyboard = true;
    focus.row = focus.row.min(flat.len() - 1);
    // 子菜单展开层：焦点在子项内，上下只在子项间走，不动主焦点行。
    if let Some(parent) = focus.open_submenu
        && let Some(children) = flat.get(parent).map(|spec| &spec.submenu)
        && !children.is_empty()
    {
        if left {
            focus.open_submenu = None;
            focus.submenu_row = 0;
        } else {
            if down {
                focus.submenu_row = (focus.submenu_row + 1).min(children.len() - 1);
            }
            if up {
                focus.submenu_row = focus.submenu_row.saturating_sub(1);
            }
            if confirm
                && let Some(child) = children.get(focus.submenu_row)
                && child.enabled
            {
                *outcome = Some(MenuOutcome::SubmenuClicked {
                    parent,
                    child: focus.submenu_row,
                });
            }
        }
        return false;
    }
    if down {
        focus.row = (focus.row + 1).min(flat.len() - 1);
    }
    if up {
        focus.row = focus.row.saturating_sub(1);
    }
    if let Some(spec) = flat.get(focus.row)
        && spec.enabled
        && !spec.submenu.is_empty()
    {
        // 父项：Enter/→ 只展开（再按 Enter 由上方子菜单层确认子项）。
        if confirm || right {
            focus.open_submenu = Some(focus.row);
            focus.submenu_row = 0;
        }
    } else if confirm
        && let Some(spec) = flat.get(focus.row)
        && spec.enabled
    {
        *outcome = Some(MenuOutcome::Clicked(focus.row));
    }
    down || up
}

/// 键盘移动后把焦点行滚进视口。
fn ensure_visible(layout: &MenuLayout, row: usize, scroll: &mut f32) {
    let Some(top) = layout.row_top(row) else {
        return;
    };
    let viewport = layout.content.height();
    let row_h = layout.params.row_h;
    if top < *scroll {
        *scroll = top;
    } else if top + row_h > *scroll + viewport {
        *scroll = top + row_h - viewport;
    }
    *scroll = scroll.clamp(0.0, layout.max_scroll());
}

/// 点击画布空白区域关闭（仅左键；与钢琴卷帘一致）。
/// 子菜单展开时其面板同属菜单内，点击不算外点。
fn clicked_outside(
    ctx: &egui::Context,
    available: Rect,
    panel: Rect,
    submenu: Option<Rect>,
) -> bool {
    // 注意：**不能**用 `any_click()`——右键开菜单的那一次右键会被重放进本帧，
    // 菜单会「刚打开就被自己关掉」。
    ctx.input(|input| {
        input
            .pointer
            .primary_clicked()
            .then(|| input.pointer.interact_pos())
            .flatten()
            .is_some_and(|pos| {
                available.contains(pos)
                    && !panel.contains(pos)
                    && !submenu.is_some_and(|rect| rect.contains(pos))
            })
    })
}

/// 绘制菜单并返回本帧结果（无条目 / 几何为空时返回 `None` 且不画）。
pub fn show(ui: &egui::Ui, icons: &mut IconCache, req: &MenuRequest<'_>) -> Option<MenuOutcome> {
    let flat: Vec<&MenuItemSpec> = req.groups.iter().flat_map(|g| g.iter()).collect();
    let group_rows: Vec<usize> = req
        .groups
        .iter()
        .map(|group| group.len())
        .filter(|&count| count > 0)
        .collect();
    if flat.is_empty() || group_rows.is_empty() {
        return None;
    }
    if let Some(key) = req.backdrop_record_key {
        record_rect(ui.ctx(), key.to_owned(), req.available);
    }

    let now = ui.input(|i| i.time);
    let key = fingerprint(req.salt, req.position, &flat);
    let mut focus = load_focus(ui.ctx(), req.salt, key, now);
    // 内置重开：可用区内再次右键 → 锚点移至本次光标、焦点归零、动画重启。
    // 调用方状态（目标/条目）不变；面板外点选其他目标仍由子控件路径换目标。
    if let Some(pos) = secondary_reopen_pos(ui.ctx(), req.available) {
        focus.anchor_override = Some(pos);
        focus.row = 0;
        focus.keyboard = false;
        focus.scroll = 0.0;
        focus.opened_at = now;
        focus.open_submenu = None;
        focus.submenu_row = 0;
    }
    let anchor = focus.anchor_override.unwrap_or(req.position);
    let params = match req.mode {
        MenuMode::Text => MenuGeometryParams::TEXT,
        MenuMode::IconColumn => MenuGeometryParams::ICON_COLUMN,
    };
    let width = row_width(ui, req.mode, &flat);
    let mut layout = place(
        anchor,
        req.available,
        width,
        &group_rows,
        params,
        req.offset,
        focus.scroll,
    );
    if layout.panel.width() <= 0.0 || layout.panel.height() <= 0.0 {
        return None;
    }

    apply_wheel(ui.ctx(), &layout, &mut focus);
    let mut outcome = None;
    let moved = apply_keyboard(ui.ctx(), &flat, &mut focus, &mut outcome);
    if moved {
        ensure_visible(&layout, focus.row, &mut focus.scroll);
    }
    layout.set_scroll(focus.scroll);
    // 悬停扫描赶在渲染前：本帧悬停父项、本帧子面板即展开（无一帧延迟）。
    submenu::apply_hover(ui.ctx(), &flat, &layout, &mut focus);
    let sub_state = submenu::state(
        ui,
        req.mode,
        req.available,
        &flat,
        &layout,
        params,
        &mut focus,
    );
    let submenu_draw = sub_state.as_ref().map(|state| render::SubmenuDraw {
        parent: state.parent,
        specs: &state.specs,
        layout: &state.layout,
        focus_row: focus.keyboard.then_some(focus.submenu_row),
    });
    let submenu_panel = sub_state.as_ref().map(|state| state.layout.panel);

    if let Some(key) = req.panel_record_key {
        record_rect(ui.ctx(), key.to_owned(), layout.panel);
    }
    // 独立图层：菜单覆盖区域内不再命中下层控件（与钢琴卷帘 / 标题栏下拉一致），
    // 同时登记占用矩形兜底首帧 sizing pass 的点击穿透。
    let focus_row = focus.keyboard.then_some(focus.row);
    let alpha = anim_alpha(now, focus.opened_at);
    if alpha < 1.0 {
        // 动画期间节奏重绘（静止界面上淡入不会靠输入事件推进）。
        ui.ctx().request_repaint_after(Duration::from_millis(16));
    }
    let mut hit = render::PanelHit::default();
    let paint = render::PanelPaint {
        focus_row,
        submenu: submenu_draw.as_ref(),
        alpha,
    };
    crate::chrome::floating_panel(ui.ctx(), req.salt, layout.panel, |ui| {
        hit = render::panel(ui, req, &flat, &layout, &paint, icons);
        // 子面板矩形作为附加区域纳入同一前景层（防边缘命中穿透，见 floating_panel）。
        submenu_panel
    });

    // 点击父项 = 展开（悬停已同帧处理，此为键盘/触摸路径的兜底）。
    if let Some(parent) = hit.parent_clicked {
        focus.open_submenu = Some(parent);
    }
    if outcome.is_none() {
        outcome = hit
            .submenu_clicked
            .map(|(parent, child)| MenuOutcome::SubmenuClicked { parent, child });
        if outcome.is_none() {
            outcome = hit.clicked.map(MenuOutcome::Clicked);
        }
    }
    let escape = ui.input(|i| i.key_pressed(egui::Key::Escape));
    if outcome.is_none()
        && (escape || clicked_outside(ui.ctx(), req.available, layout.panel, submenu_panel))
    {
        outcome = Some(MenuOutcome::Closed);
    }
    // 本次会话以点击/关闭收尾即清暂存：防同指纹再次打开时残留上次重开锚点。
    if outcome.is_some() {
        clear_focus(ui.ctx(), req.salt);
    } else {
        store_focus(ui.ctx(), req.salt, &focus);
    }
    ui.ctx()
        .data_mut(|d| d.insert_temp(layout_id(req.salt), layout));
    outcome
}

#[cfg(test)]
mod tests {
    use super::{OPEN_ANIM_SECS, anim_alpha};

    #[test]
    fn anim_alpha_eases_out_over_open_window() {
        assert_eq!(anim_alpha(10.0, 10.0), 0.0, "打开帧必须全透明起步");
        let mid = anim_alpha(10.0 + OPEN_ANIM_SECS * 0.5, 10.0);
        assert!(
            (mid - 0.875).abs() < 0.001,
            "半程 ease-out 应为 0.875，实际 {mid}"
        );
        assert_eq!(
            anim_alpha(10.0 + OPEN_ANIM_SECS, 10.0),
            1.0,
            "窗口结束必须到达终态"
        );
        assert_eq!(
            anim_alpha(9.0, 10.0),
            0.0,
            "时钟回绕/未来起点不得溢出为负不可见增益"
        );
    }
}
