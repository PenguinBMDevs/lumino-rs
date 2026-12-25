//! 编辑器动作与钢琴卷帘上下文菜单处理器
//!
//! 处理 `Message::EditorAction` 与 `Message::PianoRollContextMenu`，
//! 将编辑操作委托给 Editor，并负责播放引擎同步。

use crate::message::EditorAction;
use crate::root::Root;
use crate::toolbar::Popover;
use lumino_core::tr;
use lumino_message::{ContextMenuTarget, PianoRollContextMenuAction, PianoRollContextMenuItem};

mod shape_ops_menu;

impl Root {
    /// 处理编辑器动作
    ///
    /// 返回 `true` 表示音符数据确实发生了变化。
    pub(crate) fn handle_editor_action(&mut self, action: EditorAction) -> bool {
        puffin::profile_function!();
        // 演奏指示线移动与滚动不修改音符数据，直接返回 false，
        // 避免被误判为脏音轨而触发昂贵的后台重生成。
        let is_playhead_or_scroll = matches!(
            action,
            EditorAction::Scrubbed { .. }
                | EditorAction::IndicatorDragStart { .. }
                | EditorAction::IndicatorDragMove { .. }
                | EditorAction::Scrolled { .. }
        );

        // 编辑拦截：Undo/Redo 在编辑状态下被 Editor::undo/redo 拦截，
        // 这里检测拦截并按 UiConfig 设置显示 Toast 提示用户。
        if matches!(action, EditorAction::Undo | EditorAction::Redo) && self.editor.is_editing() {
            if self.intercept_notification_enabled() {
                self.toast.push(
                    crate::toast::ToastLevel::Warning,
                    tr!("请先完成当前编辑（拖动 / 绘制 / 调整大小）后再执行撤销/重做"),
                );
            }
            tracing::info!(
                "Editor: 拦截 {:?}（toast_enabled={}, edit_state={:?}）",
                action,
                self.intercept_notification_enabled(),
                self.editor.editor_state.interaction.edit_state
            );
            return false;
        }

        let is_brush_confirm = matches!(action, EditorAction::BrushConfirm);
        let old_tick = self.editor.playback_position;
        {
            puffin::profile_scope!("editor_handle_action");
            self.editor.handle_action(action);
        }
        // 画刷 √ 可能在 document 尾部自动建轨（默认层超轨时）：把新轨同步
        // 进 sidebar，否则音符落在侧栏看不见的轨上。幂等、无新轨时零开销。
        if is_brush_confirm {
            self.sync_sidebar_tracks_from_document();
        }
        // DEBT-17：删除音符/图形后刀可能失效，在这里转 toast
        self.drain_mould_notice();
        // 画布 Ctrl+单击（填充桶）→ 取走弹窗请求，打开「分音符填充」覆盖层。
        // Editor 不持有主窗口对话框状态，只能置一次性标志，由此处转成 UI 状态。
        if self
            .editor
            .editor_state
            .line_tool
            .take_fill_division_dialog_request()
        {
            self.open_fill_division_dialog();
        }
        let new_tick = self.editor.playback_position;

        // 检查播放位置是否变化
        if (old_tick - new_tick).abs() > f32::EPSILON
            && let Some(manager) = &mut self.playback.manager
        {
            manager.seek(new_tick);
        }

        if is_playhead_or_scroll {
            return false;
        }

        // 检查音符数据是否变化
        let notes_changed = self.editor.notes_changed();
        if notes_changed {
            puffin::profile_scope!("update_playback_notes_on_release");
            self.update_playback_notes();
            self.editor.clear_notes_changed();
        }
        notes_changed
    }

    /// 打开「分音符填充」面板（输入框预填当前档位）
    ///
    /// 触发路径：画布 Ctrl+单击（`Editor` 置请求位 → 此处取走）；
    /// 以及音符画悬浮工具条「颜料桶」条目**启用后再次点击**
    /// （`ToolPanelItemSettingsRequested`）。
    ///
    /// 该面板已从全屏居中弹窗重构为贴图标上方的**工具栏小面板**（由
    /// `root/draw_toolbar.rs` 渲染），故此处需确保音符画工具箱处于展开态——
    /// 否则面板无处锚定；同时与其他工具设置下拉（画刷 / 形状）互斥。
    pub(crate) fn open_fill_division_dialog(&mut self) {
        let current = self.editor.editor_state.line_tool.fill_division;
        self.state.dialogs.fill_division_dialog.is_open = true;
        self.state.dialogs.fill_division_dialog.value =
            current.map(|n| n.to_string()).unwrap_or_default();
        self.toolbar.tool_panel_open = true;
        self.toolbar.close_popover(Popover::BrushDropdown);
        self.toolbar.close_popover(Popover::ShapeDropdown);
    }

