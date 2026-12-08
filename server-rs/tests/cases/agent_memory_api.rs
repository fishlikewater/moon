//! 受控记忆 API 契约：写入、审计列表、撤销与错误码。

use axum::http::StatusCode;

use crate::common::{builtin_moderator_id, create_agent, get, post, setup};
use serde_json::json;

async fn memories_path(agent_id: i64) -> String {
    format!("/api/agents/{agent_id}/memories")
}

#[tokio::test]
async fn add_list_and_revoke_roundtrip() {
    let app = setup().await;
    let agent = create_agent(&app, "记忆成员").await;
    let agent_id = agent["id"].as_i64().unwrap();

    let added = post(
        &app,
        &memories_path(agent_id).await,
        json!({
            "content": "  用户偏好中文  ",
            "source": "cli",
            "runId": 7,
            "createdBy": "agent:1",
        }),
    )
    .await;
    assert_eq!(added.status, StatusCode::CREATED, "{:?}", added.body);
    let entry_id = added.body["id"].as_i64().unwrap();
    assert_eq!(added.body["agentId"], agent_id);
    assert_eq!(added.body["content"], "用户偏好中文");
    assert_eq!(added.body["source"], "cli");
    assert_eq!(added.body["runId"], 7);
    assert_eq!(added.body["createdBy"], "agent:1");
    assert!(added.body["createdAt"].as_i64().unwrap() > 0);
    assert!(added.body["revokedAt"].is_null());

    let listed = get(&app, &memories_path(agent_id).await).await;
    assert_eq!(listed.status, StatusCode::OK, "{:?}", listed.body);
    assert_eq!(listed.body.as_array().unwrap().len(), 1);
    assert_eq!(listed.body[0]["id"], entry_id);

    let revoked = post(
        &app,
        &format!("/api/agents/{agent_id}/memories/{entry_id}/revoke"),
        json!({ "reason": "过期" }),
    )
    .await;
    assert_eq!(revoked.status, StatusCode::OK, "{:?}", revoked.body);
    assert!(revoked.body["revokedAt"].as_i64().is_some());
    assert_eq!(revoked.body["revokeReason"], "过期");

    let active = get(&app, &memories_path(agent_id).await).await;
    assert_eq!(active.body.as_array().unwrap().len(), 0);

    let all = get(
        &app,
        &format!("/api/agents/{agent_id}/memories?includeRevoked=1"),
    )
    .await;
    assert_eq!(all.body.as_array().unwrap().len(), 1);
    assert_eq!(all.body[0]["id"], entry_id);
    assert!(all.body[0]["revokedAt"].as_i64().is_some());
}

