//! 房间 webhook 管理、公开触发、鉴权、幂等与级联删除的端到端测试。

use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::http::{header, Method, Request, StatusCode};
use http_body_util::BodyExt;
use moon_server::access::AccessGuard;
use moon_server::adapters::{AdapterFactory, EventStream, HarnessAdapter};
use moon_server::db::Db;
use moon_server::domain::agent::{Agent, HarnessKind};
use moon_server::domain::now_ms;
use moon_server::domain::run_event::{RunEvent, RunInput};
use moon_server::{build_app, AppState, AppStateOptions};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tower::ServiceExt;

const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

struct FakeAdapter;

impl HarnessAdapter for FakeAdapter {
    fn kind(&self) -> HarnessKind {
        HarnessKind::Fake
    }

    fn run(&self, _input: RunInput) -> EventStream {
        Box::pin(futures_util::stream::iter(vec![Ok(RunEvent::Final(
            "webhook 运行完成".to_string(),
        ))]))
    }
}

fn factory() -> AdapterFactory {
    Arc::new(|_agent: &Agent| Ok(Arc::new(FakeAdapter) as Arc<dyn HarnessAdapter>))
}

struct TestApp {
    router: axum::Router,
    state: AppState,
    dir: tempfile::TempDir,
}

async fn setup() -> TestApp {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(dir.path().join("moon.db")).await.unwrap();
    let state = AppState::new_with_options(
        db,
        dir.path().join("sessions"),
        AppStateOptions {
            adapter_factory: Some(factory()),
            hub: None,
            access_guard: Some(AccessGuard::new(TOKEN)),
            remote_server: None,
        },
    )
    .await
    .unwrap();
    let router = build_app(state.clone());
    TestApp { router, state, dir }
}

struct ApiResponse {
    status: StatusCode,
    body: Value,
}

async fn request(
    app: &TestApp,
    method: Method,
    uri: &str,
    headers: &[(&str, &str)],
    host_token: bool,
    body: Option<Value>,
) -> ApiResponse {
    let payload = match body {
        Some(value) => Body::from(serde_json::to_vec(&value).unwrap()),
        None => Body::empty(),
    };
    let mut builder = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::CONTENT_TYPE, "application/json");
    if host_token {
        builder = builder.header(header::AUTHORIZATION, format!("Bearer {TOKEN}"));
    }
    for (name, value) in headers {
        builder = builder.header(*name, *value);
    }
    let response = app
        .router
        .clone()
        .oneshot(builder.body(payload).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let body = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap()
    };
    ApiResponse { status, body }
}

async fn host(app: &TestApp, method: Method, uri: &str, body: Option<Value>) -> ApiResponse {
    request(app, method, uri, &[], true, body).await
}

async fn trigger(
    app: &TestApp,
    token: &str,
    delivery: Option<&str>,
    body: Value,
) -> ApiResponse {
    let mut headers = vec![("x-moon-webhook-token", token)];
    if let Some(delivery) = delivery {
        headers.push(("x-moon-delivery", delivery));
    }
    request(
        app,
        Method::POST,
        "/api/webhooks/trigger",
        &headers,
        false,
        Some(body),
    )
    .await
}

async fn create_agent(app: &TestApp) -> i64 {
    let response = host(
        app,
        Method::POST,
        "/api/agents",
        Some(json!({
            "name": "Webhook 测试智能体",
            "persona": "处理外部触发",
            "harness": "fake",
        })),
    )
    .await;
    assert_eq!(response.status, StatusCode::CREATED, "{:?}", response.body);
    response.body["id"].as_i64().unwrap()
}

async fn create_room(app: &TestApp, agent_id: i64) -> i64 {
    let response = host(
        app,
        Method::POST,
        "/api/rooms",
        Some(json!({
            "name": "Webhook 测试房间",
            "workspaceDir": app.dir.path().to_string_lossy(),
            "memberIds": [agent_id],
            "permissionMode": "auto",
        })),
    )
    .await;
    assert_eq!(response.status, StatusCode::CREATED, "{:?}", response.body);
    response.body["id"].as_i64().unwrap()
}