    /// 处理钢琴卷帘右键上下文菜单动作
    pub(crate) fn handle_piano_roll_context_menu(&mut self, action: PianoRollContextMenuAction) {
        match action {
            PianoRollContextMenuAction::Open { position, target } => {
                open_piano_roll_menu(self, position, target);
            }
            PianoRollContextMenuAction::Close => {
                self.editor.context_menu.close();
            }
            PianoRollContextMenuAction::ItemClicked(item) => {
                // 面板锚点要先取：`close()` 会清空 position
                let menu_pos = self.editor.context_menu.position;
                self.editor.context_menu.close();
                handle_piano_roll_menu_item(self, item, menu_pos);
            }
        }
    }
}

/// 打开菜单：按目标把右键点落到对应选区，再记录锚点。
fn open_piano_roll_menu(
    root: &mut Root,
    position: lumino_message::Point2,
    target: ContextMenuTarget,
) {
    let pos = lumino_ui_core::geom::Point::new(position.x, position.y);
    match target {
        // 图形目标：右键命中哪个图形就作用于它。若它**已在选中集内**则保持
        // 整个多选不变（菜单「删除」作用于既有批量选区），与音符目标的语义一致。
        ContextMenuTarget::DrawnShape | ContextMenuTarget::PendingDrawnShape => {
            if let Some(id) = root.editor.drawn_shape_at_screen(pos) {
                root.editor.select_drawn_shape(id);
            }
        }
        // 音符目标：右键点击音符且该音符不在选中集合时，先将其设为唯一选中。
        // 使菜单的 删除/剪切/复制 作用于"右键目标"，与 Delete 键
        // "有选中集合即删除选中集合"的语义一致——否则右键一个未选中的
        // 音符，菜单"删除"会删掉旧的批量选区。
        ContextMenuTarget::Notes => {
            if let Some((index, _)) = root.editor.hit_test_note(pos)
                && !root.editor.is_note_selected(index)
            {
                root.editor.selection_clear();
                root.editor.selection_insert(index);
            }
        }
    }
    // 剪贴板快照只在打开瞬间探测一次：菜单存活期间选区 / 刀仍实时判定，
    // 但反复读系统剪贴板不值得；外部在此期间改动剪贴板需重开菜单才生效。
    let has_pasteable_notes = root.editor.has_pasteable_note_clipboard();
    root.editor
        .context_menu
        .open(pos, target, has_pasteable_notes);
}

/// 菜单项分发：按职责域交给对应处理器，避免一个 match 继续膨胀。
fn handle_piano_roll_menu_item(
    root: &mut Root,
    item: PianoRollContextMenuItem,
    menu_pos: Option<lumino_ui_core::geom::Point>,
) {
    match item {
        PianoRollContextMenuItem::BatchEdit
        | PianoRollContextMenuItem::Cut
        | PianoRollContextMenuItem::Copy
        | PianoRollContextMenuItem::Paste
        | PianoRollContextMenuItem::Delete
        | PianoRollContextMenuItem::DeleteDrawnShape
        | PianoRollContextMenuItem::SelectAll => handle_menu_basic(root, item),
        PianoRollContextMenuItem::ReturnToDrawer
        | PianoRollContextMenuItem::LiveShape
        | PianoRollContextMenuItem::SplitLiveShape
        | PianoRollContextMenuItem::SplitJoinedShape
        | PianoRollContextMenuItem::JoinShapes
        | PianoRollContextMenuItem::MergeShapes => handle_menu_pending_shape(root, item),
        PianoRollContextMenuItem::EditShape
        | PianoRollContextMenuItem::PaintAreas
        | PianoRollContextMenuItem::ShapeList => handle_menu_shape_state(root, item),
        PianoRollContextMenuItem::MaskToggle
        | PianoRollContextMenuItem::MaskSettings
        | PianoRollContextMenuItem::MaskApply => handle_menu_mask(root, item, menu_pos),
        PianoRollContextMenuItem::SymmetryVertical
        | PianoRollContextMenuItem::SymmetryHorizontal
        | PianoRollContextMenuItem::Straighten
        | PianoRollContextMenuItem::StraightenOff => handle_menu_transform(root, item),
        PianoRollContextMenuItem::SliceCut
        | PianoRollContextMenuItem::MouldSetKnife
        | PianoRollContextMenuItem::MouldClearKnife
        | PianoRollContextMenuItem::MouldShapes
        | PianoRollContextMenuItem::RoundCorners => root.handle_shape_ops_menu(item),
        PianoRollContextMenuItem::BetweenCreate
        | PianoRollContextMenuItem::CopyAlong
        | PianoRollContextMenuItem::VelocityUp => handle_menu_ops(root, item),
        PianoRollContextMenuItem::CopyShapeText | PianoRollContextMenuItem::PasteShapeText => {
            handle_menu_share(root, item)
        }
        // 在演奏指示线处插入 CC：转事件列表建空白 CC 行（见事件列表处理器）。
        PianoRollContextMenuItem::InsertCcAtPlayhead => {
            super::sidebar::right_sidebar::insert_cc_shell_at_playhead(root);
        }
    }
}

