//! 工具栏工具选择与音符编辑操作
//!
//! 包括工具选择、精度同步、撤销/重做、量化、变速、翻转、移调、分割/合并等。
//!
//! 子模块组织（保持本文件 ≤600 行）：
//! - `note_ops`: 逐音符独立变换（量化/变速/翻转/移调）
//! - `note_group_ops`: 成组类操作（连奏/分割合并）
//! - `view_gate`: 批量操作的**视图仲裁闸门**（钢琴卷帘 / 工程走带的作用域隔离）

use super::ToolbarHandler;
use crate::root::Root;

mod note_group_ops;
mod note_ops;
mod view_gate;

impl ToolbarHandler {
    /// 同步工具状态到编辑器
    pub(crate) fn sync_toolbar_tool_state(&self, root: &mut Root, event: &crate::toolbar::Event) {
        if let crate::toolbar::Event::ToolSelected(tool) = event {
            root.editor.set_tool(*tool);
            root.editor.editor_state.line_tool.set_arc_mode(false);
        }
        // 面板内选择工具：把工具栏已更新的 current_tool / fill_enabled 镜像到编辑器。
        // 注意：`view_arrangement` 每帧会用 `editor.editor_state.current_tool()` 反向覆盖
        // `toolbar.current_tool`，若此处不同步到编辑器，面板选择就会被瞬间覆盖、
        // 表现为「点了工具却不切换」。这是与上一条 `ToolSelected` 完全一致的处理路径。
        match event {
            crate::toolbar::Event::ToolPanelItemSelected(_) => {
                root.editor.set_tool(root.toolbar.current_tool);
                root.editor
                    .editor_state
                    .set_fill_enabled(root.toolbar.fill_enabled);
                root.editor
                    .editor_state
                    .line_tool
                    .set_arc_mode(root.toolbar.arc_mode);
            }
            // 再次点击已启用条目：先镜像「选择」结果，再落下该工具的设置副作用。
            crate::toolbar::Event::ToolPanelItemSettingsRequested(item) => match item {
                crate::toolbar::ToolPanelItem::FillBucket => {
                    // 颜料桶的设置 = 「分音符填充」面板（工具栏侧已确保填充开启）。
                    root.editor
                        .editor_state
                        .set_fill_enabled(root.toolbar.fill_enabled);
                    root.open_fill_division_dialog();
                    tracing::info!("Root: 打开分音符填充面板（悬浮条再次点击颜料桶）");
                }
                _ => {
                    // 画刷 / 形状等：镜像工具与填充状态；设置下拉的开关由工具栏侧处理。
                    root.editor.set_tool(root.toolbar.current_tool);
                    root.editor
                        .editor_state
                        .set_fill_enabled(root.toolbar.fill_enabled);
                    root.editor
                        .editor_state
                        .line_tool
                        .set_arc_mode(root.toolbar.arc_mode);
                }
            },
            _ => {}
        }
        // 颜料桶填充模式开关（仅曲线工具激活时可操作，非 Curve 时按钮禁用）
        if let crate::toolbar::Event::FillToggled(enabled) = event {
            root.editor.editor_state.set_fill_enabled(*enabled);
            tracing::info!("Root: 颜料桶填充模式切换为 {}", enabled);
        }
        // 形状工具类型切换（矩形/圆/三角）：把工具栏 current_shape 同步到编辑器
        if let crate::toolbar::Event::ShapeTypeSelected(shape) = event {
            let kind = match shape {
                crate::toolbar::ShapeType::Rectangle => lumino_editor_state::ShapeKind::Rectangle,
                crate::toolbar::ShapeType::Circle => lumino_editor_state::ShapeKind::Circle,
                crate::toolbar::ShapeType::Triangle => lumino_editor_state::ShapeKind::Triangle,
            };
            root.editor.editor_state.shape_tool.set_shape_kind(kind);
            tracing::debug!("Root: 形状工具类型切换为 {:?}", kind);
        }
        // DEBT-17：换工具前可能已把过期刀清掉，通知在这里转 toast
        root.drain_mould_notice();
    }

    /// 同步吸附规格到编辑器
    ///
    /// `snap_precision` 仍是所有绘制/拖动消费者的 tick 缓存；这里只把「设置源」
    /// 从旧 `NotePrecision` 换成 `SnapSpec`。
    pub(crate) fn sync_toolbar_precision(&self, root: &mut Root, event: &crate::toolbar::Event) {
        let spec = match event {
            crate::toolbar::Event::SnapSpecChanged(spec) => Some(*spec),
            crate::toolbar::Event::PrecisionChanged(precision) => {
                Some(lumino_core::SnapSpec::from_legacy(*precision, None))
            }
            _ => None,
        };
        if let Some(spec) = spec {
            let ppq = root.editor.editor_state.view.ppq;
            let ticks = spec.ticks(ppq) as f32;
            root.editor.set_snap_spec(spec);
            root.editor.set_default_note_length(ticks);
            tracing::debug!(
                "Root: 吸附规格 {:?} 同步为 {} ticks (PPQ={})",
                spec,
                ticks,
                ppq
            );
        }
    }

