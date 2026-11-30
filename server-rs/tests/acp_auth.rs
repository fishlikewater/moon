//! ACP 认证引导端点：终端登录与客户端 authenticate。
//!
//! 认证成功/超时/拒绝都用 fake agent 真实进程验证；Qoder 这类需要
//! 用户完成浏览器登录的场景只做人工冒烟。

use axum::http::StatusCode;
use serde_json::{json, Value};

mod common;

use common::*;

const FAKE_AGENT_SCRIPT: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/fixtures/acp_fake_agent.mjs"
);

fn require_node() {
    let ok = std::process::Command::new("node")
        .arg("--version")
        .output()
        .map(|output| output.status.success())
        .unwrap_or(false);
    assert!(ok, "认证端点测试需要 PATH 中可用的 node 来运行 fake ACP agent");
}

async fn create_harness(app: &TestApp, extra_args: &[&str]) -> i64 {
    let mut args = vec![FAKE_AGENT_SCRIPT];
    args.extend_from_slice(extra_args);
    let created = post(
        app,
        "/api/custom-harnesses",
        json!({ "name": "fake-auth", "command": "node", "args": args }),
    )
    .await;
    assert_eq!(created.status, StatusCode::CREATED, "{:?}", created.body);
    created.body["id"].as_i64().unwrap()
}

fn error_message(response: &ApiResponse) -> String {
    response.body["error"]["message"]
        .as_str()
        .unwrap_or_default()
        .to_string()
}

#[tokio::test]
async fn authenticate_agent_method_probes_and_persists() {
    require_node();
    let app = setup().await;
    let id = create_harness(&app, &["--auth-method", "agent:test-login:Test login"]).await;
    let probe = post_empty(&app, &format!("/api/custom-harnesses/{id}/probe")).await;
    assert_eq!(probe.status, StatusCode::OK, "{:?}", probe.body);

    let response = post(
        &app,
        &format!("/api/custom-harnesses/{id}/authenticate"),
        json!({}),
    )
    .await;
    assert_eq!(response.status, StatusCode::OK, "{:?}", response.body);
    assert_eq!(response.body["models"].as_array().unwrap().len(), 2);
    assert!(response.body["probedAt"].as_i64().unwrap() > 0);

    let fetched = get(&app, &format!("/api/custom-harnesses/{id}")).await;
    assert_eq!(fetched.body["probeError"], Value::Null);
    let methods = fetched.body["authMethods"].as_array().unwrap();
    assert_eq!(methods.len(), 1);
    assert_eq!(methods[0]["id"], "test-login");
    assert_eq!(methods[0]["kind"], "agent");
}

#[tokio::test]
async fn authenticate_rejects_terminal_method() {
    require_node();
    let app = setup().await;
    let id = create_harness(&app, &["--auth-method", "terminal:oauth:OAuth"]).await;

    // 先探测一次落库声明。
    let probe = post_empty(&app, &format!("/api/custom-harnesses/{id}/probe")).await;
    assert_eq!(probe.status, StatusCode::OK, "{:?}", probe.body);

    let response = post(
        &app,
        &format!("/api/custom-harnesses/{id}/authenticate"),
        json!({ "methodId": "oauth" }),
    )
    .await;
    assert_eq!(response.status, StatusCode::BAD_REQUEST, "{:?}", response.body);
    assert!(
        error_message(&response).contains("终端登录"),
        "terminal 方式应指向终端：{:?}",
        response.body
    );
}

#[tokio::test]
async fn authenticate_multiple_agent_methods_requires_method_id() {
    require_node();
    let app = setup().await;
    let id = create_harness(
        &app,
        &[
            "--auth-method",
            "agent:first:First login",
            "--auth-method",
            "agent:second:Second login",
        ],
    )
    .await;
    let probe = post_empty(&app, &format!("/api/custom-harnesses/{id}/probe")).await;
    assert_eq!(probe.status, StatusCode::OK, "{:?}", probe.body);

    let response = post(
        &app,
        &format!("/api/custom-harnesses/{id}/authenticate"),
        json!({}),
    )
    .await;
    assert_eq!(response.status, StatusCode::BAD_REQUEST, "{:?}", response.body);
    assert!(
        error_message(&response).contains("指定 methodId"),
        "{:?}",
        response.body
    );
}

