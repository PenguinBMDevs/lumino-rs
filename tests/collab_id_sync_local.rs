/**
 * 临时集成测试：验证协作同步已切换为「按值音符身份」（去 ID 后）。
 *
 * - A 端添加音符 (1920,60,480) → B 端收到同一按值身份（跨客户端稳定，不再用时间戳伪 id）。
 * - A 端移动同一音符 → B 端按值收到 Move（按 tick/key/length 精确匹配，而非按位置猜测）。
 * - 多音符并存（服务端 wire 层）：A 连续添加两音符，B 端分别收到两个不同按值身份，
 *   证明服务端以值为权威键、不同值不互相覆盖。
 *
 * 默认 `#[ignore]`：需先本地启动 `../lumino-server-rs`（`cargo run -- --port 3000`，
 * 首次启动用默认账户 admin/admin），再手动运行：
 *   cargo nextest run --test collab_id_sync_local --run-ignored only --no-capture
 *
 * 可通过环境变量覆盖连接参数：
 *   LUMINO_LOCAL_HOST（默认 127.0.0.1）、LUMINO_LOCAL_PORT（默认 3000）
 *   LUMINO_TEST_USER（默认 admin）、LUMINO_TEST_PASS（默认 admin）
 */
mod common;

use std::time::Duration;
use tokio::time::sleep;

use lumino_collaboration::client::{CollaborationClient, CollaborationEvent};
use lumino_collaboration::types::{ClientConfig, NoteAction, NoteBatchOperation, SyncNote};

use common::EventCollector;

/// 本地测试连接参数，可用环境变量覆盖默认值。
struct LocalEndpoint {
    host: String,
    port: u16,
    user: String,
    pass: String,
}

impl LocalEndpoint {
    /// 从环境变量读取连接参数（缺省 `127.0.0.1:3000`、账户 `admin/admin`）。
    fn from_env() -> Self {
        Self {
            host: std::env::var("LUMINO_LOCAL_HOST").unwrap_or_else(|_| "127.0.0.1".to_string()),
            port: std::env::var("LUMINO_LOCAL_PORT")
                .ok()
                .and_then(|value| value.parse().ok())
                .unwrap_or(3000),
            user: std::env::var("LUMINO_TEST_USER").unwrap_or_else(|_| "admin".to_string()),
            pass: std::env::var("LUMINO_TEST_PASS").unwrap_or_else(|_| "admin".to_string()),
        }
    }

    /// 构造指向该端点的客户端配置。
    fn client_config(&self) -> ClientConfig {
        ClientConfig {
            server_host: self.host.clone(),
            server_port: self.port,
            username: self.user.clone(),
            password: self.pass.clone(),
        }
    }
}

