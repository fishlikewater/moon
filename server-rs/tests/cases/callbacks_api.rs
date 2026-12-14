//! 终态回调测试：签名投递、重试退避、上限失败、触发器关联与记录查询。

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use axum::body::Body;
use axum::http::{header, Method, Request, StatusCode};
use http_body_util::BodyExt;
use moon_server::domain::now_ms;
use moon_server::services::callbacks::{sign_hex, CallbackFuture, CallbackSender};
use serde_json::{json, Value};
use tower::ServiceExt;

use crate::common::{create_agent, create_room, get, patch, post, setup, ApiResponse, TestApp};

#[derive(Debug, Clone)]
struct SentCallback {
    url: String,
    signature: String,
    body: Value,
    raw: Vec<u8>,
}

struct FakeSender {
    results: Mutex<VecDeque<Result<u16, String>>>,
    sent: Mutex<Vec<SentCallback>>,
}

impl FakeSender {
    fn new(results: Vec<Result<u16, String>>) -> Self {
        Self {
            results: Mutex::new(results.into()),
            sent: Mutex::new(Vec::new()),
        }
    }

    fn sent(&self) -> Vec<SentCallback> {
        self.sent.lock().unwrap().clone()
    }
}

impl CallbackSender for FakeSender {
    fn send<'a>(&'a self, url: &'a str, signature: &'a str, body: &'a [u8]) -> CallbackFuture<'a> {
        Box::pin(async move {
            let parsed = serde_json::from_slice(body).unwrap_or(Value::Null);
            self.sent.lock().unwrap().push(SentCallback {
                url: url.to_string(),
                signature: signature.to_string(),
                body: parsed,
                raw: body.to_vec(),
            });
            self.results
                .lock()
                .unwrap()
                .pop_front()
                .unwrap_or_else(|| Err("模拟发送失败".to_string()))
        })
    }
}

fn install_sender(app: &TestApp, sender: Arc<FakeSender>) {
    app.state
        .callback_service
        .set_sender(sender as Arc<dyn CallbackSender>);
}

