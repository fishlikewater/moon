//! 读位、未读与房间概览契约。

use axum::http::StatusCode;
use serde_json::{json, Value};

use crate::common::{create_agent, create_room, get, patch, setup, TestApp};

async fn insert_message_status(
    app: &TestApp,
    room_id: i64,
    id: i64,
    seq: i64,
    sender_type: &str,
    kind: &str,
    status: &str,
    thread_root_id: Option<i64>,
    deleted_at: Option<i64>,
) {
    sqlx::query(
        "INSERT INTO messages
           (id, room_id, seq, sender_type, sender_agent_id, status, kind,
            content, thread_root_id, deleted_at, created_at)
         VALUES (?, ?, ?, ?, NULL, ?, ?, '内容', ?, ?, 1)",
    )
    .bind(id)
    .bind(room_id)
    .bind(seq)
    .bind(sender_type)
    .bind(status)
    .bind(kind)
    .bind(thread_root_id)
    .bind(deleted_at)
    .execute(app.state.db.pool())
    .await
    .expect("insert message");
}

async fn insert_message(
    app: &TestApp,
    room_id: i64,
    id: i64,
    seq: i64,
    sender_type: &str,
    kind: &str,
    thread_root_id: Option<i64>,
    deleted_at: Option<i64>,
) {
    insert_message_status(
        app,
        room_id,
        id,
        seq,
        sender_type,
        kind,
        "final",
        thread_root_id,
        deleted_at,
    )
    .await;
}

fn overview_room(overview: &Value, room_id: i64) -> Value {
    overview
        .as_array()
        .expect("overview array")
        .iter()
        .find(|item| item["room"]["id"] == room_id)
        .cloned()
        .unwrap_or_else(|| panic!("overview 缺少房间 {room_id}：{overview}"))
}

async fn create_room_with_agent(app: &TestApp, name: &str) -> (i64, i64) {
    let agent = create_agent(app, name).await;
    let agent_id = agent["id"].as_i64().unwrap();
    let room = create_room(app, &format!("{name}房"), &[agent_id]).await;
    (room["id"].as_i64().unwrap(), agent_id)
}

#[tokio::test]
async fn read_state_roundtrip_and_monotonic() {
    let app = setup().await;
    let (room_id, _) = create_room_with_agent(&app, "读位回环").await;

    insert_message(&app, room_id, 10, 1, "agent", "reply", None, None).await;
    insert_message(&app, room_id, 11, 2, "agent", "reply", None, None).await;

    let initial = get(&app, &format!("/api/rooms/{room_id}/read-state")).await;
    assert_eq!(initial.status, StatusCode::OK, "{:?}", initial.body);
    assert_eq!(initial.body["lastReadSeq"], 0);
    assert_eq!(initial.body["lastReadMessageId"], 0);
    assert_eq!(initial.body["unreadCount"], 2);

    let advanced = patch(
        &app,
        &format!("/api/rooms/{room_id}/read-state"),
        json!({ "lastReadMessageId": 11 }),
    )
    .await;
    assert_eq!(advanced.status, StatusCode::OK, "{:?}", advanced.body);
    assert_eq!(advanced.body["lastReadSeq"], 2);
    assert_eq!(advanced.body["lastReadMessageId"], 11);
    assert_eq!(advanced.body["unreadCount"], 0);

    // 更小的已存在消息不回退读位。
    let older = patch(
        &app,
        &format!("/api/rooms/{room_id}/read-state"),
        json!({ "lastReadMessageId": 10 }),
    )
    .await;
    assert_eq!(older.status, StatusCode::OK, "{:?}", older.body);
    assert_eq!(older.body["lastReadMessageId"], 11);
    assert_eq!(older.body["lastReadSeq"], 2);
    assert_eq!(older.body["unreadCount"], 0);

    let reloaded = get(&app, &format!("/api/rooms/{room_id}/read-state")).await;
    assert_eq!(reloaded.body, older.body);
}