async fn create_webhook(app: &TestApp, room_id: i64, name: &str) -> (i64, String) {
    let response = host(
        app,
        Method::POST,
        &format!("/api/rooms/{room_id}/webhooks"),
        Some(json!({ "name": name })),
    )
    .await;
    assert_eq!(response.status, StatusCode::CREATED, "{:?}", response.body);
    (
        response.body["webhook"]["id"].as_i64().unwrap(),
        response.body["token"].as_str().unwrap().to_string(),
    )
}

async fn list_tasks(app: &TestApp, room_id: i64) -> Value {
    let response = host(
        app,
        Method::GET,
        &format!("/api/rooms/{room_id}/tasks"),
        None,
    )
    .await;
    assert_eq!(response.status, StatusCode::OK, "{:?}", response.body);
    response.body
}

async fn list_runs(app: &TestApp, room_id: i64) -> Vec<Value> {
    let response = host(
        app,
        Method::GET,
        &format!("/api/rooms/{room_id}/runs"),
        None,
    )
    .await;
    assert_eq!(response.status, StatusCode::OK, "{:?}", response.body);
    response.body.as_array().unwrap().clone()
}

/// 等待房间运行列表静止：全部结束且数量连续 10 次采样不变。
async fn wait_for_quiet_runs(app: &TestApp, room_id: i64) -> Vec<Value> {
    let mut last: Vec<Value> = Vec::new();
    let mut stable = 0;
    for _ in 0..200 {
        let runs = list_runs(app, room_id).await;
        let all_done = runs.iter().all(|run| run["status"] != "running");
        if all_done && runs.len() == last.len() {
            stable += 1;
            if stable >= 10 {
                return runs;
            }
        } else {
            stable = 0;
        }
        last = runs;
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("等待运行列表静止超时");
}

async fn seed(app: &TestApp) -> (i64, i64) {
    let agent_id = create_agent(app).await;
    let room_id = create_room(app, agent_id).await;
    (agent_id, room_id)
}

#[tokio::test]
async fn webhook_lifecycle_keeps_token_secret() {
    let app = setup().await;
    let (_, room_id) = seed(&app).await;

    let (webhook_id, token) = create_webhook(&app, room_id, "CI 触发").await;
    assert_eq!(token.len(), 64);
    assert!(token.bytes().all(|byte| byte.is_ascii_hexdigit()));

    // 库内只存 SHA-256，不是明文。
    let stored: String = sqlx::query_scalar("SELECT token_hash FROM room_webhooks WHERE id = ?")
        .bind(webhook_id)
        .fetch_one(app.state.db.pool())
        .await
        .unwrap();
    assert_ne!(stored, token);
    let expected = format!("{:x}", Sha256::digest(token.as_bytes()));
    assert_eq!(stored, expected);

    let listed = host(
        &app,
        Method::GET,
        &format!("/api/rooms/{room_id}/webhooks"),
        None,
    )
    .await;
    assert_eq!(listed.status, StatusCode::OK);
    let items = listed.body.as_array().unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["name"], "CI 触发");
    assert_eq!(items[0]["roomId"], room_id);
    assert!(items[0].get("token").is_none());
    assert!(items[0].get("tokenHash").is_none());

    let removed = host(
        &app,
        Method::DELETE,
        &format!("/api/webhooks/{webhook_id}"),
        None,
    )
    .await;
    assert_eq!(removed.status, StatusCode::NO_CONTENT);
    let missing = host(
        &app,
        Method::DELETE,
        &format!("/api/webhooks/{webhook_id}"),
        None,
    )
    .await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);

    let after_delete = trigger(&app, &token, None, json!({ "title": "已失效" })).await;
    assert_eq!(after_delete.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn webhook_management_validates_room_and_name() {
    let app = setup().await;

    let missing_room = host(
        &app,
        Method::POST,
        "/api/rooms/999999/webhooks",
        Some(json!({ "name": "不存在" })),
    )
    .await;
    assert_eq!(missing_room.status, StatusCode::NOT_FOUND);

    let missing_list = host(&app, Method::GET, "/api/rooms/999999/webhooks", None).await;
    assert_eq!(missing_list.status, StatusCode::NOT_FOUND);

    let (_, room_id) = seed(&app).await;
    let blank = host(
        &app,
        Method::POST,
        &format!("/api/rooms/{room_id}/webhooks"),
        Some(json!({ "name": "   " })),
    )
    .await;
    assert_eq!(blank.status, StatusCode::BAD_REQUEST);
    assert_eq!(blank.body["error"]["code"], "VALIDATION_FAILED");
}

#[tokio::test]
async fn management_requires_host_token() {
    let app = setup().await;
    let (_, room_id) = seed(&app).await;
    let (webhook_id, _) = create_webhook(&app, room_id, "鉴权边界").await;

    // 公开白名单只放行触发端点，管理端点仍然要求主令牌。
    let list = request(
        &app,
        Method::GET,
        &format!("/api/rooms/{room_id}/webhooks"),
        &[],
        false,
        None,
    )
    .await;
    assert_eq!(list.status, StatusCode::UNAUTHORIZED);

    let remove = request(
        &app,
        Method::DELETE,
        &format!("/api/webhooks/{webhook_id}"),
        &[],
        false,
        None,
    )
    .await;
    assert_eq!(remove.status, StatusCode::UNAUTHORIZED);

    let create = request(
        &app,
        Method::POST,
        &format!("/api/rooms/{room_id}/webhooks"),
        &[],
        false,
        Some(json!({ "name": "无令牌创建" })),
    )
    .await;
    assert_eq!(create.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn trigger_creates_and_activates_task() {
    let app = setup().await;
    let (agent_id, room_id) = seed(&app).await;
    let (_, token) = create_webhook(&app, room_id, "外部流水线").await;

    let response = trigger(
        &app,
        &token,
        Some("delivery-1"),
        json!({
            "title": "来自 Webhook",
            "description": "外部系统触发",
            "priority": "high",
            "assigneeAgentId": agent_id,
        }),
    )
    .await;
    assert_eq!(response.status, StatusCode::ACCEPTED, "{:?}", response.body);
    assert_eq!(response.body["duplicate"], false);
    let task = &response.body["task"];
    assert_eq!(task["roomId"], room_id);
    assert_eq!(task["title"], "来自 Webhook");
    assert_eq!(task["description"], "外部系统触发");
    assert_eq!(task["priority"], "high");
    assert_eq!(task["assigneeAgentId"], agent_id);
    assert_eq!(task["status"], "in_progress");

    let tasks = list_tasks(&app, room_id).await;
    assert!(tasks
        .as_array()
        .unwrap()
        .iter()
        .any(|item| item["id"] == task["id"]));

    let webhook = host(
        &app,
        Method::GET,
        &format!("/api/rooms/{room_id}/webhooks"),
        None,
    )
    .await;
    assert!(webhook.body[0]["lastTriggeredAt"].as_i64().is_some());
}

#[tokio::test]
async fn trigger_requires_valid_token() {
    let app = setup().await;
    let (_, room_id) = seed(&app).await;
    let (_, token) = create_webhook(&app, room_id, "鉴权").await;

    let missing = request(
        &app,
        Method::POST,
        "/api/webhooks/trigger",
        &[],
        false,
        Some(json!({ "title": "缺少凭据" })),
    )
    .await;
    assert_eq!(missing.status, StatusCode::UNAUTHORIZED);
    assert_eq!(missing.body["error"]["code"], "UNAUTHORIZED");

    let wrong_token = "f".repeat(64);
    let wrong = trigger(&app, &wrong_token, None, json!({ "title": "错误凭据" })).await;
    assert_eq!(wrong.status, StatusCode::UNAUTHORIZED);
    let wrong_body = wrong.body.to_string();
    // 错误响应既不能回显提交值，也不能包含真实 token。
    assert!(!wrong_body.contains(&wrong_token));
    assert!(!wrong_body.contains(&token));

    // 主令牌不能代替 webhook 凭据。
    let host_token = request(
        &app,
        Method::POST,
        "/api/webhooks/trigger",
        &[("x-moon-webhook-token", TOKEN)],
        true,
        Some(json!({ "title": "主令牌" })),
    )
    .await;
    assert_eq!(host_token.status, StatusCode::UNAUTHORIZED);

    let method_not_allowed = request(
        &app,
        Method::GET,
        "/api/webhooks/trigger",
        &[("x-moon-webhook-token", &token)],
        false,
        None,
    )
    .await;
    assert_eq!(method_not_allowed.status, StatusCode::METHOD_NOT_ALLOWED);
}

#[tokio::test]
async fn duplicate_delivery_returns_same_task() {
    let app = setup().await;
    let (_, room_id) = seed(&app).await;
    let (_, token) = create_webhook(&app, room_id, "幂等").await;

    let first = trigger(&app, &token, Some("same-delivery"), json!({ "title": "首次投递" })).await;
    assert_eq!(first.status, StatusCode::ACCEPTED);
    let task_id = first.body["task"]["id"].as_i64().unwrap();
    // 一次合法编排可能产生多轮运行；先等它彻底静止，再比较重复投递前后。
    let baseline = wait_for_quiet_runs(&app, room_id).await;
    assert!(!baseline.is_empty());
    assert!(baseline.iter().all(|run| run["taskId"] == task_id));

    let second = trigger(&app, &token, Some("same-delivery"), json!({ "title": "重复投递" })).await;
    assert_eq!(second.status, StatusCode::OK);
    assert_eq!(second.body["duplicate"], true);
    assert_eq!(second.body["task"]["id"], task_id);

    let tasks = list_tasks(&app, room_id).await;
    assert_eq!(tasks.as_array().unwrap().len(), 1);
    // 重复投递不得再启动一次编排。
    let after = wait_for_quiet_runs(&app, room_id).await;
    assert_eq!(
        after.len(),
        baseline.len(),
        "重复投递不应新增编排运行：{after:?}"
    );
}

#[tokio::test]
async fn trigger_without_delivery_creates_new_tasks() {
    let app = setup().await;
    let (_, room_id) = seed(&app).await;
    let (_, token) = create_webhook(&app, room_id, "无幂等键").await;

    let first = trigger(&app, &token, None, json!({ "title": "第一次" })).await;
    let second = trigger(&app, &token, None, json!({ "title": "第二次" })).await;
    assert_eq!(first.status, StatusCode::ACCEPTED);
    assert_eq!(second.status, StatusCode::ACCEPTED);
    assert_ne!(first.body["task"]["id"], second.body["task"]["id"]);
    assert_eq!(list_tasks(&app, room_id).await.as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn trigger_is_rate_limited_per_webhook() {
    let app = setup().await;
    let (_, room_id) = seed(&app).await;
    let (_, token) = create_webhook(&app, room_id, "限速").await;

    for index in 0..30 {
        let response = trigger(&app, &token, None, json!({ "title": format!("第 {index} 次") })).await;
        assert_eq!(response.status, StatusCode::ACCEPTED, "{:?}", response.body);
    }
    let limited = trigger(&app, &token, None, json!({ "title": "超限" })).await;
    assert_eq!(limited.status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(limited.body["error"]["code"], "TOO_MANY_REQUESTS");
}

#[tokio::test]
async fn room_without_moderator_is_rejected_without_task() {
    let app = setup().await;
    let (_, room_id) = seed(&app).await;
    let (_, token) = create_webhook(&app, room_id, "无主持人").await;

    sqlx::query("UPDATE rooms SET moderator_agent_id = NULL WHERE id = ?")
        .bind(room_id)
        .execute(app.state.db.pool())
        .await
        .unwrap();

    let response = trigger(&app, &token, Some("no-moderator"), json!({ "title": "不应创建" })).await;
    assert_eq!(response.status, StatusCode::CONFLICT);
    assert_eq!(response.body["error"]["code"], "CONSTRAINT_VIOLATION");
    assert!(list_tasks(&app, room_id).await.as_array().unwrap().is_empty());
    // 预检在投递占位之前完成，失败不会留下幂等键占位。
    let deliveries: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM webhook_deliveries WHERE delivery_id = 'no-moderator'",
    )
    .fetch_one(app.state.db.pool())
    .await
    .unwrap();
    assert_eq!(deliveries, 0);
}

#[tokio::test]
async fn failed_creation_releases_delivery() {
    let app = setup().await;
    let (_, room_id) = seed(&app).await;
    let (_, token) = create_webhook(&app, room_id, "失败重试").await;

    // 占位后创建失败（缺少 title）必须释放 delivery，允许同一键重试。
    let invalid = trigger(
        &app,
        &token,
        Some("bad-payload"),
        json!({ "description": "缺 title" }),
    )
    .await;
    assert_eq!(invalid.status, StatusCode::BAD_REQUEST);
    let deliveries: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM webhook_deliveries WHERE delivery_id = 'bad-payload'",
    )
    .fetch_one(app.state.db.pool())
    .await
    .unwrap();
    assert_eq!(deliveries, 0);

    let retried = trigger(&app, &token, Some("bad-payload"), json!({ "title": "补齐后重试" })).await;
    assert_eq!(retried.status, StatusCode::ACCEPTED, "{:?}", retried.body);
    assert_eq!(retried.body["duplicate"], false);
}

#[tokio::test]
async fn moderator_must_be_room_member() {
    let app = setup().await;
    let (_, room_id) = seed(&app).await;
    let (_, token) = create_webhook(&app, room_id, "主持人非成员").await;
    let outsider_response = host(
        &app,
        Method::POST,
        "/api/agents",
        Some(json!({
            "name": "房间外智能体",
            "persona": "不在房间成员里",
            "harness": "fake",
        })),
    )
    .await;
    assert_eq!(
        outsider_response.status,
        StatusCode::CREATED,
        "{:?}",
        outsider_response.body
    );
    let outsider = outsider_response.body["id"].as_i64().unwrap();

    sqlx::query("UPDATE rooms SET moderator_agent_id = ? WHERE id = ?")
        .bind(outsider)
        .bind(room_id)
        .execute(app.state.db.pool())
        .await
        .unwrap();

    let response = trigger(
        &app,
        &token,
        Some("not-member"),
        json!({ "title": "不应创建" }),
    )
    .await;
    assert_eq!(response.status, StatusCode::CONFLICT);
    assert!(list_tasks(&app, room_id).await.as_array().unwrap().is_empty());
    let deliveries: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM webhook_deliveries WHERE delivery_id = 'not-member'",
    )
    .fetch_one(app.state.db.pool())
    .await
    .unwrap();
    assert_eq!(deliveries, 0);
}

#[tokio::test]
async fn delivery_claim_recovers_after_crash() {
    let app = setup().await;
    let (_, room_id) = seed(&app).await;
    let (webhook_id, token) = create_webhook(&app, room_id, "崩溃回收").await;

    // 未过期的占位表示另一次投递正在处理：返回 409，不建任务。
    sqlx::query(
        "INSERT INTO webhook_deliveries (webhook_id, delivery_id, created_at) VALUES (?, ?, ?)",
    )
    .bind(webhook_id)
    .bind("fresh")
    .bind(now_ms())
    .execute(app.state.db.pool())
    .await
    .unwrap();
    let in_flight = trigger(&app, &token, Some("fresh"), json!({ "title": "处理中" })).await;
    assert_eq!(in_flight.status, StatusCode::CONFLICT);
    assert!(list_tasks(&app, room_id).await.as_array().unwrap().is_empty());

    // 超过 120s 仍未写回 task_id 的占位视为进程崩溃残留，允许重新占位。
    sqlx::query(
        "INSERT INTO webhook_deliveries (webhook_id, delivery_id, created_at) VALUES (?, ?, ?)",
    )
    .bind(webhook_id)
    .bind("stale")
    .bind(now_ms() - 180_000)
    .execute(app.state.db.pool())
    .await
    .unwrap();
    let recovered = trigger(&app, &token, Some("stale"), json!({ "title": "崩溃后重试" })).await;
    assert_eq!(recovered.status, StatusCode::ACCEPTED, "{:?}", recovered.body);
    let task_id = recovered.body["task"]["id"].as_i64().unwrap();
    let delivered: Option<i64> = sqlx::query_scalar(
        "SELECT task_id FROM webhook_deliveries WHERE webhook_id = ? AND delivery_id = 'stale'",
    )
    .bind(webhook_id)
    .fetch_one(app.state.db.pool())
    .await
    .unwrap();
    assert_eq!(delivered, Some(task_id));
}

#[tokio::test]
async fn deleting_room_cascades_webhooks() {
    let app = setup().await;
    let (_, room_id) = seed(&app).await;
    let (_, token) = create_webhook(&app, room_id, "随房间删除").await;

    let removed = host(&app, Method::DELETE, &format!("/api/rooms/{room_id}"), None).await;
    assert_eq!(removed.status, StatusCode::NO_CONTENT);
    let after_delete = trigger(&app, &token, None, json!({ "title": "已失效" })).await;
    assert_eq!(after_delete.status, StatusCode::UNAUTHORIZED);
}
