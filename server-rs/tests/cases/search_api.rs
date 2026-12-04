//! 搜索：FTS5 索引同步、三类命中、过滤口径与参数边界。

use axum::http::StatusCode;
use serde_json::Value;

use crate::common::{create_agent, create_room, get, post, setup, TestApp};

async fn create_room_with_agent(app: &TestApp, name: &str) -> (i64, i64) {
    let agent = create_agent(app, name).await;
    let agent_id = agent["id"].as_i64().unwrap();
    let room = create_room(app, &format!("{name}房"), &[agent_id]).await;
    (room["id"].as_i64().unwrap(), agent_id)
}

async fn insert_message(app: &TestApp, id: i64, room_id: i64, seq: i64, content: &str) {
    sqlx::query(
        "INSERT INTO messages (id, room_id, seq, sender_type, status, content, created_at)
         VALUES (?, ?, ?, 'user', 'final', ?, ?)",
    )
    .bind(id)
    .bind(room_id)
    .bind(seq)
    .bind(content)
    .bind(seq)
    .execute(app.state.db.pool())
    .await
    .expect("insert message");
}

async fn insert_task(app: &TestApp, id: i64, room_id: i64, title: &str, description: &str) {
    sqlx::query(
        "INSERT INTO tasks (id, room_id, title, description, status, created_at, updated_at)
         VALUES (?, ?, ?, ?, 'backlog', 1, 1)",
    )
    .bind(id)
    .bind(room_id)
    .bind(title)
    .bind(description)
    .execute(app.state.db.pool())
    .await
    .expect("insert task");
}

async fn insert_session(
    app: &TestApp,
    id: i64,
    room_id: i64,
    agent_id: i64,
    harness: &str,
    harness_session_id: &str,
) {
    sqlx::query(
        "INSERT INTO agent_sessions
           (id, room_id, agent_id, harness, harness_session_id, status, storage_dir, created_at)
         VALUES (?, ?, ?, ?, ?, 'active', ?, 1)",
    )
    .bind(id)
    .bind(room_id)
    .bind(agent_id)
    .bind(harness)
    .bind(harness_session_id)
    .bind(format!("room-{room_id}/agent-{agent_id}/s-{id}"))
    .execute(app.state.db.pool())
    .await
    .expect("insert session");
}

fn array<'a>(body: &'a Value, key: &str) -> &'a Vec<Value> {
    body[key].as_array().expect("array field")
}

#[tokio::test]
async fn searches_messages_tasks_and_sessions() {
    let app = setup().await;
    let (room_id, agent_id) = create_room_with_agent(&app, "搜索甲").await;
    let (other_room_id, _) = create_room_with_agent(&app, "搜索乙").await;
    insert_message(&app, 1, room_id, 1, "部署流程说明").await;
    insert_message(&app, 2, room_id, 2, "无关内容").await;
    insert_task(&app, 1, room_id, "发布计划", "灰度与回滚").await;
    insert_session(&app, 1, room_id, agent_id, "zcode", "sess_abc").await;

    let response = get(&app, "/api/search?q=%E9%83%A8%E7%BD%B2").await;
    assert_eq!(response.status, StatusCode::OK, "{:?}", response.body);
    assert_eq!(response.body["query"], "部署");
    let messages = array(&response.body, "messages");
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0]["messageId"], 1);
    assert_eq!(messages[0]["roomId"], room_id);
    assert_eq!(messages[0]["roomName"], "搜索甲房");
    assert_eq!(messages[0]["roomType"], "group");
    assert_eq!(messages[0]["senderType"], "user");
    let snippet = messages[0]["snippet"].as_str().unwrap();
    assert!(snippet.contains('\u{1}'), "片段必须带命中起始标记：{snippet}");
    assert!(snippet.contains('\u{2}'), "片段必须带命中结束标记：{snippet}");
    assert!(snippet.contains("部署"));
    assert!(array(&response.body, "tasks").is_empty());
    assert!(array(&response.body, "sessions").is_empty());

    let tasks = get(&app, "/api/search?q=%E5%8F%91%E5%B8%83").await;
    assert_eq!(tasks.status, StatusCode::OK, "{:?}", tasks.body);
    let task_items = array(&tasks.body, "tasks");
    assert_eq!(task_items.len(), 1);
    assert_eq!(task_items[0]["taskId"], 1);
    assert_eq!(task_items[0]["title"], "发布计划");
    assert!(task_items[0]["snippet"].as_str().unwrap().contains('\u{1}'));

    let sessions = get(&app, "/api/search?q=zcode").await;
    assert_eq!(sessions.status, StatusCode::OK, "{:?}", sessions.body);
    let session_items = array(&sessions.body, "sessions");
    assert_eq!(session_items.len(), 1);
    assert_eq!(session_items[0]["sessionId"], 1);
    assert_eq!(session_items[0]["agentName"], "搜索甲");
    assert_eq!(session_items[0]["harness"], "zcode");
    assert!(session_items[0]["snippet"]
        .as_str()
        .unwrap()
        .contains('\u{1}'));

    let by_room_name = get(&app, "/api/search?q=%E6%90%9C%E7%B4%A2%E7%94%B2%E6%88%BF").await;
    assert_eq!(by_room_name.status, StatusCode::OK);
    assert_eq!(array(&by_room_name.body, "sessions").len(), 1);

    let only_messages = get(&app, "/api/search?q=zcode&kind=messages").await;
    assert_eq!(only_messages.status, StatusCode::OK);
    assert!(array(&only_messages.body, "messages").is_empty());
    assert!(array(&only_messages.body, "sessions").is_empty());

    let scoped = get(&app, &format!("/api/search?q=%E9%83%A8%E7%BD%B2&roomId={other_room_id}")).await;
    assert_eq!(scoped.status, StatusCode::OK);
    assert!(array(&scoped.body, "messages").is_empty());

    let scoped_hit = get(&app, &format!("/api/search?q=%E9%83%A8%E7%BD%B2&roomId={room_id}")).await;
    assert_eq!(scoped_hit.status, StatusCode::OK);
    assert_eq!(array(&scoped_hit.body, "messages").len(), 1);

    let zero_limit = get(&app, "/api/search?q=%E9%83%A8%E7%BD%B2&limit=0").await;
    assert_eq!(zero_limit.status, StatusCode::OK);
    assert_eq!(array(&zero_limit.body, "messages").len(), 1, "limit=0 截断为 1");
}