/// 基础编辑：批量编辑 / 剪贴板 / 删除 / 全选。
fn handle_menu_basic(root: &mut Root, item: PianoRollContextMenuItem) {
    match item {
        PianoRollContextMenuItem::BatchEdit => {
            crate::event::emit(crate::event::Event::Window(
                crate::event::window::Event::open_batch_edit_dialog(),
            ));
        }
        PianoRollContextMenuItem::Cut => {
            let _ = root.handle_editor_action(EditorAction::Cut);
        }
        PianoRollContextMenuItem::Copy => {
            let _ = root.handle_editor_action(EditorAction::Copy);
        }
        PianoRollContextMenuItem::Paste => {
            let _ = root.handle_editor_action(EditorAction::Paste);
        }
        PianoRollContextMenuItem::Delete => {
            let _ = root.handle_editor_action(EditorAction::DeletePressed);
        }
        PianoRollContextMenuItem::DeleteDrawnShape => {
            // 与 Delete 键同一条路径：鼠标工具下会优先删除选中的绘制图形
            let _ = root.handle_editor_action(EditorAction::DeletePressed);
        }
        PianoRollContextMenuItem::SelectAll => {
            let _ = root.handle_editor_action(EditorAction::SelectAll);
        }
        _ => {}
    }
}

/// 待确认形状：退回抽屉 / 转活 / 拆分 / 连接 / 合并。
fn handle_menu_pending_shape(root: &mut Root, item: PianoRollContextMenuItem) {
    match item {
        PianoRollContextMenuItem::ReturnToDrawer => {
            // DEBT-14：只对「从抽屉 Insert 进来的 pending」有效；
            // 退回成功才移动数据，失败保留 pending（见 return_pending_to_drawer）。
            let index = root
                .editor
                .editor_state
                .shape_select
                .selected_shapes()
                .filter_map(|shape| shape.pending)
                .find_map(|reference| match reference {
                    lumino_editor_state::PendingShapeRef::Composed(index) => Some(index),
                    _ => None,
                });
            match index.and_then(|index| root.editor.return_pending_to_drawer(index)) {
                Some(drawer) => {
                    root.state.shape_drawer_return = Some(drawer);
                }
                None => {
                    root.toast.push(
                        crate::toast::ToastLevel::Warning,
                        tr!("退回失败：请选中一个从抽屉插入的待确认形状"),
                    );
                }
            }
        }
        PianoRollContextMenuItem::LiveShape => {
            if !root.editor.live_selected_shapes() {
                root.toast.push(
                    crate::toast::ToastLevel::Warning,
                    tr!("转为活形状失败：请选中两个及以上待确认图形（已 Bake 只读）"),
                );
            }
        }
        PianoRollContextMenuItem::SplitLiveShape | PianoRollContextMenuItem::SplitJoinedShape => {
            let _ = root.editor.split_composed_shape();
        }
        PianoRollContextMenuItem::JoinShapes => {
            if !root.editor.join_selected_shapes() {
                root.toast.push(
                    crate::toast::ToastLevel::Warning,
                    tr!("连接图形失败：请选中至少两个待确认图形（已 Bake 只读）"),
                );
            }
        }
        PianoRollContextMenuItem::MergeShapes => {
            let merged = root.editor.merge_selected_shapes();
            if !merged {
                root.toast.push(
                    crate::toast::ToastLevel::Warning,
                    tr!("门控合并失败：请恰好选中两个待确认图形（已 Bake 只读）"),
                );
            }
        }
        _ => {}
    }
}

