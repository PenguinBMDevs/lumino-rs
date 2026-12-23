//! Host 消息处理子模块 — process_message 及其辅助方法

use crate::host::Host;
use crate::{message, sidebar, toolbar, window};

impl Host {
    /// 取出设置对话框切换主题后待全局应用的主题（由 Runner 逐帧消费）
    ///
    /// 设置对话框为独立窗口，面板内选主题无法直接改主窗口；在 Root 层记录，
    /// Runner 取走后广播到主窗口与所有对话框，实现「切换即全局生效」。
    pub fn take_pending_theme_apply(&mut self) -> Option<String> {
        self.root.take_pending_theme_apply()
    }

    /// 处理单个消息，返回是否有状态变更
    pub(crate) fn process_message(&mut self, message: message::Message) -> bool {
        // 处理窗口/工具栏/侧边栏拖拽消息
        {
            puffin::profile_scope!("process_message::window_match");
            if let Some(result) = try_handle_window_resize_message(self, &message) {
                return result;
            }
        }

        // 主题变更：需要同时失效 wgpu 网格/音符缓存以刷新颜色
        if matches!(&message, message::Message::Window(window::Event::Theme(_))) {
            return handle_theme_message(self, message);
        }

        // 编辑器动作必须通过 Host::handle_action 处理，确保高精度贴图脏标记被正确设置
        if let message::Message::EditorAction(action) = message {
            {
                puffin::profile_scope!("process_message::editor_action");
                self.handle_action(action);
            }
            return true;
        }

        // 工程走带操作：先通过 route_message 处理数据修改，再标记高精度贴图脏
        if matches!(
            &message,
            message::Message::ArrangementCopy
                | message::Message::ArrangementPaste
                | message::Message::ArrangementCut
                | message::Message::ArrangementDeleteSelection
                | message::Message::ArrangementSelectAll
        ) {
            return handle_arrangement_message(self, message);
        }

        // 在 route_message 前，捕获右键菜单打开时的鼠标位置（面板空白菜单与
        // 音轨行菜单同口径；菜单已打开时再次右键同样走这里刷新快照）。
        if let Some(pos) = self.window_ctx.cursor_position {
            match &message {
                message::Message::Sidebar(sidebar::Event::PanelContextMenuOpened) => {
                    self.root.sidebar.set_panel_context_menu_pos(pos.x, pos.y);
                }
                message::Message::Sidebar(sidebar::Event::TrackContextMenuOpened(_)) => {
                    self.root.sidebar.set_track_context_menu_pos(pos.x, pos.y);
                }
                _ => {}
            }
        }

        // 关于页 logo 彩蛋（UI-007）：在 route_message 前把本次点击的指针位置写入
        // 彩蛋状态。上一代 的 `mouse_area::on_press` 不携带坐标，且视图层拿不到视口
        // 尺寸，而 Host 同时持有光标位置与视口，是唯一能做该换算的地方。
        if matches!(
            &message,
            message::Message::Settings(crate::settings::Event::AboutLogoClicked)
        ) {
            let point = self.window_ctx.cursor_position.map(|p| (p.x, p.y));
            self.root.state.about_egg.set_click_point(point);
        }

        // 其他消息交给 root 处理，假设可能有状态变更
        {
            puffin::profile_scope!("process_message::route_message");
            self.route_message(message);
        }
        true
    }

    /// 获取并清除待处理的窗口动作
    pub fn take_window_action(&mut self) -> Option<window::TrafficAction> {
        self.window_ctx.pending_window_action.take()
    }

    /// 获取并清除待处理的拖动标记
    pub fn take_drag(&mut self) -> bool {
        let drag = self.window_ctx.pending_drag;
        self.window_ctx.pending_drag = false;
        drag
    }
}

/// 处理窗口/工具栏/侧边栏拖拽消息
fn try_handle_window_resize_message(root: &mut Host, message: &message::Message) -> Option<bool> {
    match message {
        message::Message::Window(window::Event::TrafficAction(action)) => {
            root.window_ctx.pending_window_action = Some(action.clone());
            Some(false) // 窗口动作不需要 UI 重建
        }
        message::Message::Window(window::Event::ToggleMaximize) => {
            root.window_ctx.pending_window_action = Some(window::TrafficAction::ToggleMaximize);
            Some(false)
        }
        message::Message::Window(window::Event::Close) => {
            root.window_ctx.pending_window_action = Some(window::TrafficAction::Close);
            Some(false)
        }
        message::Message::Window(window::Event::Drag) => {
            root.window_ctx.pending_drag = true;
            Some(false)
        }
        // 处理工具栏调整大小事件
        message::Message::Toolbar(toolbar::Event::ResizeDragStarted(_)) => {
            if let Some(pos) = root.window_ctx.cursor_position {
                root.window_ctx.is_toolbar_resizing = true;
                root.root.toolbar.start_resize(pos.y);
            }
            Some(true) // 工具栏大小改变需要 UI 重建
        }
        message::Message::Toolbar(toolbar::Event::ResizeDragEnded) => {
            root.window_ctx.is_toolbar_resizing = false;
            root.root.toolbar.end_resize();
            Some(true)
        }
        // 处理侧边栏调整大小事件
        message::Message::Sidebar(sidebar::Event::ResizeDragStarted(_)) => {
            if let Some(pos) = root.window_ctx.cursor_position {
                root.root.sidebar.start_resize(pos.x);
            }
            Some(true) // 侧边栏大小改变需要 UI 重建
        }
        message::Message::Sidebar(sidebar::Event::ResizeDragEnded) => {
            root.root.sidebar.end_resize();
            Some(true)
        }
        // 处理右侧栏调整大小事件
        // 必须在 Host 层用当前光标位置初始化拖拽锚点（与左侧栏对称）：
        // 若落入 Root handler 则只有 is_resizing 标记、锚点保持初始值
        // 0.0/200.0，增量计算深度为负导致面板回撤并卡死在最小宽度。
        message::Message::RightSidebar(lumino_message::RightSidebarAction::ResizeDragStarted) => {
            if let Some(pos) = root.window_ctx.cursor_position {
                root.root.right_sidebar.start_resize(pos.x);
            }
            Some(true) // 右侧栏大小改变需要 UI 重建
        }
        message::Message::RightSidebar(lumino_message::RightSidebarAction::ResizeDragEnded) => {
            root.root.right_sidebar.end_resize();
            Some(true)
        }
        _ => None,
    }
}

/// 处理主题变更消息
///
/// 与设置面板预览 / View 菜单共用 [`Host::apply_theme_change`]：路由 + 缓存失效 +
/// 内容脏 + 请求重绘必须原子完成，否则网格背景会停在旧主题的离屏帧上。
fn handle_theme_message(root: &mut Host, message: message::Message) -> bool {
    puffin::profile_scope!("process_message::theme");
    root.apply_theme_change(message);
    true
}

/// 处理编排操作消息（Copy/Paste/Cut/DeleteSelection）
fn handle_arrangement_message(root: &mut Host, message: message::Message) -> bool {
    let track_idx = root.root.editor.current_track() as u16;
    {
        puffin::profile_scope!("process_message::arrangement_op");
        root.route_message(message);
    }
    root.mark_waterfall_dirty(track_idx);
    root.window_ctx.window.request_redraw();
    true
}