#[tokio::test]
async fn index_follows_message_task_and_session_writes() {
    let app = setup().await;
    let (room_id, agent_id) = create_room_with_agent(&app, "索引同步").await;
    insert_message(&app, 1, room_id, 1, "旧词甲").await;
    let initial = get(&app, "/api/search?q=%E6%97%A7%E8%AF%8D%E7%94%B2").await;
    assert_eq!(array(&initial.body, "messages").len(), 1);

    sqlx::raw_sql("UPDATE messages SET content = '新词乙' WHERE id = 1;")
        .execute(app.state.db.pool())
        .await
        .unwrap();
    let old = get(&app, "/api/search?q=%E6%97%A7%E8%AF%8D%E7%94%B2").await;
    let new = get(&app, "/api/search?q=%E6%96%B0%E8%AF%8D%E4%B9%99").await;
    assert!(array(&old.body, "messages").is_empty(), "旧正文必须退出索引");
    assert_eq!(array(&new.body, "messages").len(), 1);

    sqlx::raw_sql("UPDATE messages SET content = '', deleted_at = 42 WHERE id = 1;")
        .execute(app.state.db.pool())
        .await
        .unwrap();
    let deleted = get(&app, "/api/search?q=%E6%96%B0%E8%AF%8D%E4%B9%99").await;
    assert!(array(&deleted.body, "messages").is_empty(), "软删消息不应命中");

    insert_task(&app, 1, room_id, "旧任务", "旧描述").await;
    let task_initial = get(&app, "/api/search?q=%E6%97%A7%E4%BB%BB%E5%8A%A1").await;
    assert_eq!(array(&task_initial.body, "tasks").len(), 1);
    sqlx::raw_sql(
        "UPDATE tasks SET title = '新任务', description = '新描述', updated_at = 2 WHERE id = 1;",
    )
    .execute(app.state.db.pool())
    .await
    .unwrap();
    let task_old = get(&app, "/api/search?q=%E6%97%A7%E4%BB%BB%E5%8A%A1").await;
    let task_new = get(&app, "/api/search?q=%E6%96%B0%E6%8F%8F%E8%BF%B0").await;
    assert!(array(&task_old.body, "tasks").is_empty());
    assert_eq!(array(&task_new.body, "tasks").len(), 1);

    insert_session(&app, 1, room_id, agent_id, "fake", "sess_old").await;
    let session_initial = get(&app, "/api/search?q=sess_old").await;
    assert_eq!(array(&session_initial.body, "sessions").len(), 1);
    sqlx::raw_sql("UPDATE agent_sessions SET harness_session_id = 'sess_new' WHERE id = 1;")
        .execute(app.state.db.pool())
        .await
        .unwrap();
    let session_old = get(&app, "/api/search?q=sess_old").await;
    let session_new = get(&app, "/api/search?q=sess_new").await;
    assert!(array(&session_old.body, "sessions").is_empty());
    assert_eq!(array(&session_new.body, "sessions").len(), 1);
}

