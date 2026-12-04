/**
 * 协作UI集成测试
 *
 * 测试场景：
 * 1. 两个客户端连接到协作服务器
 * 2. 客户端A发送鼠标位置，验证客户端B能收到并显示
 * 3. 客户端A放置音符，验证客户端B能收到并显示
 * 4. 客户端B发送鼠标位置，验证客户端A能收到并显示
 * 5. 客户端B放置音符，验证客户端A能收到并显示
 *
 * 服务器: lumino-02.afeu20u3jfocas.dpdns.org:80
 */
mod common;

use std::time::Duration;
use tokio::time::sleep;

use lumino_collaboration::client::{CollaborationClient, CollaborationEvent};
use lumino_collaboration::types::{
    ClientConfig, MousePosition, NoteAction, NoteBatchOperation, SyncNote,
};

use common::EventCollector;

/// 外部协作服务器地址。
const SERVER_HOST: &str = "lumino-02.afeu20u3jfocas.dpdns.org";
/// 外部协作服务器端口。
const SERVER_PORT: u16 = 80;

/// 所有协作UI测试的主入口
/// 需要外部协作服务器，默认忽略。
/// 运行: `cargo test test_collaboration_ui_all -- --ignored`
#[tokio::test]
#[ignore = "需要外部协作服务器"]
async fn test_collaboration_ui_all() -> Result<(), Box<dyn std::error::Error>> {
    println!("\n======================================================");
    println!("  协作UI集成测试套件");
    println!("  服务器: lumino-02.afeu20u3jfocas.dpdns.org:80");
    println!("======================================================\n");

    let mut all_passed = true;
    let mut results = Vec::new();

    // 测试1: 鼠标指针同步
    println!("\n>>> 开始测试 1/3: 鼠标指针同步\n");
    match test_mouse_cursor_sync_internal().await {
        Ok(_) => {
            println!("✓ 测试 1/3 通过: 鼠标指针同步\n");
            results.push(("鼠标指针同步", true, None));
        }
        Err(e) => {
            println!("✗ 测试 1/3 失败: 鼠标指针同步 - {}\n", e);
            results.push(("鼠标指针同步", false, Some(e.to_string())));
            all_passed = false;
        }
    }

    // 等待一段时间，确保服务器资源释放
    sleep(Duration::from_millis(2000)).await;

    // 测试2: 音符批量同步
    println!("\n>>> 开始测试 2/3: 音符批量同步\n");
    match test_note_batch_sync_internal().await {
        Ok(_) => {
            println!("✓ 测试 2/3 通过: 音符批量同步\n");
            results.push(("音符批量同步", true, None));
        }
        Err(e) => {
            println!("✗ 测试 2/3 失败: 音符批量同步 - {}\n", e);
            results.push(("音符批量同步", false, Some(e.to_string())));
            all_passed = false;
        }
    }

    // 等待一段时间，确保服务器资源释放
    sleep(Duration::from_millis(2000)).await;

    // 测试3: 鼠标指针连续移动同步
    println!("\n>>> 开始测试 3/3: 鼠标指针连续移动同步\n");
    match test_mouse_movement_sync_internal().await {
        Ok(_) => {
            println!("✓ 测试 3/3 通过: 鼠标指针连续移动同步\n");
            results.push(("鼠标指针连续移动同步", true, None));
        }
        Err(e) => {
            println!("✗ 测试 3/3 失败: 鼠标指针连续移动同步 - {}\n", e);
            results.push(("鼠标指针连续移动同步", false, Some(e.to_string())));
            all_passed = false;
        }
    }

    // 打印最终总结
    println!("\n======================================================");
    println!("  测试总结");
    println!("======================================================");
    for (name, passed, error) in &results {
        if *passed {
            println!("✓ {}", name);
        } else {
            println!(
                "✗ {} - {}",
                name,
                error.as_ref().unwrap_or(&"未知错误".to_string())
            );
        }
    }
    println!("======================================================\n");

    if all_passed {
        println!("🎉 所有测试通过！协作功能正常工作。");
        Ok(())
    } else {
        Err("部分测试失败".into())
    }
}

/// 打印测试标题段。
fn print_header(title: &str) {
    println!("======================================================");
    println!("  {title}");
    println!("======================================================\n");
}

/// 打印测试总结段（标题、检查项、收尾）。
fn print_summary(title: &str, checks: &[&str], tail: &str) {
    println!("======================================================");
    println!("  {title}");
    println!("======================================================");
    for check in checks {
        println!("{check}");
    }
    println!();
    println!("🎉 {tail}");
    println!("======================================================\n");
}