    /// 同步自动滚动模式到编辑器
    pub(crate) fn sync_auto_scroll_mode(&self, root: &mut Root, event: &crate::toolbar::Event) {
        if matches!(event, crate::toolbar::Event::AutoScrollModeChanged) {
            // 同步自动滚动模式到 editor（toolbar 已经切换了模式，这里同步到 editor）
            root.editor
                .set_auto_scroll_config(lumino_core::storage::config::AutoScrollConfig {
                    mode: root.toolbar.auto_scroll_mode,
                    ..root.editor.editor_state.auto_scroll
                });
            tracing::debug!(
                "Root: 自动滚动模式同步为 {:?}",
                root.toolbar.auto_scroll_mode
            );
        }
    }

    /// 洋葱皮显示范围：未接入的「指定音轨」给一次明确提示
    ///
    /// 工具栏不持有 Toast（它只改自身状态），所以「点了但功能没做」这件事必须在
    /// root 层说清楚——否则用户点完菜单什么都不发生，会当成 bug 而不是"待接入"。
    /// 已接入的模式无需额外处理：`Toolbar::update` 已写好状态，渲染侧经指纹取用。
    pub(crate) fn sync_onion_skin_mode(&self, root: &mut Root, event: &crate::toolbar::Event) {
        if let crate::toolbar::Event::OnionSkinModeSelected(mode) = event
            && !mode.is_implemented()
        {
            root.toast.push(
                crate::toast::ToastLevel::Info,
                lumino_core::tr!("「指定音轨」的洋葱皮暂未接入，请先用全部 / 上一个 / 下一个"),
            );
        }
    }

    /// 处理撤销/重做
    pub(crate) fn handle_toolbar_undo_redo(&self, _root: &mut Root, event: &crate::toolbar::Event) {
        if matches!(event, crate::toolbar::Event::Undo) {
            tracing::info!("Root: 触发撤销操作");
            crate::event::emit(crate::event::Event::Menu(crate::event::menu::Event::Edit(
                crate::event::menu::edit::Event::Undo,
            )));
        }
        if matches!(event, crate::toolbar::Event::Redo) {
            tracing::info!("Root: 触发重做操作");
            crate::event::emit(crate::event::Event::Menu(crate::event::menu::Event::Edit(
                crate::event::menu::edit::Event::Redo,
            )));
        }
    }

    /// 处理协作对话框
    pub(crate) fn handle_toolbar_collaboration(
        &self,
        _root: &mut Root,
        event: &crate::toolbar::Event,
    ) {
        if matches!(event, crate::toolbar::Event::OpenCollaborationDialog) {
            tracing::info!("Root: 触发打开协作对话框");
            crate::event::emit(crate::event::Event::Window(
                crate::event::window::Event::open_collaboration_dialog(),
            ));
        }
    }

    /// 处理内存监控对话框
    pub(crate) fn handle_toolbar_memory_monitor(
        &self,
        _root: &mut Root,
        event: &crate::toolbar::Event,
    ) {
        if matches!(event, crate::toolbar::Event::OpenMemoryMonitorDialog) {
            tracing::info!("Root: 触发打开内存监控对话框");
            crate::event::emit(crate::event::Event::Window(
                crate::event::window::Event::open_memory_monitor_dialog(),
            ));
        }
    }

    /// 处理「音符画设置」对话框（悬浮条右端齿轮按钮 → 独立 OS 窗口）
    ///
    /// 与内存监控 / 协作同一条路径：工具栏事件只作**信道**，开窗交给 Runner。
    /// Runner 侧对同类型窗口做去重（已开则聚焦，不叠第二个窗口）。
    pub(crate) fn handle_toolbar_draw_settings(
        &self,
        _root: &mut Root,
        event: &crate::toolbar::Event,
    ) {
        if matches!(event, crate::toolbar::Event::OpenDrawSettingsDialog) {
            tracing::info!("Root: 触发打开音符画设置对话框");
            crate::event::emit(crate::event::Event::Window(
                crate::event::window::Event::open_draw_settings_dialog(),
            ));
        }
    }

    /// 处理「形状抽屉」独立窗口请求（DRAW-033B0）。
    ///
    /// 与音符画设置同一条信道：Root 只发窗口事件，开窗/去重由 Runner 负责。
    /// 正式发布构建不编译该入口（`release` profile）。
    #[cfg(lumino_shape_drawer_entry)]
    pub(crate) fn handle_toolbar_shape_drawer(
        &self,
        _root: &mut Root,
        event: &crate::toolbar::Event,
    ) {
        if matches!(event, crate::toolbar::Event::OpenShapeDrawerDialog) {
            tracing::info!("Root: 触发打开形状抽屉");
            crate::event::emit(crate::event::Event::Window(
                crate::event::window::Event::open_shape_drawer_dialog(),
            ));
        }
    }

    /// 处理「撤销历史」独立窗口请求（DRAW-035）。
    pub(crate) fn handle_toolbar_history(&self, _root: &mut Root, event: &crate::toolbar::Event) {
        if matches!(event, crate::toolbar::Event::OpenHistoryDialog) {
            tracing::info!("Root: 触发打开撤销历史");
            crate::event::emit(crate::event::Event::Window(
                crate::event::window::Event::open_history_dialog(),
            ));
        }
    }
}
