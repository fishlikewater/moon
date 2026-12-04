//! 房间归档：列表过滤、概览与收件箱隔离、恢复与幂等。

use axum::http::StatusCode;
use serde_json::{json, Value};

use crate::common::{create_agent, create_room, get, post, setup, TestApp};

async fn create_room_with_agent(app: &TestApp, name: &str) -> (i64, i64) {
    let agent = create_agent(app, name).await;
    let agent_id = agent["id"].as_i64().unwrap();
    let room = create_room(app, &format!("{name}房"), &[agent_id]).await;
    (room["id"].as_i64().unwrap(), agent_id)
}

async fn insert_failed_run(app: &TestApp, id: i64, room_id: i64, agent_id: i64) {
    sqlx::query(
        "INSERT INTO agent_runs
           (id, room_id, agent_id, status, prompt, created_at, finished_at)
         VALUES (?, ?, ?, 'failed', '任务', 20, 30)",
    )
    .bind(id)
    .bind(room_id)
    .bind(agent_id)
    .execute(app.state.db.pool())
    .await
    .expect("insert failed run");
}

async fn insert_unread_message(app: &TestApp, room_id: i64, agent_id: i64, id: i64) {
    sqlx::query(
        "INSERT INTO messages
           (id, room_id, seq, sender_type, sender_agent_id, status, kind,
            content, created_at)
         VALUES (?, ?, 1, 'agent', ?, 'final', 'reply', '完成', 40)",
    )
    .bind(id)
    .bind(room_id)
    .bind(agent_id)
    .execute(app.state.db.pool())
    .await
    .expect("insert message");
}

fn room_ids(body: &Value) -> Vec<i64> {
    body.as_array()
        .expect("rooms array")
        .iter()
        .map(|room| room["id"].as_i64().unwrap())
        .collect()
}

async fn count_rows(app: &TestApp, sql: &str, room_id: i64) -> i64 {
    sqlx::query_scalar::<_, i64>(sql)
        .bind(room_id)
        .fetch_one(app.state.db.pool())
        .await
        .expect("count rows")
}

#[tokio::test]
async fn archive_moves_room_between_list_filters() {
    let app = setup().await;
    let (room_id, _) = create_room_with_agent(&app, "归档列表").await;
    let (other_id, _) = create_room_with_agent(&app, "另一个").await;

    let active_room = get(&app, &format!("/api/rooms/{other_id}")).await;
    assert_eq!(active_room.status, StatusCode::OK, "{:?}", active_room.body);
    assert!(active_room.body["archivedAt"].is_null());

    let archived = post(&app, &format!("/api/rooms/{room_id}/archive"), json!({})).await;
    assert_eq!(archived.status, StatusCode::OK, "{:?}", archived.body);
    assert!(archived.body["archivedAt"].as_i64().is_some());

    let archived_room = get(&app, &format!("/api/rooms/{room_id}")).await;
    assert_eq!(archived_room.status, StatusCode::OK, "{:?}", archived_room.body);
    assert!(archived_room.body["archivedAt"].as_i64().is_some());

    let active = get(&app, "/api/rooms").await;
    assert_eq!(active.status, StatusCode::OK, "{:?}", active.body);
    assert!(!room_ids(&active.body).contains(&room_id));
    assert!(room_ids(&active.body).contains(&other_id));

    for query in ["/api/rooms?archived=0", "/api/rooms?archived=active"] {
        let body = get(&app, query).await;
        assert!(!room_ids(&body.body).contains(&room_id), "{query}");
    }

    let only = get(&app, "/api/rooms?archived=1").await;
    assert_eq!(room_ids(&only.body), vec![room_id]);

    let all = get(&app, "/api/rooms?archived=all").await;
    assert!(room_ids(&all.body).contains(&room_id));
    assert!(room_ids(&all.body).contains(&other_id));

    let group_only = get(&app, "/api/rooms?kind=group&archived=1").await;
    assert_eq!(room_ids(&group_only.body), vec![room_id]);
    let direct_archived = get(&app, "/api/rooms?kind=direct&archived=1").await;
    assert!(room_ids(&direct_archived.body).is_empty());

    let invalid = get(&app, "/api/rooms?archived=bogus").await;
    assert_eq!(invalid.status, StatusCode::BAD_REQUEST, "{:?}", invalid.body);

    // 重复归档把 archived_at 刷新为当前时间，而不是保留首次值。
    sqlx::query("UPDATE rooms SET archived_at = 1 WHERE id = ?")
        .bind(room_id)
        .execute(app.state.db.pool())
        .await
        .expect("reset archived_at");
    let refreshed = post(&app, &format!("/api/rooms/{room_id}/archive"), json!({})).await;
    assert_eq!(refreshed.status, StatusCode::OK, "{:?}", refreshed.body);
    assert!(refreshed.body["archivedAt"].as_i64().unwrap() > 1);

    let restored = post(&app, &format!("/api/rooms/{room_id}/restore"), json!({})).await;
    assert_eq!(restored.status, StatusCode::OK, "{:?}", restored.body);
    assert!(restored.body["archivedAt"].is_null());
    let active = get(&app, "/api/rooms").await;
    assert!(room_ids(&active.body).contains(&room_id));
}