/// 构造指向外部协作服务器的客户端配置（空密码）。
fn client_config(username: &str) -> ClientConfig {
    ClientConfig {
        server_host: SERVER_HOST.to_string(),
        server_port: SERVER_PORT,
        username: username.to_string(),
        password: String::new(),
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

/// 已连接并完成认证的测试客户端。
struct Session {
    client: CollaborationClient,
    collector: EventCollector,
    user_id: String,
    invite_code: String,
}

impl Session {
    /// 步骤1：创建房间并等待认证。
    async fn host(username: &str, room_name: &str) -> Result<Self, Box<dyn std::error::Error>> {
        println!("步骤1: 客户端A连接服务器并创建房间");
        println!("----------------------------------------");

        let collector = EventCollector::new();
        let mut client = CollaborationClient::new(client_config(username));
        client.set_event_callback(collector.callback());

        println!("  正在创建房间并连接...");
        let room_name = room_name.to_string();
        let create = client.create_room_and_connect(room_name).await?;
        println!("  ✓ 连接成功");
        println!("  ✓ 房间创建成功，邀请码: {}", create.room.invite_code);

        // 获取实际认证后的 userId
        let user_id = wait_authenticated(&collector, "客户端A认证超时").await?;
        let invite_code = create.room.invite_code.clone();

        println!("  ✓ 客户端A认证成功，ID: {user_id}");
        println!();
        Ok(Self {
            client,
            collector,
            user_id,
            invite_code,
        })
    }

    /// 步骤2：加入房间并等待认证。
    async fn join(username: &str, invite: &str) -> Result<Self, Box<dyn std::error::Error>> {
        println!("步骤2: 客户端B加入房间");
        println!("----------------------------------------");

        let collector = EventCollector::new();
        let mut client = CollaborationClient::new(client_config(username));
        client.set_event_callback(collector.callback());

        println!("  正在加入房间 (邀请码: {invite})...");
        client.join_room_and_connect(invite.to_string()).await?;
        println!("  ✓ 连接成功");

        // 等待认证
        let user_id = wait_authenticated(&collector, "客户端B认证超时").await?;
        println!("  ✓ 客户端B认证成功，ID: {user_id}");
        Ok(Self {
            client,
            collector,
            user_id,
            invite_code: invite.to_string(),
        })
    }
}

/// 等待房间加入事件（`UserJoined` 或 `Authenticated`）。
async fn wait_room_join(collector: &EventCollector) -> Result<(), Box<dyn std::error::Error>> {
    println!("  等待用户事件...");
    sleep(Duration::from_millis(3000)).await;

    let joined = collector
        .contains_event(
            |e| {
                println!("  检查事件: {:?}", e);
                matches!(e, CollaborationEvent::UserJoined { .. })
                    || matches!(e, CollaborationEvent::Authenticated { .. })
            },
            10000,
        )
        .await;

    if !joined {
        return Err("客户端B加入房间超时".into());
    }
    println!("  ✓ 客户端B加入房间成功");
    println!();
    Ok(())
}

/// 等待对端收到指定鼠标位置。
async fn wait_mouse(receiver: &EventCollector, sender_id: &str, position: &MousePosition) -> bool {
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

/// 等待对端收到同 tick/key 的添加音符。
async fn wait_note(receiver: &EventCollector, sender_id: &str, note: &SyncNote) -> bool {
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

/// 构造单音符添加操作（源/目标轨均为 0）。
fn add_note_operation(note: &SyncNote) -> NoteBatchOperation {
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

/// 批量测试用的三个音符（C/E/G，相邻八分位置）。
fn batch_notes() -> Vec<SyncNote> {
    vec![
        SyncNote {
            tick: 0.0,
            key: 60,
            length: 480.0,
            velocity: 100,
            channel: 0,
            track_index: 0,
        },
        SyncNote {
            tick: 480.0,
            key: 64,
            length: 480.0,
            velocity: 100,
            channel: 0,
            track_index: 0,
        },
        SyncNote {
            tick: 960.0,
            key: 67,
            length: 480.0,
            velocity: 100,
            channel: 0,
            track_index: 0,
        },
    ]
}

/// 连续移动测试用的 5 个鼠标位置。
fn movement_positions() -> [MousePosition; 5] {
    [
        MousePosition {
            x: 100.0,
            y: 100.0,
            view_state: None,
        },
        MousePosition {
            x: 200.0,
            y: 150.0,
            view_state: None,
        },
        MousePosition {
            x: 300.0,
            y: 200.0,
            view_state: None,
        },
        MousePosition {
            x: 400.0,
            y: 250.0,
            view_state: None,
        },
        MousePosition {
            x: 500.0,
            y: 300.0,
            view_state: None,
        },
    ]
}

/// 步骤3+4：A→B 鼠标位置与音符同步。
async fn check_a_to_b_sync(
    session_a: &Session,
    session_b: &Session,
) -> Result<(), Box<dyn std::error::Error>> {
    // 步骤3: 测试A->B鼠标指针同步
    println!("步骤3: 测试A->B鼠标指针同步");
    println!("----------------------------------------");

    let mouse_pos_a = MousePosition {
        x: 150.0,
        y: 250.0,
        view_state: None,
    };

    println!(
        "  客户端A发送鼠标位置: x={}, y={}",
        mouse_pos_a.x, mouse_pos_a.y
    );
    session_a.client.send_mouse_position(mouse_pos_a.clone())?;
    if !wait_mouse(&session_b.collector, &session_a.user_id, &mouse_pos_a).await {
        return Err("客户端B未收到A的鼠标位置更新".into());
    }
    println!("  ✓ 客户端B收到A的鼠标位置更新 - 鼠标指针投影可见");
    println!();

    // 步骤4: 测试A->B音符同步
    println!("步骤4: 测试A->B音符同步");
    println!("----------------------------------------");

    let note_a = SyncNote {
        tick: 2880.0,
        key: 65,
        length: 480.0,
        velocity: 110,
        channel: 0,
        track_index: 0,
    };

    println!(
        "  客户端A发送音符添加: tick={}, key={}",
        note_a.tick, note_a.key
    );
    session_a
        .client
        .send_note_batch(add_note_operation(&note_a))?;
    if !wait_note(&session_b.collector, &session_a.user_id, &note_a).await {
        return Err("客户端B未收到A的音符更新".into());
    }
    println!("  ✓ 客户端B收到A的音符更新 - 音符同步成功");
    println!();
    Ok(())
}

/// 步骤5+6：B→A 鼠标位置与音符同步。
async fn check_b_to_a_sync(
    session_a: &Session,
    session_b: &Session,
) -> Result<(), Box<dyn std::error::Error>> {
    // 步骤5: 测试B->A鼠标指针同步
    println!("步骤5: 测试B->A鼠标指针同步");
    println!("----------------------------------------");

    let mouse_pos_b = MousePosition {
        x: 300.0,
        y: 400.0,
        view_state: None,
    };

    println!(
        "  客户端B发送鼠标位置: x={}, y={}",
        mouse_pos_b.x, mouse_pos_b.y
    );
    session_b.client.send_mouse_position(mouse_pos_b.clone())?;
    if !wait_mouse(&session_a.collector, &session_b.user_id, &mouse_pos_b).await {
        return Err("客户端A未收到B的鼠标位置更新".into());
    }
    println!("  ✓ 客户端A收到B的鼠标位置更新 - 鼠标指针投影可见");
    println!();

    // 步骤6: 测试B->A音符同步
    println!("步骤6: 测试B->A音符同步");
    println!("----------------------------------------");

    let note_b = SyncNote {
        tick: 3840.0,
        key: 72,
        length: 480.0,
        velocity: 90,
        channel: 1,
        track_index: 0,
    };

    println!(
        "  客户端B发送音符添加: tick={}, key={}",
        note_b.tick, note_b.key
    );
    session_b
        .client
        .send_note_batch(add_note_operation(&note_b))?;
    if !wait_note(&session_a.collector, &session_b.user_id, &note_b).await {
        return Err("客户端A未收到B的音符更新".into());
    }
    println!("  ✓ 客户端A收到B的音符更新 - 音符同步成功");
    println!();
    Ok(())
}

/// 内部函数：测试鼠标指针同步
async fn test_mouse_cursor_sync_internal() -> Result<(), Box<dyn std::error::Error>> {
    print_header("测试鼠标指针同步");

    let session_a = Session::host("客户端A", "测试房间").await?;
    let invite_code = session_a.invite_code.clone();
    let session_b = Session::join("客户端B", &invite_code).await?;
    wait_room_join(&session_b.collector).await?;

    check_a_to_b_sync(&session_a, &session_b).await?;
    check_b_to_a_sync(&session_a, &session_b).await?;

    // 测试总结
    print_summary(
        "鼠标指针同步测试总结",
        &[
            "✓ 客户端A连接并创建房间 - 通过",
            "✓ 客户端B加入房间 - 通过",
            "✓ A->B鼠标指针同步 - 通过 (投影可见)",
            "✓ A->B音符同步 - 通过",
            "✓ B->A鼠标指针同步 - 通过 (投影可见)",
            "✓ B->A音符同步 - 通过",
        ],
        "鼠标指针同步测试通过！",
    );
    Ok(())
}

/// 步骤3：A 发送三个音符的批量添加，B 断言收到。
async fn check_batch_sync(
    session_a: &Session,
    session_b: &Session,
) -> Result<(), Box<dyn std::error::Error>> {
    // 步骤3: 客户端A发送批量音符
    println!("步骤3: 客户端A发送批量音符");
    println!("----------------------------------------");

    let notes = batch_notes();
    let operation = NoteBatchOperation {
        action: NoteAction::Add,
        notes: notes.clone(),
        source_track: Some(0),
        target_track: Some(0),
        tick_offset: None,
        key_offset: None,
        timestamp: chrono::Utc::now().timestamp_millis() as u64,
    };

    println!("  客户端A发送批量音符添加: {} 个音符", notes.len());
    session_a.client.send_note_batch(operation)?;

    // 客户端B等待接收批量音符更新
    let received_batch = session_b
        .collector
        .contains_event(
            |e| {
                if let CollaborationEvent::NoteBatch { user_id, operation } = e
                    && user_id.as_str() == session_a.user_id.as_str()
                    && operation.action == NoteAction::Add
                {
                    return operation.notes.len() == 3;
                }
                false
            },
            5000,
        )
        .await;

    if !received_batch {
        return Err("客户端B未收到A的批量音符更新".into());
    }
    println!("  ✓ 客户端B收到A的批量音符更新 - 批量同步成功");
    println!();
    Ok(())
}

/// 步骤3：A 连续发送 5 个鼠标位置，B 断言收到最后一个。
async fn check_movement_sync(
    session_a: &Session,
    session_b: &Session,
) -> Result<(), Box<dyn std::error::Error>> {
    // 步骤3: 测试鼠标指针连续移动
    println!("步骤3: 测试鼠标指针连续移动同步");
    println!("----------------------------------------");

    let positions = movement_positions();
    for (i, pos) in positions.iter().enumerate() {
        println!("  发送位置 {}: x={}, y={}", i + 1, pos.x, pos.y);
        session_a.client.send_mouse_position(pos.clone())?;
        sleep(Duration::from_millis(100)).await;
    }

    // 客户端B等待接收最后一个鼠标位置
    let last_pos = positions
        .last()
        .ok_or("positions 列表不应为空，测试数据已预填 5 个位置")?;
    if !wait_mouse(&session_b.collector, &session_a.user_id, last_pos).await {
        return Err("客户端B未收到A的最后鼠标位置".into());
    }
    println!("  ✓ 客户端B收到A的鼠标位置更新 - 连续移动同步成功");
    println!();
    Ok(())
}

/// 内部函数：测试音符批量同步
async fn test_note_batch_sync_internal() -> Result<(), Box<dyn std::error::Error>> {
    print_header("测试音符批量同步");

    let session_a = Session::host("批量测试A", "批量测试房间").await?;
    let invite_code = session_a.invite_code.clone();
    let session_b = Session::join("批量测试B", &invite_code).await?;

    // 等待房间加入事件
    sleep(Duration::from_millis(3000)).await;
    println!();

    check_batch_sync(&session_a, &session_b).await?;

    // 测试总结
    print_summary(
        "音符批量同步测试总结",
        &[
            "✓ 客户端A连接并创建房间 - 通过",
            "✓ 客户端B加入房间 - 通过",
            "✓ 客户端A发送批量音符 - 通过",
            "✓ 客户端B接收批量音符 - 通过",
        ],
        "音符批量同步测试通过！",
    );
    Ok(())
}

/// 内部函数：测试鼠标指针连续移动同步
async fn test_mouse_movement_sync_internal() -> Result<(), Box<dyn std::error::Error>> {
    print_header("测试鼠标指针连续移动同步");

    let session_a = Session::host("移动测试A", "移动测试房间").await?;
    let invite_code = session_a.invite_code.clone();
    let session_b = Session::join("移动测试B", &invite_code).await?;

    // 等待房间加入事件
    sleep(Duration::from_millis(3000)).await;
    println!();

    check_movement_sync(&session_a, &session_b).await?;

    // 测试总结
    print_summary(
        "鼠标指针连续移动同步测试总结",
        &[
            "✓ 客户端A连接并创建房间 - 通过",
            "✓ 客户端B加入房间 - 通过",
            "✓ 鼠标指针连续移动同步 - 通过",
        ],
        "鼠标指针连续移动同步测试通过！",
    );
    Ok(())
}