#[tokio::test]
async fn excludes_archived_rooms() {
    let app = setup().await;
    let (room_id, agent_id) = create_room_with_agent(&app, "归档搜索").await;
    insert_message(&app, 1, room_id, 1, "归档前关键词").await;
    insert_task(&app, 1, room_id, "归档任务", "归档描述").await;
    insert_session(&app, 1, room_id, agent_id, "fake", "sess_archive").await;

    let archived = post(&app, &format!("/api/rooms/{room_id}/archive"), Value::Null).await;
    assert_eq!(archived.status, StatusCode::OK, "{:?}", archived.body);

    for query in ["%E5%BD%92%E6%A1%A3%E5%89%8D", "%E5%BD%92%E6%A1%A3%E4%BB%BB%E5%8A%A1", "sess_archive"] {
        let response = get(&app, &format!("/api/search?q={query}")).await;
        assert_eq!(response.status, StatusCode::OK);
        assert!(array(&response.body, "messages").is_empty());
        assert!(array(&response.body, "tasks").is_empty());
        assert!(array(&response.body, "sessions").is_empty());
    }

    let scoped = get(&app, &format!("/api/search?q=%E5%BD%92%E6%A1%A3%E5%89%8D&roomId={room_id}")).await;
    assert!(array(&scoped.body, "messages").is_empty(), "归档房间即使显式限定也不返回");

    let restored = post(&app, &format!("/api/rooms/{room_id}/restore"), Value::Null).await;
    assert_eq!(restored.status, StatusCode::OK, "{:?}", restored.body);
    let after = get(&app, "/api/search?q=%E5%BD%92%E6%A1%A3%E5%89%8D").await;
    assert_eq!(array(&after.body, "messages").len(), 1);
}

#[tokio::test]
async fn handles_chinese_and_match_syntax() {
    let app = setup().await;
    let (room_id, _) = create_room_with_agent(&app, "语法边界").await;
    insert_message(&app, 1, room_id, 1, "收到通知，请处理").await;

    let chinese = get(&app, "/api/search?q=%E9%80%9A%E7%9F%A5").await;
    assert_eq!(chinese.status, StatusCode::OK, "{:?}", chinese.body);
    assert_eq!(array(&chinese.body, "messages").len(), 1);

    for raw in ["%22", "*", "AND", "%28", "%29", "%E9%83%A8%22%E7%BD%B2", "a%20AND%20b"] {
        let response = get(&app, &format!("/api/search?q={raw}")).await;
        assert_eq!(
            response.status,
            StatusCode::OK,
            "q={raw} 不应返回错误：{:?}",
            response.body
        );
    }

    for path in [
        "/api/search",
        "/api/search?q=",
        "/api/search?q=%20%20",
    ] {
        let response = get(&app, path).await;
        assert_eq!(response.status, StatusCode::OK, "{path}");
        assert!(array(&response.body, "messages").is_empty());
        assert!(array(&response.body, "tasks").is_empty());
        assert!(array(&response.body, "sessions").is_empty());
    }

    for path in [
        "/api/search?q=x&kind=bad",
        "/api/search?q=x&roomId=0",
        "/api/search?q=x&roomId=-1",
        "/api/search?q=x&roomId=abc",
        "/api/search?q=x&limit=abc",
    ] {
        let response = get(&app, path).await;
        assert_eq!(response.status, StatusCode::BAD_REQUEST, "{path}");
    }

    sqlx::raw_sql(
        "WITH RECURSIVE seq(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM seq WHERE n < 55)
         INSERT INTO messages (room_id, seq, sender_type, status, content, created_at)
         SELECT 1, n + 100, 'user', 'final', '批量关键词', n FROM seq;",
    )
    .execute(app.state.db.pool())
    .await
    .unwrap();
    let capped = get(&app, "/api/search?q=%E6%89%B9%E9%87%8F%E5%85%B3%E9%94%AE%E8%AF%8D&limit=999").await;
    assert_eq!(capped.status, StatusCode::OK);
    assert_eq!(array(&capped.body, "messages").len(), 50, "limit 最多 50");
}