#[tokio::test]
async fn archived_room_is_excluded_from_overview_and_inbox() {
    let app = setup().await;
    let (room_id, agent_id) = create_room_with_agent(&app, "归档派生").await;
    insert_failed_run(&app, 1, room_id, agent_id).await;
    insert_unread_message(&app, room_id, agent_id, 100).await;
    sqlx::query(
        "INSERT INTO room_read_state
           (room_id, principal, last_read_seq, last_read_message_id, updated_at)
         VALUES (?, 'local', 1, 100, 50)",
    )
    .bind(room_id)
    .execute(app.state.db.pool())
    .await
    .expect("insert read state");

    let inbox = get(&app, "/api/inbox").await;
    assert!(inbox.body["items"]
        .as_array()
        .unwrap()
        .iter()
        .any(|item| item["roomId"] == room_id));
    let overview = get(&app, "/api/rooms/overview").await;
    assert!(overview
        .body
        .as_array()
        .unwrap()
        .iter()
        .any(|item| item["room"]["id"] == room_id));

    let before_messages = count_rows(
        &app,
        "SELECT COUNT(*) FROM messages WHERE room_id = ?",
        room_id,
    )
    .await;
    let before_read_state = count_rows(
        &app,
        "SELECT COUNT(*) FROM room_read_state WHERE room_id = ?",
        room_id,
    )
    .await;

    post(&app, &format!("/api/rooms/{room_id}/archive"), json!({})).await;
    assert_eq!(
        count_rows(
            &app,
            "SELECT COUNT(*) FROM messages WHERE room_id = ?",
            room_id
        )
        .await,
        before_messages,
        "归档不删除消息"
    );
    assert_eq!(
        count_rows(
            &app,
            "SELECT COUNT(*) FROM room_read_state WHERE room_id = ?",
            room_id
        )
        .await,
        before_read_state,
        "归档不改读位"
    );
    let inbox = get(&app, "/api/inbox").await;
    assert!(!inbox.body["items"]
        .as_array()
        .unwrap()
        .iter()
        .any(|item| item["roomId"] == room_id));
    let overview = get(&app, "/api/rooms/overview").await;
    assert!(!overview
        .body
        .as_array()
        .unwrap()
        .iter()
        .any(|item| item["room"]["id"] == room_id));

    post(&app, &format!("/api/rooms/{room_id}/restore"), json!({})).await;
    let inbox = get(&app, "/api/inbox").await;
    assert!(inbox.body["items"]
        .as_array()
        .unwrap()
        .iter()
        .any(|item| item["roomId"] == room_id));
    let overview = get(&app, "/api/rooms/overview").await;
    assert!(overview
        .body
        .as_array()
        .unwrap()
        .iter()
        .any(|item| item["room"]["id"] == room_id));
}

#[tokio::test]
async fn archive_is_idempotent_and_validates_room() {
    let app = setup().await;
    let (room_id, _) = create_room_with_agent(&app, "归档幂等").await;
    for _ in 0..2 {
        let response = post(&app, &format!("/api/rooms/{room_id}/archive"), json!({})).await;
        assert_eq!(response.status, StatusCode::OK, "{:?}", response.body);
    }
    for _ in 0..2 {
        let response = post(&app, &format!("/api/rooms/{room_id}/restore"), json!({})).await;
        assert_eq!(response.status, StatusCode::OK, "{:?}", response.body);
    }
    let missing = post(&app, "/api/rooms/9999/archive", json!({})).await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND, "{:?}", missing.body);
    let missing_room = get(&app, "/api/rooms/9999").await;
    assert_eq!(
        missing_room.status,
        StatusCode::NOT_FOUND,
        "{:?}",
        missing_room.body
    );
}