#[tokio::test]
async fn authenticate_timeout_falls_back_to_terminal_login() {
    require_node();
    let app = setup().await;
    let id = create_harness(
        &app,
        &[
            "--auth-method",
            "agent:slow-login:Slow login",
            "--authenticate",
            "hang",
        ],
    )
    .await;
    let probe = post_empty(&app, &format!("/api/custom-harnesses/{id}/probe")).await;
    assert_eq!(probe.status, StatusCode::OK, "{:?}", probe.body);

    let response = post(
        &app,
        &format!("/api/custom-harnesses/{id}/authenticate"),
        json!({ "timeoutSecs": 1 }),
    )
    .await;
    assert_eq!(
        response.status,
        StatusCode::INTERNAL_SERVER_ERROR,
        "{:?}",
        response.body
    );
    assert!(
        error_message(&response).contains("改为终端登录"),
        "超时文案应降级到终端登录：{:?}",
        response.body
    );

    // 认证失败不写探测失败快照，但 initialize 声明仍要保留。
    let fetched = get(&app, &format!("/api/custom-harnesses/{id}")).await;
    assert_eq!(fetched.body["probeError"], Value::Null);
    assert_eq!(fetched.body["authMethods"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn login_validates_method_and_derives_command() {
    require_node();
    let app = setup().await;
    let id = create_harness(
        &app,
        &["--auth-method", "terminal:oauth:OAuth:--login-exit"],
    )
    .await;
    let probe = post_empty(&app, &format!("/api/custom-harnesses/{id}/probe")).await;
    assert_eq!(probe.status, StatusCode::OK, "{:?}", probe.body);

    let missing = post(&app, &format!("/api/custom-harnesses/{id}/login"), json!({})).await;
    assert_eq!(missing.status, StatusCode::BAD_REQUEST, "{:?}", missing.body);

    let unknown = post(
        &app,
        &format!("/api/custom-harnesses/{id}/login"),
        json!({ "methodId": "missing" }),
    )
    .await;
    assert_eq!(unknown.status, StatusCode::BAD_REQUEST, "{:?}", unknown.body);

    let started = post(
        &app,
        &format!("/api/custom-harnesses/{id}/login"),
        json!({ "methodId": "oauth" }),
    )
    .await;
    assert_eq!(started.status, StatusCode::OK, "{:?}", started.body);
    assert!(started.body["pid"].as_u64().unwrap() > 0);
    let command = started.body["command"].as_str().unwrap();
    assert!(command.ends_with("--login-exit"), "命令应追加声明参数：{command}");
    assert!(command.contains("node"), "命令应包含条目程序：{command}");

    let missing_item = post(
        &app,
        "/api/custom-harnesses/999/login",
        json!({ "methodId": "oauth" }),
    )
    .await;
    assert_eq!(
        missing_item.status,
        StatusCode::NOT_FOUND,
        "{:?}",
        missing_item.body
    );
}

#[tokio::test]
async fn login_rejects_agent_method_without_preset() {
    require_node();
    let app = setup().await;
    let id = create_harness(&app, &["--auth-method", "agent:custom-login:Custom login"]).await;
    let probe = post_empty(&app, &format!("/api/custom-harnesses/{id}/probe")).await;
    assert_eq!(probe.status, StatusCode::OK, "{:?}", probe.body);

    let response = post(
        &app,
        &format!("/api/custom-harnesses/{id}/login"),
        json!({ "methodId": "custom-login" }),
    )
    .await;
    assert_eq!(response.status, StatusCode::CONFLICT, "{:?}", response.body);
    assert!(
        error_message(&response).contains("终端登录命令"),
        "{:?}",
        response.body
    );
}
