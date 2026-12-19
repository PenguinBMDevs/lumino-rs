//! Root 消息处理器
//!
//! 采用分治法策略，将消息处理逻辑拆分为专门的处理器：
//! - CollaborationHandler: 协作功能
//! - DialogHandler: 对话框管理
//! - ToolbarHandler: 工具栏事件（播放控制统一通过此路径）
//! - ArrangementHandler: 工程走带视图滚动/缩放/编辑
//! - Sidebar 事件由 Root::handle_sidebar_event 直接处理（不走 router）
//! - EditorActionHandler: 编辑器动作与钢琴卷帘上下文菜单
//! - StateUpdateHandler: 简单状态更新与动画帧
//! - CoreWindowHandler: 核心/窗口事件转发
//!
//! 通过 MessageRouter 按顺序分发消息。

use crate::message::Message;
use crate::root::Root;

// 重新导出子模块
pub mod animation_tick;
pub mod arrangement;
pub mod cloud;
pub mod collaboration;
pub mod core_window;
pub mod cpu_guard;
pub mod dialog;
pub mod editor_action;
pub mod help;
pub mod loop_range;
pub mod mask_panel;
pub mod material;
pub mod settings;
pub mod shape_drawer;
pub mod sidebar;
pub mod state_update;
pub mod toolbar;
pub mod velocity;
pub mod video_clip_update;

// 重新导出处理器类型
pub use cloud::CloudHandler;
pub use collaboration::CollaborationHandler;
pub use dialog::DialogHandler;
pub use loop_range::LoopRangeHandler;
pub use settings::SettingsHandler;
pub use toolbar::ToolbarHandler;
pub use velocity::VelocityHandler;

/// 消息处理器 trait
///
/// 实现此 trait 的类型可以处理特定类型的消息。
/// 如果返回 None，表示消息已处理完毕；
/// 如果返回 Some(msg)，表示消息需要传递给下一个处理器。
pub trait MessageHandler {
    /// 处理一条消息，返回需要继续传递的消息（None 表示已处理完毕）
    fn handle(&mut self, root: &mut Root, msg: Message) -> Option<Message>;
}

/// 消息路由器
///
/// 按顺序将消息传递给各个处理器，直到有处理器处理完毕。
pub struct MessageRouter {
    handlers: Vec<Box<dyn MessageHandler>>,
}

impl MessageRouter {
    /// 创建一个空的消息路由器
    pub fn new() -> Self {
        Self {
            handlers: Vec::new(),
        }
    }

    /// 注册一个消息处理器
    pub fn register(&mut self, handler: Box<dyn MessageHandler>) {
        self.handlers.push(handler);
    }

    /// 将消息依次传递给所有已注册的处理器
    pub fn route(&mut self, root: &mut Root, msg: Message) {
        let mut current_msg = Some(msg);

        for handler in &mut self.handlers {
            if let Some(msg) = current_msg {
                current_msg = handler.handle(root, msg);
            } else {
                break;
            }
        }

        // 如果还有未处理的消息，记录警告。
        // 打印完整消息（历史版本只打印 Discriminant(n)，无法区分是哪个
        // 变体，噪音告警完全不可诊断）
        if let Some(unhandled) = current_msg {
            tracing::warn!("未处理的消息: {:?}", unhandled);
        }
    }
}

impl Default for MessageRouter {
    fn default() -> Self {
        Self::new()
    }
}

/// 创建配置好的消息路由器
pub fn create_message_router() -> MessageRouter {
    let mut router = MessageRouter::new();
    router.register(Box::new(CollaborationHandler::new()));
    router.register(Box::new(CloudHandler::new()));
    router.register(Box::new(DialogHandler::new()));
    router.register(Box::new(SettingsHandler::new()));
    router.register(Box::new(VelocityHandler::new()));
    router.register(Box::new(LoopRangeHandler::new()));
    router.register(Box::new(ToolbarHandler::new()));
    router
}

