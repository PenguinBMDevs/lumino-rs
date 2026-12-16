//! 共享测试工具

use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Mutex;
use tokio::time::sleep;

use lumino_collaboration::client::CollaborationEvent;
use lumino_collaboration::types::{
    ClientConfig, MousePosition, NoteAction, NoteBatchOperation, SyncNote,
};

/// 等待事件的辅助结构
#[derive(Clone)]
pub struct EventCollector {
    events: Arc<Mutex<Vec<CollaborationEvent>>>,
}

impl Default for EventCollector {
    fn default() -> Self {
        Self::new()
    }
}

impl EventCollector {
    pub fn new() -> Self {
        Self {
            events: Arc::new(Mutex::new(Vec::new())),
        }
    }

    pub fn callback(&self) -> impl Fn(CollaborationEvent) + Clone + Send + 'static {
        let events = Arc::clone(&self.events);
        move |event| {
            let events = Arc::clone(&events);
            let event_clone = event.clone();
            tokio::spawn(async move {
                let mut lock = events.lock().await;
                println!("  [Event] 收到事件: {:?}", event_clone);
                lock.push(event_clone);
            });
        }
    }

    pub async fn wait_for<T, F>(&self, predicate: F, timeout_ms: u64) -> Option<T>
    where
        F: Fn(&CollaborationEvent) -> Option<T>,
    {
        let start = std::time::Instant::now();
        while start.elapsed().as_millis() < timeout_ms as u128 {
            {
                let lock = self.events.lock().await;
                for event in lock.iter().rev() {
                    if let Some(result) = predicate(event) {
                        return Some(result);
                    }
                }
            }
            sleep(Duration::from_millis(100)).await;
        }
        None
    }

    pub async fn contains_event<F>(&self, predicate: F, timeout_ms: u64) -> bool
    where
        F: Fn(&CollaborationEvent) -> bool,
    {
        self.wait_for(|e| if predicate(e) { Some(()) } else { None }, timeout_ms)
            .await
            .is_some()
    }

    #[allow(dead_code)]
    pub async fn get_events(&self) -> Vec<CollaborationEvent> {
        self.events.lock().await.clone()
    }
}

// 以下 helper 由多个集成测试二进制共享；部分二进制未全部使用，统一允许 dead_code。
/// 构造指向指定协作服务器的客户端配置（空密码）。
///
/// # 参数
/// * `server_host` — 协作服务器主机名或域名。
/// * `server_port` — 协作服务器端口。
/// * `username` — 连接使用的用户名。
///
/// # 返回值
/// 返回填好服务器地址、端口与用户名的 [`ClientConfig`]，密码为空串。
#[allow(dead_code)]
pub fn client_config(server_host: &str, server_port: u16, username: &str) -> ClientConfig {
    ClientConfig {
        server_host: server_host.to_string(),
        server_port,
        username: username.to_string(),
        password: String::new(),
    }
}

/// 等待 `Authenticated` 事件，返回认证后的用户 ID。
///
/// # 参数
/// * `collector` — 已绑定到客户端回调的事件收集器。
/// * `timeout_message` — 超时后构造错误信息使用的静态文本。
///
/// # 返回值
/// * `Ok(user_id)` — 5000 毫秒内收到认证事件，返回其中的用户 ID。
/// * `Err` — 超时未收到认证事件，错误信息为 `timeout_message`。
#[allow(dead_code)]
pub async fn wait_authenticated(
    collector: &EventCollector,
    timeout_message: &'static str,
) -> Result<String, Box<dyn std::error::Error>> {
    let user_id = collector
        .wait_for(
            |e| {
                if let CollaborationEvent::Authenticated { user_id, .. } = e {
                    Some(user_id.clone())
                } else {
                    None
                }
            },
            5000,
        )
        .await;
    user_id.ok_or_else(|| timeout_message.into())
}

/// 等待对端收到指定鼠标位置（比较发送者 ID 与 x/y 坐标，超时 5000 毫秒）。
///
/// # 参数
/// * `receiver` — 接收端的事件收集器。
/// * `sender_id` — 期望的发送者用户 ID。
/// * `position` — 期望收到的鼠标位置。
///
/// # 返回值
/// 收到匹配的 `MouseUpdate` 事件返回 `true`，否则返回 `false`。
#[allow(dead_code)]
pub async fn wait_mouse(
    receiver: &EventCollector,
    sender_id: &str,
    position: &MousePosition,
) -> bool {
    receiver
        .contains_event(
            |e| {
                if let CollaborationEvent::MouseUpdate {
                    user_id,
                    position: received,
                    ..
                } = e
                {
                    user_id.as_str() == sender_id
                        && received.x == position.x
                        && received.y == position.y
                } else {
                    false
                }
            },
            5000,
        )
        .await
}

/// 等待对端收到同 tick/key 的添加音符（超时 5000 毫秒）。
///
/// # 参数
/// * `receiver` — 接收端的事件收集器。
/// * `sender_id` — 期望的发送者用户 ID。
/// * `note` — 期望收到的音符，按 tick 与 key 比较。
///
/// # 返回值
/// 收到匹配的 `NoteBatch` 添加事件返回 `true`，否则返回 `false`。
#[allow(dead_code)]
pub async fn wait_note(receiver: &EventCollector, sender_id: &str, note: &SyncNote) -> bool {
    receiver
        .contains_event(
            |e| {
                if let CollaborationEvent::NoteBatch { user_id, operation } = e
                    && user_id.as_str() == sender_id
                    && operation.action == NoteAction::Add
                    && let Some(received) = operation.notes.first()
                {
                    return received.tick == note.tick && received.key == note.key;
                }
                false
            },
            5000,
        )
        .await
}

/// 构造单音符添加操作（源/目标轨均为 0，无偏移，时间戳为当前毫秒）。
///
/// # 参数
/// * `note` — 待添加的音符。
///
/// # 返回值
/// 返回填好的 [`NoteBatchOperation`]。
#[allow(dead_code)]
pub fn add_note_operation(note: &SyncNote) -> NoteBatchOperation {
    NoteBatchOperation {
        action: NoteAction::Add,
        notes: vec![note.clone()],
        source_track: Some(0),
        target_track: Some(0),
        tick_offset: None,
        key_offset: None,
        timestamp: chrono::Utc::now().timestamp_millis() as u64,
    }
}
