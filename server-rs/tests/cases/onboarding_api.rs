//! 首次使用引导：完成度计数与示例房间的复用/删除语义。

use axum::http::StatusCode;
use serde_json::json;

use crate::common::*;

fn sample_provider() -> serde_json::Value {
    json!({
        "name": "引导供应商",
        "protocol": "anthropic",
        "baseUrl": "https://api.example.com/anthropic",
        "apiKey": "sk-test",
        "enabled": true,
        "models": [
            {
                "id": "guide-model",
                "name": "Guide Model",
                "contextWindow": 65536,
                "reasoningLevels": [],
                "inputTypes": ["text"]
            }
        ]
    })
}

async fn insert_user_message(app: &TestApp, room_id: i64, content: &str) {
    sqlx::query(
        "INSERT INTO messages
           (room_id, seq, sender_type, status, kind, content, created_at)
         VALUES (?, 1, 'user', 'final', 'reply', ?, 10)",
    )
    .bind(room_id)
    .bind(content)
    .execute(app.state.db.pool())
    .await
    .expect("insert user message");
}

#[tokio::test]
async fn status_reports_zero_on_fresh_state() {
    let app = setup().await;

    let response = get(&app, "/api/onboarding/status").await;

    assert_eq!(response.status, StatusCode::OK, "{:?}", response.body);
    assert_eq!(response.body["providers"], 0);
    assert_eq!(response.body["agents"], 0);
    assert_eq!(response.body["rooms"], 0);
    assert_eq!(response.body["userMessages"], 0);
    assert!(response.body["firstRoomId"].is_null());
}

#[tokio::test]
async fn status_counts_real_setup_and_ignores_direct_messages() {
    let app = setup().await;

    let provider = post(&app, "/api/api-providers", sample_provider()).await;
    assert_eq!(
        provider.status,
        StatusCode::CREATED,
        "create provider failed: {:?}",
        provider.body
    );

    let agent = create_agent(&app, "引导助手").await;
    let agent_id = agent["id"].as_i64().expect("agent id");

    let direct = post_empty(&app, &format!("/api/agents/{agent_id}/direct-chat")).await;
    assert_eq!(direct.status, StatusCode::CREATED, "{:?}", direct.body);
    let direct_id = direct.body["id"].as_i64().expect("direct room id");
    insert_user_message(&app, direct_id, "直聊里的消息").await;

    let room = create_room(&app, "引导房间", &[agent_id]).await;
    let room_id = room["id"].as_i64().expect("room id");

    let before = get(&app, "/api/onboarding/status").await;
    assert_eq!(before.body["providers"], 1);
    assert_eq!(before.body["agents"], 1);
    assert_eq!(before.body["rooms"], 1);
    assert_eq!(before.body["userMessages"], 0, "直聊消息不应计数");
    assert_eq!(before.body["firstRoomId"], room_id);

    insert_user_message(&app, room_id, "房间里的第一条").await;
    let after = get(&app, "/api/onboarding/status").await;
    assert_eq!(after.body["userMessages"], 1);
}

#[tokio::test]
async fn sample_room_is_reused_and_can_be_deleted_and_recreated() {
    let app = setup().await;
    let agent = create_agent(&app, "示例成员").await;
    let agent_id = agent["id"].as_i64().expect("agent id");
    let agents = get(&app, "/api/agents").await;
    let moderator_id = agents
        .body
        .as_array()
        .expect("agents array")
        .iter()
        .find(|entry| entry["builtinRole"] == "moderator")
        .expect("builtin moderator")["id"]
        .as_i64()
        .expect("moderator id");

    let first = post_empty(&app, "/api/onboarding/sample-room").await;
    assert_eq!(first.status, StatusCode::OK, "{:?}", first.body);
    let first_id = first.body["id"].as_i64().expect("sample room id");
    assert_eq!(first.body["name"], "示例房间");
    assert_eq!(first.body["roomType"], "group");
    let members = first.body["memberIds"]
        .as_array()
        .expect("sample members");
    assert!(
        members.contains(&json!(agent_id)),
        "示例房间应包含非内置智能体：{members:?}"
    );
    assert!(
        members.contains(&json!(moderator_id)),
        "示例房间应包含内置主持人：{members:?}"
    );
    let workspace = first.body["workspaceDir"]
        .as_str()
        .expect("sample workspace");
    assert!(
        std::path::Path::new(workspace).is_dir(),
        "示例房间工作区应存在：{workspace}"
    );
    assert!(
        std::path::Path::new(workspace).starts_with(app.dir.path().join("sessions")),
        "示例房间工作区应位于 storage_root 下：{workspace}"
    );

    let reused = post_empty(&app, "/api/onboarding/sample-room").await;
    assert_eq!(reused.status, StatusCode::OK);
    assert_eq!(reused.body["id"], first_id, "重复调用应复用同一房间");

    let listed = get(&app, "/api/rooms").await;
    assert!(
        listed
            .body
            .as_array()
            .expect("rooms array")
            .iter()
            .any(|room| room["id"] == first_id),
        "示例房间应出现在房间列表：{:?}",
        listed.body
    );

    let deleted = delete(&app, &format!("/api/rooms/{first_id}")).await;
    assert_eq!(deleted.status, StatusCode::NO_CONTENT);

    let recreated = post_empty(&app, "/api/onboarding/sample-room").await;
    assert_eq!(recreated.status, StatusCode::OK, "{:?}", recreated.body);
    let recreated_id = recreated.body["id"].as_i64().expect("recreated id");
    assert_ne!(recreated_id, first_id, "删除后再次创建应得到新房间");
}