/// 分派单条消息：先尝试 `Root` 直接处理，未处理再交给路由器。
///
/// 这是运行时 `Host::route_message` 与测试入口 `Root::update` 共用的分派语义，
/// 严格等价于「`try_handle_direct` 未命中则 `router.route`」的旧逻辑。
///
/// # 参数
/// * `root` — 待处理消息的 `Root` 可变引用
/// * `router` — 复用的消息路由器可变引用
/// * `message` — 待分派的单条消息
pub(crate) fn dispatch_single(root: &mut Root, router: &mut MessageRouter, message: Message) {
    if !root.try_handle_direct(&message) {
        router.route(root, message);
    }
}

/// 分派一条消息：批量消息先递归展开，再逐条走完整分派逻辑。
///
/// 与旧的两条入口（运行时 `Host::route_message`、测试 `Root::update`）保持
/// 一致的展开顺序，确保每个子消息都经过 `dispatch_single` 的直接处理 + 路由。
///
/// # 参数
/// * `root` — 待处理消息的 `Root` 可变引用
/// * `router` — 复用的消息路由器可变引用
/// * `message` — 待分派的消息（`Batch` 会先展开）
pub(crate) fn dispatch(root: &mut Root, router: &mut MessageRouter, message: Message) {
    // 批量消息先展开，使每个子消息都能走完整的分发逻辑
    if let Message::Batch(messages) = message {
        for message in messages {
            dispatch(root, router, message);
        }
        return;
    }
    dispatch_single(root, router, message);
}

impl Root {
    /// 直接处理不需要路由的消息
    /// 返回 true 表示消息已被处理
    pub(crate) fn try_handle_direct(&mut self, msg: &Message) -> bool {
        match msg {
            Message::Core(event) => {
                self.handle_core_event(event.clone());
                true
            }
            Message::Window(event) => {
                self.handle_window_event(event.clone());
                true
            }
            Message::Help(action) => {
                self.handle_help_action(action.clone());
                true
            }
            Message::ShapeDrawer(action) => {
                self.handle_shape_drawer_action(action.clone());
                true
            }
            Message::Sidebar(event) => {
                // 已处理：Sidebar 事件在 handle_sidebar_event 中执行完毕。
                // 注意不能把"是否需要重绘"当作"是否已处理"——否则无需重绘的
                // Sidebar 消息（如音轨列表 hover 移动、重命名输入）会误落入
                // MessageRouter 并在尾部刷"未处理的消息"噪音 WARN。
                self.handle_sidebar_event(event.clone());
                true
            }
            Message::EditorAction(action) => {
                self.handle_editor_action(action.clone());
                true
            }
            Message::PianoRollContextMenu(action) => {
                self.handle_piano_roll_context_menu(action.clone());
                true
            }
            Message::MaskPanel(action) => {
                self.handle_mask_panel(*action);
                true
            }
            Message::RightSidebar(action) => {
                self.handle_right_sidebar_action(action.clone());
                true
            }
            _ => self.try_handle_simple_state(msg),
        }
    }

    /// 处理单条消息（供测试与内部调用复用）
    ///
    /// 复刻应用运行时 `Host::route_message` 的分发组合：先尝试 `Root` 直接处理，
    /// 未处理的消息再交给 `MessageRouter` 路由到各专用处理器（Toolbar/Dialog/...）。
    /// 与运行时使用同一套分发逻辑，保证测试与产品行为一致。
    ///
    /// PPQ / BPM 编辑只由工具栏输入框的失焦信号（`DashboardBlur` →
    /// `PpqEditConfirmed` / `BpmEditConfirmed`）收口。这里不再保留「任意非 PPQ
    /// 消息即自动确认」的兜底：生产分发走 `Host::route_message`（不经过本函数），
    /// 兜底只会让测试断言一个生产不存在的行为；而且旧兜底用 `parse::<u16>()`，
    /// 与输入框允许的整数表达式不同口径。
    pub fn update(&mut self, message: Message) {
        // 把常驻分派链 take 出来，绕开 `&mut self` 与 `&mut self.message_router` 的
        // 双重可变借用；分派期间若发生重入（嵌套 update），此处取到 None 会经
        // unwrap_or_else 自动新建临时链，分派结束后原链归位，语义不变。
        let mut router = self
            .message_router
            .take()
            .unwrap_or_else(create_message_router);
        dispatch(self, &mut router, message);
        self.message_router = Some(router);
    }
}

#[cfg(test)]
mod tests;
