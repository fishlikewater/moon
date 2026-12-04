
use std::path::Path;

use axum::http::StatusCode;
use crate::common::{builtin_moderator_id, create_agent, get, put, setup};
use serde_json::json;

fn normalized(path: &str) -> String {
    path.replace('\\', "/")
}

async fn profile_get(app: &crate::common::TestApp, agent_id: i64) -> crate::common::ApiResponse {
    get(app, &format!("/api/agents/{agent_id}/profile")).await
}

#[tokio::test]
async fn get_returns_empty_files_for_new_agent() {
    let app = setup().await;
    let agent = create_agent(&app, "研究员").await;
    let agent_id = agent["id"].as_i64().unwrap();

    let response = profile_get(&app, agent_id).await;
    assert_eq!(response.status, StatusCode::OK, "{:?}", response.body);
    assert_eq!(response.body["agentId"], agent_id);
    assert_eq!(response.body["agentName"], "研究员");
    assert!(normalized(response.body["homeDir"].as_str().unwrap())
        .ends_with(&format!("agents/{agent_id}")));
    for section in ["rules", "memory"] {
        assert_eq!(response.body[section]["content"], "");
        assert_eq!(response.body[section]["chars"], 0);
        assert_eq!(response.body[section]["limit"], 8_000);
    }
}

#[tokio::test]
async fn put_then_get_roundtrip_keeps_unchanged_section() {
    let app = setup().await;
    let agent = create_agent(&app, "写手").await;
    let agent_id = agent["id"].as_i64().unwrap();

    let rules_only = put(
        &app,
        &format!("/api/agents/{agent_id}/profile"),
        json!({ "rules": "先读代码，再动手" }),
    )
    .await;
    assert_eq!(rules_only.status, StatusCode::OK, "{:?}", rules_only.body);
    assert_eq!(rules_only.body["rules"]["content"], "先读代码，再动手");
    assert_eq!(rules_only.body["rules"]["chars"], 8);
    assert_eq!(rules_only.body["memory"]["content"], "");

    let memory_only = put(
        &app,
        &format!("/api/agents/{agent_id}/profile"),
        json!({ "memory": "用户偏好中文回答" }),
    )
    .await;
    assert_eq!(memory_only.status, StatusCode::OK, "{:?}", memory_only.body);
    assert_eq!(memory_only.body["rules"]["content"], "先读代码，再动手");
    assert_eq!(memory_only.body["memory"]["content"], "用户偏好中文回答");
    assert_eq!(memory_only.body["memory"]["chars"], 8);

    let both = put(
        &app,
        &format!("/api/agents/{agent_id}/profile"),
        json!({ "rules": "规则二", "memory": "记忆二" }),
    )
    .await;
    assert_eq!(both.status, StatusCode::OK, "{:?}", both.body);
    assert_eq!(both.body["rules"]["content"], "规则二");
    assert_eq!(both.body["memory"]["content"], "记忆二");

    let fetched = profile_get(&app, agent_id).await;
    assert_eq!(fetched.status, StatusCode::OK);
    assert_eq!(fetched.body["rules"]["content"], "规则二");
    assert_eq!(fetched.body["memory"]["content"], "记忆二");

    let home = fetched.body["homeDir"].as_str().unwrap();
    let rules_path = Path::new(home).join("AGENTS.md");
    let memory_path = Path::new(home).join("MEMORY.md");
    assert_eq!(
        std::fs::read_to_string(rules_path).unwrap(),
        "规则二"
    );
    assert_eq!(
        std::fs::read_to_string(memory_path).unwrap(),
        "记忆二"
    );
}

#[tokio::test]
async fn rejects_unknown_agent_and_builtin() {
    let app = setup().await;

    let unknown = profile_get(&app, 999_999).await;
    assert_eq!(unknown.status, StatusCode::NOT_FOUND);
    assert_eq!(unknown.body["error"]["code"], "NOT_FOUND");

    let builtin_id = builtin_moderator_id(&app).await;
    let builtin_get = profile_get(&app, builtin_id).await;
    assert_eq!(builtin_get.status, StatusCode::BAD_REQUEST);
    assert_eq!(builtin_get.body["error"]["code"], "VALIDATION_FAILED");

    let builtin_put = put(
        &app,
        &format!("/api/agents/{builtin_id}/profile"),
        json!({ "rules": "不应写入" }),
    )
    .await;
    assert_eq!(builtin_put.status, StatusCode::BAD_REQUEST);
    assert_eq!(builtin_put.body["error"]["code"], "VALIDATION_FAILED");
}

#[tokio::test]
async fn rejects_oversized_content() {
    let app = setup().await;
    let agent = create_agent(&app, "长文成员").await;
    let agent_id = agent["id"].as_i64().unwrap();

    let response = put(
        &app,
        &format!("/api/agents/{agent_id}/profile"),
        json!({ "rules": "x".repeat(8_001) }),
    )
    .await;
    assert_eq!(response.status, StatusCode::BAD_REQUEST);
    assert_eq!(response.body["error"]["code"], "VALIDATION_FAILED");
}

#[tokio::test]
async fn rejects_invalid_body_and_id() {
    let app = setup().await;
    let agent = create_agent(&app, "校验成员").await;
    let agent_id = agent["id"].as_i64().unwrap();

    let not_object = put(
        &app,
        &format!("/api/agents/{agent_id}/profile"),
        json!(["nope"]),
    )
    .await;
    assert_eq!(not_object.status, StatusCode::BAD_REQUEST);
    assert_eq!(not_object.body["error"]["message"], "请求体必须是 JSON 对象");

    let empty = put(&app, &format!("/api/agents/{agent_id}/profile"), json!({})).await;
    assert_eq!(empty.status, StatusCode::BAD_REQUEST);
    assert_eq!(empty.body["error"]["message"], "至少提供 rules 或 memory");

    let non_string = put(
        &app,
        &format!("/api/agents/{agent_id}/profile"),
        json!({ "rules": 1 }),
    )
    .await;
    assert_eq!(non_string.status, StatusCode::BAD_REQUEST);
    assert_eq!(non_string.body["error"]["message"], "rules 必须是字符串");

    let null_value = put(
        &app,
        &format!("/api/agents/{agent_id}/profile"),
        json!({ "memory": null }),
    )
    .await;
    assert_eq!(null_value.status, StatusCode::BAD_REQUEST);
    assert_eq!(null_value.body["error"]["message"], "memory 必须是字符串");

    let invalid_id = get(&app, "/api/agents/abc/profile").await;
    assert_eq!(invalid_id.status, StatusCode::BAD_REQUEST);
    assert_eq!(invalid_id.body["error"]["code"], "VALIDATION_FAILED");
}
