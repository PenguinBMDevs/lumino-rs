//! 右侧栏动作处理器
//!
//! 处理 `Message::RightSidebar`（图片转 MIDI / 素材库 / 事件列表）相关动作。

use lumino_core::tr;

use crate::root::Root;

mod event_list;

/// 处理右侧栏动作
impl Root {
    pub(crate) fn handle_right_sidebar_action(
        &mut self,
        action: lumino_message::RightSidebarAction,
    ) -> bool {
        use lumino_message::RightSidebarAction::*;
        // 臂序与原实现逐项一致：面板切换 → i2m → 素材库；每个臂只做分派，
        // 具体实现（含原有提前 return）下沉为下方按动作域命名的模块函数。
        match action {
            ImageToMidiClicked => on_image_to_midi_clicked(self),
            SelectImageFile => on_select_image_file(self),
            ResizeDragStarted => on_resize_drag_started(self),
            ResizeDragged => on_resize_dragged(self),
            ResizeDragEnded => on_resize_drag_ended(self),
            ConvertClicked => on_convert_clicked(self),
            PlacementConfirm => on_placement_confirm(self),
            PlacementCancel => on_placement_cancel(self),
            I2mConfigTextChanged { field, text } => on_i2m_config_text_changed(self, field, text),
            I2mSelectionChanged { field, index } => on_i2m_selection_changed(self, field, index),
            MaterialLibraryClicked => on_material_library_clicked(self),
            PianoWaterfallClicked => on_piano_waterfall_clicked(self),
            EventListClicked => event_list::on_event_list_clicked(self),
            EventListScopeChanged(scope) => event_list::on_event_list_scope_changed(self, scope),
            EventListFilterChanged { field, enabled } => {
                event_list::on_event_list_filter_changed(self, field, enabled)
            }
            EventListPageMoved(delta) => event_list::on_event_list_page_moved(self, delta),
            EventListJump { tick, track, note } => {
                event_list::on_event_list_jump(self, tick, track, note)
            }
            EventListSelectionChanged {
                notes,
                from_drag,
                drag_started,
            } => event_list::on_event_list_selection_changed(self, &notes, from_drag, drag_started),
            EventListContextMenuOpened { notes, row, x, y } => {
                event_list::on_event_list_context_menu_opened(self, &notes, row, x, y)
            }
            EventListContextMenuClosed => event_list::on_event_list_context_menu_closed(self),
            EventListContextMenuItemClicked(item) => {
                event_list::on_event_list_context_menu_item_clicked(self, item)
            }
            EventListContextMenuInsertClicked(position) => {
                event_list::on_event_list_context_menu_insert_clicked(self, position)
            }
            EventListRowTypeChanged { target, anchor, to } => {
                event_list::on_event_list_row_type_changed(self, target, anchor, to)
            }
            EventListDetailCellEdited {
                target,
                field,
                value,
            } => event_list::on_event_list_detail_cell_edited(self, target, field, value),
            MaterialAddClicked => on_material_add_clicked(self),
            MaterialDownloadFromWeb => on_material_download_from_web(self),
            MaterialImportFromLocal => on_material_import_from_local(self),
            MaterialAddMenuClosed => on_material_add_menu_closed(self),
            MaterialDragStarted(index) => on_material_drag_started(self, index),
            MaterialContextMenuOpened(index) => on_material_context_menu_opened(self, index),
            MaterialCursorMoved(x, y) => on_material_cursor_moved(self, x, y),
            MaterialContextMenuClosed => on_material_context_menu_closed(self),
            MaterialContextMenuItemClicked(index, item) => {
                on_material_context_menu_item_clicked(self, index, item)
            }
            MaterialRenameInputChanged(text) => on_material_rename_input_changed(self, text),
            MaterialRenameConfirmed => on_material_rename_confirmed(self),
            MaterialRenameCancelled => on_material_rename_cancelled(self),
            MaterialDeleteConfirmed(index) => on_material_delete_confirmed(self, index),
            MaterialDeleteCancelled => on_material_delete_cancelled(self),
        }
    }
}