/// 形状状态：进入编辑 / 区域着色 / 形状列表。
fn handle_menu_shape_state(root: &mut Root, item: PianoRollContextMenuItem) {
    match item {
        PianoRollContextMenuItem::EditShape => {
            if root.editor.enable_shape_edit() {
                let message = if root.editor.is_shape_edit_armed() {
                    tr!("已进入编辑图形：角=缩放，边=拉伸，角外=旋转，中心=移动")
                } else {
                    tr!("已退出编辑图形")
                };
                root.toast.push(crate::toast::ToastLevel::Info, message);
            } else {
                root.toast.push(
                    crate::toast::ToastLevel::Warning,
                    tr!("编辑图形失败：请选中一个单支待确认组合（已 Bake 只读）"),
                );
            }
        }
        PianoRollContextMenuItem::PaintAreas => {
            if root.editor.begin_area_paint() {
                root.toast.push(
                    crate::toast::ToastLevel::Info,
                    tr!("区域着色已开启：点击形状内部上色，切工具退出"),
                );
            } else {
                root.toast.push(
                    crate::toast::ToastLevel::Warning,
                    tr!("区域着色失败：请选中一个待确认闭合形状"),
                );
            }
        }
        PianoRollContextMenuItem::ShapeList => {
            // 没有可列出的已 Bake 形状时给出明确反馈：
            // 旧行为是静默失败，表现为「形状列表又没了」。
            let opened = root.editor.open_shape_list();
            if !opened {
                root.toast.push(
                    crate::toast::ToastLevel::Warning,
                    tr!("当前音轨没有可列出的已 Bake 形状"),
                );
            }
        }
        _ => {}
    }
}

/// 遮罩：切换 / 打开设置 / 实体化。
fn handle_menu_mask(
    root: &mut Root,
    item: PianoRollContextMenuItem,
    menu_pos: Option<lumino_ui_core::geom::Point>,
) {
    match item {
        PianoRollContextMenuItem::MaskToggle => {
            if root.editor.toggle_mask_selected() {
                root.toast.push(
                    crate::toast::ToastLevel::Info,
                    tr!("已切换遮罩（仅预览；确认后固定）"),
                );
            } else {
                root.toast.push(
                    crate::toast::ToastLevel::Warning,
                    tr!("遮罩失败：请选中一个待确认形状"),
                );
            }
        }
        PianoRollContextMenuItem::MaskSettings => {
            // 菜单坐标是 canvas 局部，覆盖层面板用窗口坐标
            let anchor = menu_pos
                .map(|pos| {
                    let canvas = &root.editor.editor_state.canvas;
                    lumino_ui_core::geom::Point::new(
                        pos.x + canvas.offset_x,
                        pos.y + canvas.offset_y,
                    )
                })
                .unwrap_or(lumino_ui_core::geom::Point::new(320.0, 200.0));
            root.open_mask_panel(anchor);
        }
        PianoRollContextMenuItem::MaskApply => {
            let model_id = root
                .editor
                .editor_state
                .shape_select
                .selected_shapes()
                .find_map(|shape| shape.model_id);
            let applied = model_id.and_then(|id| root.editor.apply_mask(id));
            if applied.is_some() {
                root.toast.push(
                    crate::toast::ToastLevel::Success,
                    tr!("已实体化遮罩：可见片段写成新形状"),
                );
            } else {
                root.toast.push(
                    crate::toast::ToastLevel::Warning,
                    tr!("实体化失败：请选中一个带遮罩的已 Bake 形状"),
                );
            }
        }
        _ => {}
    }
}