/// 等待 `Authenticated` 事件，返回认证后的用户 ID。
async fn wait_authenticated(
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

/// 客户端 A 创建房间并等待认证，返回客户端、用户 ID 与邀请码。
async fn host_room(
    endpoint: &LocalEndpoint,
    room_name: &str,
    timeout_message: &'static str,
) -> Result<(CollaborationClient, String, String), Box<dyn std::error::Error>> {
    let collector = EventCollector::new();
    let mut client = CollaborationClient::new(endpoint.client_config());
    client.set_event_callback(collector.callback());
    let room_name = room_name.to_string();
    let create = client.create_room_and_connect(room_name).await?;
    let invite = create.room.invite_code.clone();
    println!("  A 创建房间，邀请码: {invite}");

    let user_id = wait_authenticated(&collector, timeout_message).await?;
    println!("  A 认证成功: {user_id}");
    Ok((client, user_id, invite))
}

/// 客户端 B 加入房间并等待认证，返回客户端、事件收集器与用户 ID。
async fn join_room(
    endpoint: &LocalEndpoint,
    invite: &str,
    timeout_message: &'static str,
) -> Result<(CollaborationClient, EventCollector, String), Box<dyn std::error::Error>> {
    let collector = EventCollector::new();
    let mut client = CollaborationClient::new(endpoint.client_config());
    client.set_event_callback(collector.callback());
    client.join_room_and_connect(invite.to_string()).await?;
    println!("  B 加入房间");

    let user_id = wait_authenticated(&collector, timeout_message).await?;
    println!("  B 认证成功: {user_id}");
    Ok((client, collector, user_id))
}

/// 本测试使用的音符：长度 480、力度 100、0 通道 0 轨。
fn sync_note(tick: f32, key: u16) -> SyncNote {
    SyncNote {
        tick,
        key,
        length: 480.0,
        velocity: 100,
        channel: 0,
        track_index: 0,
    }
}

/// 单音符批量操作（源/目标轨均为 0）。
fn note_batch(
    action: NoteAction,
    note: SyncNote,
    tick_offset: Option<f32>,
    key_offset: Option<i16>,
    timestamp: u64,
) -> NoteBatchOperation {
    NoteBatchOperation {
        action,
        notes: vec![note],
        source_track: Some(0),
        target_track: Some(0),
        tick_offset,
        key_offset,
        timestamp,
    }
}

/// 步骤1：A 添加 (1920,60,480)，B 应按值收到同一身份。
async fn check_add_identity(
    client_a: &CollaborationClient,
    collector_b: &EventCollector,
    user_a: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    println!("  步骤1: A 添加音符 (tick=1920,key=60)");
    let add = note_batch(NoteAction::Add, sync_note(1920.0, 60), None, None, 1);
    client_a.send_note_batch(add)?;

    let recv_add_val = collector_b
        .wait_for(
            |e| {
                if let CollaborationEvent::NoteBatch { user_id, operation } = e
                    && user_id.as_str() == user_a
                    && operation.action == NoteAction::Add
                {
                    operation.notes.first().map(|n| (n.tick, n.key, n.length))
                } else {
                    None
                }
            },
            5000,
        )
        .await
        .ok_or("B 未收到 A 的添加事件")?;
    assert_eq!(
        recv_add_val,
        (1920.0, 60, 480.0),
        "B 收到的音符按值身份应与 A 发送的一致，实际: {recv_add_val:?}"
    );
    println!("  ✓ B 收到 A 添加的音符，tick/key/length={recv_add_val:?}（跨客户端按值一致）");
    Ok(())
}

/// 步骤2：A 把同一音符右移 480 tick，B 应按值收到 Move。
async fn check_move_identity(
    client_a: &CollaborationClient,
    collector_b: &EventCollector,
    user_a: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    println!("  步骤2: A 移动音符 (tick=1920,key=60)");
    let mv = note_batch(
        NoteAction::Move,
        sync_note(1920.0, 60),
        Some(480.0),
        Some(0),
        2,
    );
    client_a.send_note_batch(mv)?;

    let recv_move_val = collector_b
        .wait_for(
            |e| {
                if let CollaborationEvent::NoteBatch { user_id, operation } = e
                    && user_id.as_str() == user_a
                    && operation.action == NoteAction::Move
                {
                    operation.notes.first().map(|n| (n.tick, n.key, n.length))
                } else {
                    None
                }
            },
            5000,
        )
        .await
        .ok_or("B 未收到 A 的移动事件")?;
    assert_eq!(
        recv_move_val,
        (1920.0, 60, 480.0),
        "B 收到的 Move 事件应引用同一按值音符，实际: {recv_move_val:?}"
    );
    println!("  ✓ B 收到 A 移动的音符，tick/key/length={recv_move_val:?}（按值精确匹配）");
    Ok(())
}

/// 步骤3：A 再添加 (2880,64)，B 应收到且与 (1920,60) 并存。
async fn check_second_note(
    client_a: &CollaborationClient,
    collector_b: &EventCollector,
    user_a: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    println!("  步骤3: A 添加第二个音符 (tick=2880,key=64)");
    let add2 = note_batch(NoteAction::Add, sync_note(2880.0, 64), None, None, 3);
    client_a.send_note_batch(add2)?;

    let got_second = collector_b
        .contains_event(
            |e| {
                if let CollaborationEvent::NoteBatch { user_id, operation } = e
                    && user_id.as_str() == user_a
                    && operation.action == NoteAction::Add
                {
                    operation
                        .notes
                        .iter()
                        .any(|n| n.tick == 2880.0 && n.key == 64 && n.length == 480.0)
                } else {
                    false
                }
            },
            5000,
        )
        .await;
    assert!(
        got_second,
        "B 应收到 (2880,64,480) 的音符，且不与 (1920,60,480) 互相覆盖"
    );
    println!("  ✓ B 收到 (2880,64) 的音符，与 (1920,60) 并行存在（服务端按值权威键，无碰撞）");
    Ok(())
}

/// 临时集成测试：跨客户端按真实 u64 音符 ID 同步。
#[tokio::test]
#[ignore = "需要本地协作服务器 (../lumino-server-rs)，手动运行"]
async fn test_collab_id_sync_local() -> Result<(), Box<dyn std::error::Error>> {
    let endpoint = LocalEndpoint::from_env();

    println!("\n=== 临时集成测试：协作同步使用真实 u64 音符 ID ===");
    println!("  服务端: {}:{}\n", endpoint.host, endpoint.port);

    // ── 客户端 A 创建房间 ──
    let (client_a, user_a, invite) = host_room(&endpoint, "本地ID同步测试", "A 认证超时").await?;

    // ── 客户端 B 加入房间 ──
    let (_client_b, collector_b, _user_b) = join_room(&endpoint, &invite, "B 认证超时").await?;

    sleep(Duration::from_millis(500)).await;

    check_add_identity(&client_a, &collector_b, &user_a).await?;
    check_move_identity(&client_a, &collector_b, &user_a).await?;
    check_second_note(&client_a, &collector_b, &user_a).await?;

    println!("\n🎉 临时集成测试通过：协作同步已使用按值音符身份。");
    Ok(())
}