/// 钢琴卷帘右键菜单「在演奏指示线处插入 CC 事件」入口
/// （由 `editor_action` 的卷帘菜单分发调用；实现见事件列表处理器）。
pub(crate) fn insert_cc_shell_at_playhead(root: &mut Root) -> bool {
    event_list::on_piano_roll_insert_cc_at_playhead(root)
}

// ── 面板切换 ──────────────────────────────────────────────

fn on_image_to_midi_clicked(root: &mut Root) -> bool {
    use crate::right_sidebar::RightSidebarPanel;
    // 互斥路由：已在图片转 MIDI 面板 → 收起；否则切换到图片转 MIDI 面板。
    // 与素材库按钮对称——避免素材库打开后本按钮只收起面板、
    // active_panel 仍指向素材库导致无法切回。
    if root
        .right_sidebar
        .is_panel_active(RightSidebarPanel::ImageToMidi)
    {
        root.cancel_i2m_conversion();
        root.right_sidebar.panel_visible = false;
    } else {
        root.right_sidebar
            .switch_panel(RightSidebarPanel::ImageToMidi);
    }
    tracing::info!(
        "右侧栏图片转MIDI按钮被点击，面板{}",
        if root.right_sidebar.panel_visible {
            "展开"
        } else {
            "收起"
        }
    );
    true
}

fn on_material_library_clicked(root: &mut Root) -> bool {
    use crate::right_sidebar::RightSidebarPanel;
    // 互斥路由：已在素材库面板 → 收起；否则切换到素材库面板
    if root
        .right_sidebar
        .is_panel_active(RightSidebarPanel::Materials)
    {
        root.right_sidebar.panel_visible = false;
    } else {
        root.cancel_i2m_conversion();
        root.right_sidebar
            .switch_panel(RightSidebarPanel::Materials);
        // 首次打开：惰性扫描素材列表（内置 + 用户配置目录）
        if !root.right_sidebar.materials.is_initialized() {
            root.request_material_scan();
        }
    }
    tracing::info!(
        "右侧栏素材库按钮被点击，面板{}",
        if root.right_sidebar.panel_visible {
            "展开"
        } else {
            "收起"
        }
    );
    true
}

fn on_piano_waterfall_clicked(root: &mut Root) -> bool {
    use crate::right_sidebar::RightSidebarPanel;
    // 互斥路由：已在钢琴瀑布流预览面板 → 收起；否则切换到该面板。
    // 与其他右侧栏按钮对称：避免其他面板打开后本按钮只收起面板、
    // active_panel 仍指向旧面板导致无法切回。
    let already_active = root
        .right_sidebar
        .is_panel_active(RightSidebarPanel::PianoWaterfall);
    if already_active {
        root.right_sidebar.panel_visible = false;
    } else {
        root.cancel_i2m_conversion();
        root.right_sidebar
            .switch_panel(RightSidebarPanel::PianoWaterfall);
    }
    tracing::info!(
        "右侧栏钢琴瀑布流预览按钮被点击，面板{}",
        if root.right_sidebar.panel_visible {
            "展开"
        } else {
            "收起"
        }
    );
    true
}

// ── 图片转 MIDI ──────────────────────────────────────────