/// 对称与拉直。
fn handle_menu_transform(root: &mut Root, item: PianoRollContextMenuItem) {
    match item {
        PianoRollContextMenuItem::SymmetryVertical => {
            if let Err(reason) = root.editor.toggle_symmetry(true) {
                root.toast.push(
                    crate::toast::ToastLevel::Warning,
                    lumino_ui_editor::sym_reject_message(reason),
                );
            }
        }
        PianoRollContextMenuItem::SymmetryHorizontal => {
            if let Err(reason) = root.editor.toggle_symmetry(false) {
                root.toast.push(
                    crate::toast::ToastLevel::Warning,
                    lumino_ui_editor::sym_reject_message(reason),
                );
            }
        }
        PianoRollContextMenuItem::Straighten => {
            let _ = root.editor.set_straighten(true);
        }
        PianoRollContextMenuItem::StraightenOff => {
            let _ = root.editor.set_straighten(false);
        }
        _ => {}
    }
}

/// 生成类操作：补间 / 沿路径复制 / 力度渐变。
fn handle_menu_ops(root: &mut Root, item: PianoRollContextMenuItem) {
    match item {
        PianoRollContextMenuItem::BetweenCreate => {
            if root.editor.create_between_selected() {
                root.toast.push(
                    crate::toast::ToastLevel::Info,
                    tr!("已生成补间（首 + 步 + 末）；确认后才写入音符"),
                );
            } else {
                root.toast.push(
                    crate::toast::ToastLevel::Warning,
                    tr!("补间失败：请恰好选中两个待确认形状/曲线"),
                );
            }
        }
        PianoRollContextMenuItem::CopyAlong => {
            if root.editor.copy_along_selected() {
                if let Some(summary) = root.editor.copy_along_summary() {
                    root.toast.push(
                        crate::toast::ToastLevel::Info,
                        format!("沿路径复制：{summary}"),
                    );
                }
            } else {
                root.toast.push(
                    crate::toast::ToastLevel::Warning,
                    tr!("沿路径复制失败：请选中一个待确认形状/曲线；组合结果需先确认"),
                );
            }
        }
        PianoRollContextMenuItem::VelocityUp => {
            if root.editor.velocity_up_selected() {
                root.toast.push(
                    crate::toast::ToastLevel::Info,
                    tr!("已应用力度渐强；确认后才写入音符"),
                );
            } else {
                root.toast.push(
                    crate::toast::ToastLevel::Warning,
                    tr!("力度渐强失败：请选中一个待确认形状/曲线；组合结果需先确认"),
                );
            }
        }
        _ => {}
    }
}

/// 形状分享文本：复制 / 粘贴。
fn handle_menu_share(root: &mut Root, item: PianoRollContextMenuItem) {
    match item {
        PianoRollContextMenuItem::CopyShapeText => {
            let mut models = root.editor.selected_shape_models();
            // 待确认图形没有 ShapeStore 模型，但有几何：按当前几何临时构造，
            // 让用户可以在 √ / Bake 之前先复制分享文本。
            if models.is_empty()
                && let Some(pending) = root.editor.selected_pending_shape_model()
            {
                models.push(pending);
            }
            if models.is_empty() {
                root.toast.push(
                    crate::toast::ToastLevel::Warning,
                    tr!("没有可分享的形状，请先用鼠标工具选中已确认或待确认图形"),
                );
            } else {
                let ppq = root.editor.editor_state.view.ppq;
                match lumino_core::shape::share::encode_shapes(&models, ppq) {
                    Ok(text) => match lumino_platform::clipboard::set_text(text) {
                        Ok(()) => root
                            .toast
                            .push(crate::toast::ToastLevel::Success, tr!("已复制形状分享文本")),
                        Err(error) => root.toast.push(
                            crate::toast::ToastLevel::Error,
                            format!("{}: {error}", tr!("复制到剪贴板失败")),
                        ),
                    },
                    Err(error) => root.toast.push(
                        crate::toast::ToastLevel::Error,
                        format!("{}: {error}", tr!("形状分享编码失败")),
                    ),
                };
            }
        }
        PianoRollContextMenuItem::PasteShapeText => {
            match lumino_platform::clipboard::get_text() {
                Ok(text) => match root.editor.paste_shapes_from_text(&text) {
                    Ok(count) => root.toast.push(
                        crate::toast::ToastLevel::Success,
                        format!("{}: {count}", tr!("已粘贴形状")),
                    ),
                    Err(error) => root.toast.push(
                        crate::toast::ToastLevel::Error,
                        format!("{}: {error}", tr!("形状分享粘贴失败")),
                    ),
                },
                Err(error) => root.toast.push(
                    crate::toast::ToastLevel::Error,
                    format!("{}: {error}", tr!("读取剪贴板失败")),
                ),
            };
        }
        _ => {}
    }
}
