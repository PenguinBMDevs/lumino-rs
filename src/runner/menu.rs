//! Runner 菜单事件处理
//!
//! 该模块已拆分为以下子模块：
//! - `file`: 文件菜单处理（新建、打开、保存、导入等）
//! - `view`: 视图菜单处理（主题切换等）
//! - `collaboration`: 协作功能处理（连接、创建房间、加入房间等）
//! - `window`: 窗口事件处理（对话框、协作事件等）

use crate::runner::{RunnerInner, dialog_manager::DialogType};

pub mod collaboration;
pub mod edit;
pub mod file;
pub mod view;
pub mod window;

impl RunnerInner {
    /// 处理核心事件
    pub(super) fn process_core_events(&mut self, event_loop: &winit::event_loop::ActiveEventLoop) {
        let events = lumino_ui::event::take_events();
        for event in events {
            handle_core_event(self, event_loop, event);
        }

        // 定时同步协作状态（每 50ms 检查一次）
        sync_collaboration_if_needed(self);
    }
}

/// 根据需要同步协作状态（50ms 节流）
fn sync_collaboration_if_needed(inner: &mut RunnerInner) {
    let is_connected = inner.collab_state.collaboration_service.is_connected();
    tracing::debug!(
        "sync_collaboration_if_needed: is_connected={}",
        is_connected
    );

    if !is_connected {
        return;
    }

    let now = std::time::Instant::now();
    let should_sync = match inner.collab_state.last_collab_sync {
        None => true,
        Some(last) => now.duration_since(last).as_millis() >= 50,
    };

    if should_sync {
        inner.sync_collaboration_state();
        inner.collab_state.last_collab_sync = Some(now);
    }
}

/// 处理单个核心事件
fn handle_core_event(
    inner: &mut RunnerInner,
    event_loop: &winit::event_loop::ActiveEventLoop,
    event: lumino_ui::event::Event,
) {
    use lumino_ui::event::Event;

    match event {
        Event::Menu(menu_event) => {
            handle_menu_event(inner, event_loop, menu_event);
        }
        Event::Window(window_event) => {
            inner.handle_window_event(window_event);
        }
        Event::Cloud(cloud_event) => {
            inner.handle_cloud_event(cloud_event);
        }
    }
}

/// 处理菜单事件
fn handle_menu_event(
    inner: &mut RunnerInner,
    event_loop: &winit::event_loop::ActiveEventLoop,
    menu_event: lumino_ui::event::menu::Event,
) {
    use lumino_ui::event::menu::Event::*;

    match menu_event {
        File(file_event) => {
            inner.handle_file_menu_event(event_loop, file_event);
        }
        Edit(edit_event) => {
            inner.handle_edit_menu_event(edit_event);
        }
        View(view_event) => {
            inner.handle_view_menu_event(view_event);
        }
        Help(help_event) => {
            handle_help_menu_event(inner, help_event);
        }
    }
}

/// 处理帮助菜单事件。
fn handle_help_menu_event(
    inner: &mut RunnerInner,
    help_event: lumino_ui::event::menu::help::Event,
) {
    use lumino_ui::event::menu::help::Event::*;

    match help_event {
        About => {
            // 独立窗口：已打开或正在初始化时只聚焦，不叠开第二个。
            if inner.focus_dialog_if_open(
                DialogType::About,
                "关于窗口已打开或在初始化中，忽略重复打开请求",
            ) {
                return;
            }
            tracing::info!("请求打开关于对话框");
            inner
                .window_state
                .dialog_manager
                .open_dialog(DialogType::About);
        }
    }
}