fn on_select_image_file(root: &mut Root) -> bool {
    // 面板内文件选择按钮：对话框在后台线程打开（防 UI 冻结），
    // 让用户选择 i2m-rs 支持的图片文件（PNG/JPEG/BMP/GIF/WebP/SVG），
    // 结果由 Runner 注入（`Root::complete_path_dialog`）并标注路径。
    root.request_path_dialog(
        crate::root::file_dialog::PathDialogTask::ImageToMidiSource,
        || {
            lumino_platform::dialog::FileDialog::new()
                .set_title(tr!("选择要转换为 MIDI 的图片"))
                .add_filter(
                    tr!("图片文件"),
                    &["png", "jpg", "jpeg", "bmp", "gif", "webp", "svg"],
                )
                .add_filter(tr!("PNG 图片"), &["png"])
                .add_filter(tr!("JPEG 图片"), &["jpg", "jpeg"])
                .add_filter(tr!("BMP 图片"), &["bmp"])
                .add_filter(tr!("GIF 图片"), &["gif"])
                .add_filter(tr!("WebP 图片"), &["webp"])
                .add_filter(tr!("SVG 矢量图"), &["svg"])
                .add_filter(tr!("所有文件"), &["*"])
                .pick_file()
        },
    );
    true
}

fn on_resize_drag_started(root: &mut Root) -> bool {
    // 运行时拖拽锚点初始化由 Host 层拦截处理（用当前光标位置调用
    // start_resize）；此处仅为测试/内部直达路径的防御性兜底。
    root.right_sidebar.is_resizing = true;
    true
}

fn on_resize_dragged(_root: &mut Root) -> bool {
    // 拖拽中更新宽度
    true
}

fn on_resize_drag_ended(root: &mut Root) -> bool {
    root.right_sidebar.end_resize();
    true
}

fn on_convert_clicked(root: &mut Root) -> bool {
    // 面板内转换按钮：只排队请求，转换线程由 Runner 执行（H-D1d），
    // 结果回来后进入框选阶段并强制切换到 Y 向选择工具。
    let Some(path) = root.right_sidebar.selected_image_path.clone() else {
        return true;
    };
    // 同一图片 + 同一参数：复用上次转换结果（× / √ 之后重开不再重算）
    let cache_key =
        crate::right_sidebar::I2mCacheKey::new(&path, root.right_sidebar.config.to_settings());
    if let Some(preview) =
        crate::right_sidebar::I2mCacheEntry::lookup(&root.right_sidebar.i2m_cache, &cache_key)
    {
        root.jobs.i2m_restore_tool = Some(root.toolbar.current_tool);
        root.finish_i2m_conversion(preview);
        tracing::info!("图片转 MIDI 命中缓存，跳过转换: {}", path.display());
        return true;
    }
    // 标记转换中：面板按钮禁用 + 编辑器进入等待框选阶段
    root.right_sidebar.converting = true;
    // 记录转换前的工具，√ 写入成功后还原
    root.jobs.i2m_restore_tool = Some(root.toolbar.current_tool);
    root.editor.editor_state.image_to_midi.begin_converting();
    // 每次新任务换一块取消位，避免上一次的取消请求误伤本次转换。
    let cancel = root.right_sidebar.begin_i2m_conversion();
    root.jobs.i2m_request = Some(crate::root::I2mConversionJob {
        path: path.clone(),
        config: root.right_sidebar.config.clone(),
        cache_key,
        cancel,
    });
    tracing::info!("已请求图片转 MIDI 后台转换: {}", path.display());
    true
}

fn on_placement_confirm(root: &mut Root) -> bool {
    // 确认生成：调用 i2m-rs 逻辑在内存中写入数据（m8 实现）
    root.handle_i2m_placement_confirm();
    true
}

fn on_placement_cancel(root: &mut Root) -> bool {
    // 取消生成：彻底退出放置模式，清除预览并还原显示区域
    // （× 按钮语义 = 完全退出；"仅清除区域框重新框选"由
    //   按下空白处 / 切换工具 的 clear_region 路径承担）
    root.editor.editor_state.image_to_midi.cancel();
    root.right_sidebar.converting = false;
    // 还原工具：切回转换前的工具（与 √ 写入成功后行为一致）
    if let Some(tool) = root.jobs.i2m_restore_tool.take() {
        root.toolbar.current_tool = tool;
        root.editor.set_tool(tool);
    }
    // 清理交互残留并强制刷新渲染：预览实例需由渲染线程全量重建，
    // 故下方以 mark_notes_changed 驱动实例更新
    root.editor.editor_state.interaction.selected_notes.clear();
    root.editor.clear_pending_drag();
    root.editor.mark_notes_changed();
    root.update_playback_notes();
    root.editor.clear_notes_changed();
    tracing::info!("图片转 MIDI 放置已取消");
    true
}