async fn request_with_headers(
    app: &TestApp,
    method: Method,
    uri: &str,
    headers: &[(&str, &str)],
    body: Option<Value>,
) -> ApiResponse {
    let payload = match body {
        Some(value) => Body::from(serde_json::to_vec(&value).unwrap()),
        None => Body::empty(),
    };
    let mut builder = Request::builder().method(method).uri(uri);
    for (name, value) in headers {
        builder = builder.header(*name, *value);
    }
    let response = app
        .router
        .clone()
        .oneshot(
            builder
                .header(header::CONTENT_TYPE, "application/json")
                .body(payload)
                .unwrap(),
        )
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

async fn trigger_webhook(app: &TestApp, token: &str, title: &str) -> Value {
    let response = request_with_headers(
        app,
        Method::POST,
        "/api/webhooks/trigger",
        &[("x-moon-webhook-token", token)],
        Some(json!({ "title": title })),
    )
    .await;
    assert_eq!(response.status, StatusCode::ACCEPTED, "{:?}", response.body);
    response.body
}

async fn set_task_status(app: &TestApp, task_id: i64, status: &str) -> Value {
    let response = patch(
        app,
        &format!("/api/tasks/{task_id}/status"),
        json!({ "status": status }),
    )
    .await;
    assert_eq!(response.status, StatusCode::OK, "{:?}", response.body);
    response.body
}

#[tokio::test]
async fn webhook_task_terminal_delivers_signed_callback() {
    let app = setup().await;
    let agent = create_agent(&app, "回调成员").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let room = create_room(&app, "回调房间", &[agent_id]).await;
    let room_id = room["id"].as_i64().unwrap();

    let created = post(
        &app,
        &format!("/api/rooms/{room_id}/webhooks"),
        json!({
            "name": "CI",
            "callbackUrl": "http://127.0.0.1:9/hook"
        }),
    )
    .await;
    assert_eq!(created.status, StatusCode::CREATED, "{:?}", created.body);
    let token = created.body["token"].as_str().unwrap().to_string();
    let secret = created.body["callbackSecret"].as_str().unwrap().to_string();
    assert_eq!(secret.len(), 64);
    assert_eq!(
        created.body["webhook"]["callbackUrl"],
        "http://127.0.0.1:9/hook"
    );

    let listed = get(&app, &format!("/api/rooms/{room_id}/webhooks")).await;
    let listed_text = serde_json::to_string(&listed.body).unwrap();
    assert!(!listed_text.contains(&secret), "列表不得回显回调密钥");
    assert_eq!(listed.body[0]["callbackUrl"], "http://127.0.0.1:9/hook");

    let triggered = trigger_webhook(&app, &token, "部署任务").await;
    let task_id = triggered["task"]["id"].as_i64().unwrap();
    set_task_status(&app, task_id, "review").await;
    set_task_status(&app, task_id, "done").await;

    let sender = Arc::new(FakeSender::new(vec![Ok(200)]));
    install_sender(&app, sender.clone());
    let sent = app.state.callback_service.tick(now_ms()).await.unwrap();
    assert_eq!(sent, 1);
    let callbacks = sender.sent();
    assert_eq!(callbacks.len(), 1);
    let sent_callback = &callbacks[0];
    assert_eq!(sent_callback.url, "http://127.0.0.1:9/hook");
    assert_eq!(sent_callback.body["event"], "task.done");
    assert_eq!(sent_callback.body["target"]["kind"], "task");
    assert_eq!(sent_callback.body["target"]["id"], task_id);
    assert_eq!(sent_callback.body["target"]["status"], "done");
    assert_eq!(
        sent_callback.signature,
        sign_hex(&secret, &sent_callback.raw)
    );

    let deliveries = get(&app, &format!("/api/rooms/{room_id}/callbacks")).await;
    assert_eq!(deliveries.status, StatusCode::OK);
    let delivery = &deliveries.body.as_array().unwrap()[0];
    assert_eq!(delivery["status"], "sent");
    assert_eq!(delivery["attempts"], 1);
    assert!(delivery.get("secret").is_none());

    // 无回调配置的任务终态不产生投递。
    let manual = post(
        &app,
        &format!("/api/rooms/{room_id}/tasks"),
        json!({ "title": "手工任务" }),
    )
    .await;
    let manual_id = manual.body["id"].as_i64().unwrap();
    set_task_status(&app, manual_id, "in_progress").await;
    set_task_status(&app, manual_id, "cancelled").await;
    assert_eq!(app.state.callback_service.tick(now_ms()).await.unwrap(), 0);
    let deliveries = get(&app, &format!("/api/rooms/{room_id}/callbacks")).await;
    assert_eq!(deliveries.body.as_array().unwrap().len(), 1);
}

async fn reset_next_at(app: &TestApp, delivery_id: i64) {
    sqlx::query("UPDATE callback_deliveries SET next_at = 0 WHERE id = ?")
        .bind(delivery_id)
        .execute(app.state.db.pool())
        .await
        .unwrap();
}

async fn delivery_row(app: &TestApp, room_id: i64) -> Value {
    let deliveries = get(app, &format!("/api/rooms/{room_id}/callbacks")).await;
    deliveries.body.as_array().unwrap()[0].clone()
}

#[tokio::test]
async fn callback_retries_with_backoff_and_fails_at_limit() {
    let app = setup().await;
    let agent = create_agent(&app, "重试成员").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let room = create_room(&app, "重试房间", &[agent_id]).await;
    let room_id = room["id"].as_i64().unwrap();
    let created = post(
        &app,
        &format!("/api/rooms/{room_id}/webhooks"),
        json!({ "name": "CI", "callbackUrl": "https://example.test/hook" }),
    )
    .await;
    let token = created.body["token"].as_str().unwrap().to_string();
    let triggered = trigger_webhook(&app, &token, "重试任务").await;
    let task_id = triggered["task"]["id"].as_i64().unwrap();
    set_task_status(&app, task_id, "cancelled").await;

    // 前两次失败后成功：attempts 累计，中间通过重置 next_at 跳过错峰。
    let sender = Arc::new(FakeSender::new(vec![
        Ok(500),
        Ok(500),
        Ok(200),
    ]));
    install_sender(&app, sender.clone());

    assert_eq!(app.state.callback_service.tick(now_ms()).await.unwrap(), 0);
    let row = delivery_row(&app, room_id).await;
    let delivery_id = row["id"].as_i64().unwrap();
    assert_eq!(row["status"], "pending");
    assert_eq!(row["attempts"], 1);
    assert!(row["lastError"].as_str().unwrap().contains("500"));

    reset_next_at(&app, delivery_id).await;
    app.state.callback_service.tick(now_ms()).await.unwrap();
    let row = delivery_row(&app, room_id).await;
    assert_eq!(row["attempts"], 2);

    reset_next_at(&app, delivery_id).await;
    assert_eq!(app.state.callback_service.tick(now_ms()).await.unwrap(), 1);
    let row = delivery_row(&app, room_id).await;
    assert_eq!(row["status"], "sent");
    assert_eq!(row["attempts"], 3);

    // 持续失败到上限：第 6 次后 failed。
    let created = post(
        &app,
        &format!("/api/rooms/{room_id}/webhooks"),
        json!({ "name": "CI-2", "callbackUrl": "https://example.test/fail" }),
    )
    .await;
    let token = created.body["token"].as_str().unwrap().to_string();
    let triggered = trigger_webhook(&app, &token, "必败任务").await;
    let task_id = triggered["task"]["id"].as_i64().unwrap();
    set_task_status(&app, task_id, "cancelled").await;

    let deliveries = get(&app, &format!("/api/rooms/{room_id}/callbacks")).await;
    let failing_id = deliveries
        .body
        .as_array()
        .unwrap()
        .iter()
        .find(|delivery| delivery["status"] == "pending")
        .unwrap()["id"]
        .as_i64()
        .unwrap();
    for _ in 0..6 {
        reset_next_at(&app, failing_id).await;
        app.state.callback_service.tick(now_ms()).await.unwrap();
    }
    let deliveries = get(&app, &format!("/api/rooms/{room_id}/callbacks")).await;
    let failing = deliveries
        .body
        .as_array()
        .unwrap()
        .iter()
        .find(|delivery| delivery["id"] == failing_id)
        .unwrap();
    assert_eq!(failing["status"], "failed");
    assert_eq!(failing["attempts"], 6);
}

#[tokio::test]
async fn workflow_trigger_terminal_delivers_callback() {
    let app = setup().await;
    let agent = create_agent(&app, "工作流回调成员").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let room = create_room(&app, "工作流回调房间", &[agent_id]).await;
    let room_id = room["id"].as_i64().unwrap();
    let scripts = app.dir.path().join("workflows");
    std::fs::create_dir_all(&scripts).unwrap();
    std::fs::write(
        scripts.join("notify.js"),
        r#"workflow("notify", { version: 1 }, function (payload) { return payload; });"#,
    )
    .unwrap();

    let created = post(
        &app,
        &format!("/api/rooms/{room_id}/workflow-triggers"),
        json!({
            "name": "CI",
            "workflowName": "notify",
            "callbackUrl": "https://example.test/workflow"
        }),
    )
    .await;
    assert_eq!(created.status, StatusCode::CREATED, "{:?}", created.body);
    let trigger_id = created.body["trigger"]["id"].as_i64().unwrap();
    let token = created.body["token"].as_str().unwrap().to_string();
    let secret = created.body["callbackSecret"].as_str().unwrap().to_string();
    assert_eq!(created.body["trigger"]["callbackUrl"], "https://example.test/workflow");

    let triggered = request_with_headers(
        &app,
        Method::POST,
        "/api/workflows/trigger",
        &[("x-moon-trigger-token", &token)],
        Some(json!({ "n": 1 })),
    )
    .await;
    assert_eq!(triggered.status, StatusCode::ACCEPTED, "{:?}", triggered.body);
    let run_id = triggered.body["run"]["id"].as_i64().unwrap();
    assert_eq!(triggered.body["run"]["triggerId"], trigger_id);

    let mut status = String::new();
    for _ in 0..100 {
        let run = get(&app, &format!("/api/workflows/runs/{run_id}")).await;
        status = run.body["run"]["status"].as_str().unwrap_or("").to_string();
        if status == "completed" || status == "failed" {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert_eq!(status, "completed");

    // 终态状态与回调入队不在同一事务：等投递行出现后再驱动投递。
    let mut queued = 0_i64;
    for _ in 0..100 {
        queued = sqlx::query_scalar::<_, i64>(
            "SELECT COUNT(*) FROM callback_deliveries
             WHERE target_kind = 'workflow_run' AND target_id = ?",
        )
        .bind(run_id)
        .fetch_one(app.state.db.pool())
        .await
        .unwrap();
        if queued > 0 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert_eq!(queued, 1, "工作流终态必须入队回调");

    let sender = Arc::new(FakeSender::new(vec![Ok(204)]));
    install_sender(&app, sender.clone());
    assert_eq!(app.state.callback_service.tick(now_ms()).await.unwrap(), 1);
    let callbacks = sender.sent();
    let sent_callback = &callbacks[0];
    assert_eq!(sent_callback.url, "https://example.test/workflow");
    assert_eq!(sent_callback.body["event"], "workflow.completed");
    assert_eq!(sent_callback.body["target"]["kind"], "workflow_run");
    assert_eq!(sent_callback.body["target"]["id"], run_id);
    assert_eq!(
        sent_callback.signature,
        sign_hex(&secret, &sent_callback.raw)
    );
}