#[tokio::test]
async fn read_state_rejects_foreign_thread_or_unknown_message() {
    let app = setup().await;
    let (room_a, _) = create_room_with_agent(&app, "读位甲").await;
    let (room_b, _) = create_room_with_agent(&app, "读位乙").await;

    insert_message(&app, room_a, 20, 1, "agent", "reply", None, None).await;
    insert_message(&app, room_b, 30, 1, "agent", "reply", None, None).await;
    insert_message(&app, room_a, 21, 2, "agent", "reply", Some(20), None).await;

    let foreign = patch(
        &app,
        &format!("/api/rooms/{room_b}/read-state"),
        json!({ "lastReadMessageId": 20 }),
    )
    .await;
    assert_eq!(foreign.status, StatusCode::BAD_REQUEST, "{:?}", foreign.body);

    let thread = patch(
        &app,
        &format!("/api/rooms/{room_a}/read-state"),
        json!({ "lastReadMessageId": 21 }),
    )
    .await;
    assert_eq!(thread.status, StatusCode::BAD_REQUEST, "{:?}", thread.body);

    let unknown = patch(
        &app,
        &format!("/api/rooms/{room_a}/read-state"),
        json!({ "lastReadMessageId": 999_999 }),
    )
    .await;
    assert_eq!(unknown.status, StatusCode::BAD_REQUEST, "{:?}", unknown.body);

    let invalid_body = patch(
        &app,
        &format!("/api/rooms/{room_a}/read-state"),
        json!({ "lastReadMessageId": "not-a-number" }),
    )
    .await;
    assert_eq!(
        invalid_body.status,
        StatusCode::BAD_REQUEST,
        "{:?}",
        invalid_body.body
    );

    let missing_room = get(&app, "/api/rooms/999999/read-state").await;
    assert_eq!(missing_room.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn unread_count_filters_and_uses_message_id_after_seq_reuse() {
    let app = setup().await;
    let (room_id, _) = create_room_with_agent(&app, "未读规则").await;

    insert_message(&app, room_id, 100, 3, "agent", "reply", None, None).await;
    insert_message(&app, room_id, 101, 4, "user", "reply", None, None).await;
    insert_message(&app, room_id, 102, 5, "agent", "progress", None, None).await;
    insert_message(&app, room_id, 103, 6, "agent", "reply", Some(100), None).await;
    insert_message(&app, room_id, 104, 7, "agent", "reply", None, Some(1)).await;
    insert_message(&app, room_id, 105, 8, "system", "reply", None, None).await;

    let initial = get(&app, &format!("/api/rooms/{room_id}/read-state")).await;
    assert_eq!(initial.body["unreadCount"], 1, "{:?}", initial.body);

    let read = patch(
        &app,
        &format!("/api/rooms/{room_id}/read-state"),
        json!({ "lastReadMessageId": 100 }),
    )
    .await;
    assert_eq!(read.body["unreadCount"], 0, "{:?}", read.body);

    // 历史清理后 seq 从 1 重新计数，但新消息 id 更大，仍应算未读。
    insert_message(&app, room_id, 200, 1, "agent", "reply", None, None).await;
    let after_reuse = get(&app, &format!("/api/rooms/{room_id}/read-state")).await;
    assert_eq!(
        after_reuse.body["unreadCount"], 1,
        "seq 复用不得把新消息判成已读：{:?}",
        after_reuse.body
    );
}

#[tokio::test]
async fn overview_status_priority_walks_all_five_levels() {
    let app = setup().await;
    let (room_id, agent_id) = create_room_with_agent(&app, "概览阶梯").await;

    // running 运行 + pending 交互：最高优先级 needs_you。
    let run_id: i64 = sqlx::query_scalar(
        "INSERT INTO agent_runs (room_id, agent_id, status, prompt, created_at)
         VALUES (?, ?, 'running', '任务', 1) RETURNING id",
    )
    .bind(room_id)
    .bind(agent_id)
    .fetch_one(app.state.db.pool())
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO interactions
           (room_id, run_id, request_id, kind, payload_json, status, created_at, expires_at)
         VALUES (?, ?, 'req-overview', 'permission', '{}', 'pending', 1, 300000)",
    )
    .bind(room_id)
    .bind(run_id)
    .execute(app.state.db.pool())
    .await
    .unwrap();
    insert_message_status(&app, room_id, 100, 1, "agent", "reply", "failed", None, None).await;
    insert_message(&app, room_id, 101, 2, "agent", "reply", None, None).await;

    let overview = get(&app, "/api/rooms/overview").await;
    assert_eq!(overview.status, StatusCode::OK, "{:?}", overview.body);
    let room = overview_room(&overview.body, room_id);
    assert_eq!(room["status"], "needs_you", "{room}");
    assert_eq!(room["pendingInteractionCount"], 1);
    assert_eq!(room["orphanedInteractionCount"], 0);
    assert_eq!(room["unreadCount"], 2, "failed agent reply 仍算未读");

    // 交互解决后落到 failed。
    sqlx::query("UPDATE interactions SET status = 'resolved' WHERE run_id = ?")
        .bind(run_id)
        .execute(app.state.db.pool())
        .await
        .unwrap();
    let overview = get(&app, "/api/rooms/overview").await;
    assert_eq!(overview_room(&overview.body, room_id)["status"], "failed");

    // 失败消息修复后落到 running。
    sqlx::query("UPDATE messages SET status = 'final' WHERE id = 100")
        .execute(app.state.db.pool())
        .await
        .unwrap();
    let overview = get(&app, "/api/rooms/overview").await;
    assert_eq!(overview_room(&overview.body, room_id)["status"], "running");

    // 运行结束后落到 unread。
    sqlx::query("UPDATE agent_runs SET status = 'succeeded' WHERE id = ?")
        .bind(run_id)
        .execute(app.state.db.pool())
        .await
        .unwrap();
    let overview = get(&app, "/api/rooms/overview").await;
    assert_eq!(overview_room(&overview.body, room_id)["status"], "unread");

    // 读到最新消息后落到 idle。
    let read = patch(
        &app,
        &format!("/api/rooms/{room_id}/read-state"),
        json!({ "lastReadMessageId": 101 }),
    )
    .await;
    assert_eq!(read.status, StatusCode::OK, "{:?}", read.body);
    let overview = get(&app, "/api/rooms/overview").await;
    let room = overview_room(&overview.body, room_id);
    assert_eq!(room["status"], "idle");
    assert_eq!(room["lastReadSeq"], 2);
    assert_eq!(room["unreadCount"], 0);
}

#[tokio::test]
async fn overview_filters_by_kind_and_rejects_unknown_kind() {
    let app = setup().await;
    let (group_room, agent_id) = create_room_with_agent(&app, "概览分组").await;

    let direct = crate::common::post_empty(
        &app,
        &format!("/api/agents/{agent_id}/direct-chat"),
    )
    .await;
    assert!(direct.status.is_success(), "{:?}", direct.body);
    let direct_room = direct.body["id"].as_i64().unwrap();

    let groups = get(&app, "/api/rooms/overview").await;
    assert_eq!(groups.status, StatusCode::OK);
    let ids: Vec<i64> = groups.body.as_array().unwrap().iter().map(|item| item["room"]["id"].as_i64().unwrap()).collect();
    assert!(ids.contains(&group_room));
    assert!(!ids.contains(&direct_room), "默认 group 不返回直聊");

    let directs = get(&app, "/api/rooms/overview?kind=direct").await;
    assert_eq!(directs.status, StatusCode::OK);
    let ids: Vec<i64> = directs.body.as_array().unwrap().iter().map(|item| item["room"]["id"].as_i64().unwrap()).collect();
    assert!(ids.contains(&direct_room));
    assert!(!ids.contains(&group_room));

    let invalid = get(&app, "/api/rooms/overview?kind=bogus").await;
    assert_eq!(invalid.status, StatusCode::BAD_REQUEST);
}