#[tokio::test]
async fn revoke_is_idempotent_across_agents_and_missing() {
    let app = setup().await;
    let agent = create_agent(&app, "撤销成员").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let other = create_agent(&app, "其他成员").await;
    let other_id = other["id"].as_i64().unwrap();

    let added = post(
        &app,
        &memories_path(agent_id).await,
        json!({ "content": "可撤销" }),
    )
    .await;
    let entry_id = added.body["id"].as_i64().unwrap();

    let first = post(
        &app,
        &format!("/api/agents/{agent_id}/memories/{entry_id}/revoke"),
        json!({ "reason": "首次" }),
    )
    .await;
    assert_eq!(first.status, StatusCode::OK, "{:?}", first.body);
    let first_at = first.body["revokedAt"].as_i64().unwrap();

    let second = post(
        &app,
        &format!("/api/agents/{agent_id}/memories/{entry_id}/revoke"),
        json!({ "reason": "再次" }),
    )
    .await;
    assert_eq!(second.status, StatusCode::OK, "{:?}", second.body);
    assert_eq!(second.body["revokedAt"].as_i64().unwrap(), first_at);
    assert_eq!(second.body["revokeReason"], "首次");

    let cross_agent = post(
        &app,
        &format!("/api/agents/{other_id}/memories/{entry_id}/revoke"),
        json!({}),
    )
    .await;
    assert_eq!(cross_agent.status, StatusCode::NOT_FOUND);

    let missing = post(
        &app,
        &format!("/api/agents/{agent_id}/memories/999999/revoke"),
        json!({}),
    )
    .await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn rejects_builtin_unknown_and_invalid_body() {
    let app = setup().await;
    let agent = create_agent(&app, "校验成员").await;
    let agent_id = agent["id"].as_i64().unwrap();

    let unknown = get(&app, &memories_path(999_999).await).await;
    assert_eq!(unknown.status, StatusCode::NOT_FOUND);
    assert_eq!(unknown.body["error"]["code"], "NOT_FOUND");

    let builtin_id = builtin_moderator_id(&app).await;
    let builtin_add = post(
        &app,
        &memories_path(builtin_id).await,
        json!({ "content": "不应写入" }),
    )
    .await;
    assert_eq!(builtin_add.status, StatusCode::BAD_REQUEST);
    assert_eq!(builtin_add.body["error"]["code"], "VALIDATION_FAILED");

    let not_object = post(&app, &memories_path(agent_id).await, json!(["nope"])).await;
    assert_eq!(not_object.status, StatusCode::BAD_REQUEST);
    assert_eq!(
        not_object.body["error"]["message"],
        "请求体必须是 JSON 对象"
    );

    let missing_content = post(&app, &memories_path(agent_id).await, json!({})).await;
    assert_eq!(missing_content.status, StatusCode::BAD_REQUEST);
    assert_eq!(
        missing_content.body["error"]["message"],
        "缺少 content"
    );

    let blank = post(
        &app,
        &memories_path(agent_id).await,
        json!({ "content": "   " }),
    )
    .await;
    assert_eq!(blank.status, StatusCode::BAD_REQUEST);
    assert_eq!(blank.body["error"]["code"], "VALIDATION_FAILED");

    let oversized = post(
        &app,
        &memories_path(agent_id).await,
        json!({ "content": "字".repeat(2_001) }),
    )
    .await;
    assert_eq!(oversized.status, StatusCode::BAD_REQUEST);
    assert_eq!(oversized.body["error"]["code"], "VALIDATION_FAILED");

    let max_ok = post(
        &app,
        &memories_path(agent_id).await,
        json!({ "content": "字".repeat(2_000) }),
    )
    .await;
    assert_eq!(max_ok.status, StatusCode::CREATED, "{:?}", max_ok.body);
    let max_ok_id = max_ok.body["id"].as_i64().unwrap();

    let bad_created_by = post(
        &app,
        &memories_path(agent_id).await,
        json!({ "content": "内容", "createdBy": 1 }),
    )
    .await;
    assert_eq!(bad_created_by.status, StatusCode::BAD_REQUEST);

    let bad_reason = post(
        &app,
        &format!("/api/agents/{agent_id}/memories/{max_ok_id}/revoke"),
        json!({ "reason": 1 }),
    )
    .await;
    assert_eq!(bad_reason.status, StatusCode::BAD_REQUEST);

    let builtin_list = get(&app, &memories_path(builtin_id).await).await;
    assert_eq!(builtin_list.status, StatusCode::BAD_REQUEST);
    assert_eq!(builtin_list.body["error"]["code"], "VALIDATION_FAILED");

    let bad_source = post(
        &app,
        &memories_path(agent_id).await,
        json!({ "content": "内容", "source": "other" }),
    )
    .await;
    assert_eq!(bad_source.status, StatusCode::BAD_REQUEST);

    let bad_run_id = post(
        &app,
        &memories_path(agent_id).await,
        json!({ "content": "内容", "runId": "7" }),
    )
    .await;
    assert_eq!(bad_run_id.status, StatusCode::BAD_REQUEST);

    let invalid_id = get(&app, "/api/agents/abc/memories").await;
    assert_eq!(invalid_id.status, StatusCode::BAD_REQUEST);
    assert_eq!(invalid_id.body["error"]["code"], "VALIDATION_FAILED");
}