fn on_i2m_config_text_changed(
    root: &mut Root,
    field: lumino_message::I2mConfigField,
    text: String,
) -> bool {
    // 转换中改参数会让结果与参数快照不一致，先取消在飞任务（helper 自带 guard）
    root.cancel_i2m_conversion();
    // 面板参数输入：仅接受数字（含负号），apply_text 内部 clamp 并同步文本缓冲
    root.right_sidebar.config.apply_text(field, &text);
    true
}

fn on_i2m_selection_changed(
    root: &mut Root,
    field: lumino_message::I2mSelectField,
    index: usize,
) -> bool {
    // 转换中改参数会让结果与参数快照不一致，先取消在飞任务（helper 自带 guard）
    root.cancel_i2m_conversion();
    // 面板下拉切换（索引指向对应算法表；越界由配置层忽略）
    root.right_sidebar.config.set_selection(field, index);
    true
}

// ── 素材库 ───────────────────────────────────────────────

fn on_material_add_clicked(root: &mut Root) -> bool {
    // 展开/收起"添加素材"下拉菜单
    root.right_sidebar.materials.add_menu_open = !root.right_sidebar.materials.add_menu_open;
    true
}

fn on_material_download_from_web(root: &mut Root) -> bool {
    // 云存储入口（素材模式）：无连接时 runner 会弹出连接面板引导
    root.right_sidebar.materials.add_menu_open = false;
    crate::event::emit(crate::event::Event::cloud(
        crate::event::cloud::Event::OpenCloudPanel {
            intent: "material".to_string(),
        },
    ));
    true
}

fn on_material_import_from_local(root: &mut Root) -> bool {
    root.right_sidebar.materials.add_menu_open = false;
    root.import_material_from_local();
    true
}

fn on_material_add_menu_closed(root: &mut Root) -> bool {
    root.right_sidebar.materials.add_menu_open = false;
    true
}

fn on_material_drag_started(root: &mut Root, index: usize) -> bool {
    // 素材拖出：后台加载素材，预览跟随鼠标（由 poll 轮询接管）
    root.start_material_drag(index);
    true
}

fn on_material_context_menu_opened(root: &mut Root, index: usize) -> bool {
    root.open_material_context_menu(index);
    true
}

fn on_material_cursor_moved(root: &mut Root, x: f32, y: f32) -> bool {
    // 记录鼠标在素材面板内的实时位置（右键菜单弹出位置的数据源）
    root.right_sidebar.materials.update_cursor_pos(x, y);
    true
}

fn on_material_context_menu_closed(root: &mut Root) -> bool {
    root.close_material_context_menu();
    true
}

fn on_material_context_menu_item_clicked(
    root: &mut Root,
    index: usize,
    item: lumino_message::MaterialContextMenuItem,
) -> bool {
    root.handle_material_context_menu_item_clicked(index, item);
    true
}

fn on_material_rename_input_changed(root: &mut Root, text: String) -> bool {
    root.handle_material_rename_input_changed(text);
    true
}

fn on_material_rename_confirmed(root: &mut Root) -> bool {
    root.confirm_material_rename();
    true
}

fn on_material_rename_cancelled(root: &mut Root) -> bool {
    root.cancel_material_rename();
    true
}

fn on_material_delete_confirmed(root: &mut Root, index: usize) -> bool {
    root.confirm_material_delete(index);
    true
}

fn on_material_delete_cancelled(root: &mut Root) -> bool {
    root.cancel_material_delete();
    true
}

#[cfg(test)]
mod tests;
