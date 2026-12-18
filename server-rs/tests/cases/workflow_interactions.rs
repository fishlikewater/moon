//! 工作流 ask/wait 等待原语与触发器的端到端测试。

use std::sync::atomic::{AtomicUsize, Ordering};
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
use tower::ServiceExt;

const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

struct AdapterState {
    calls: AtomicUsize,
}

struct ScriptedAdapter {
    state: Arc<AdapterState>,
}

impl HarnessAdapter for ScriptedAdapter {
    fn kind(&self) -> HarnessKind {
        HarnessKind::Fake
    }

    fn run(&self, _input: RunInput) -> EventStream {
        let state = self.state.clone();
        Box::pin(futures_util::stream::once(async move {
            state.calls.fetch_add(1, Ordering::SeqCst);
            Ok(RunEvent::Final("工作流输出".to_string()))
        }))
    }
}

fn factory(state: Arc<AdapterState>) -> AdapterFactory {
    Arc::new(move |_agent: &Agent| {
        Ok(Arc::new(ScriptedAdapter {
            state: state.clone(),
        }) as Arc<dyn HarnessAdapter>)
    })
}

struct TestApp {
    router: axum::Router,
    state: AppState,
    dir: tempfile::TempDir,
}

async fn setup() -> TestApp {
    let dir = tempfile::tempdir().unwrap();
    let adapter = Arc::new(AdapterState {
        calls: AtomicUsize::new(0),
    });
    let state = open_state(&dir, adapter).await;
    let router = build_app(state.clone());
    TestApp { router, state, dir }
}

async fn open_state(dir: &tempfile::TempDir, adapter: Arc<AdapterState>) -> AppState {
    let db = Db::open(dir.path().join("moon.db")).await.unwrap();
    AppState::new_with_options(
        db,
        dir.path().join("sessions"),
        AppStateOptions {
            adapter_factory: Some(factory(adapter)),
            hub: None,
            access_guard: Some(AccessGuard::new(TOKEN)),
            remote_server: None,
        },
    )
    .await
    .unwrap()
}

struct ApiResponse {
    status: StatusCode,
    body: Value,
}

async fn request(
    app: &TestApp,
    method: Method,
    uri: &str,
    authenticated: bool,
    headers: &[(&str, &str)],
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
    if authenticated {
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
    request(app, method, uri, true, &[], body).await
}

fn write_script(app: &TestApp, file: &str, source: &str) {
    let dir = app.dir.path().join("workflows");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join(file), source).unwrap();
}

async fn create_room(app: &TestApp) -> i64 {
    let agent = host(
        app,
        Method::POST,
        "/api/agents",
        Some(json!({
            "name": "工作流智能体",
            "persona": "执行工作流",
            "harness": "fake",
        })),
    )
    .await;
    assert_eq!(agent.status, StatusCode::CREATED, "{:?}", agent.body);
    let agent_id = agent.body["id"].as_i64().unwrap();
    let room = host(
        app,
        Method::POST,
        "/api/rooms",
        Some(json!({
            "name": "工作流房间",
            "workspaceDir": app.dir.path().to_string_lossy(),
            "memberIds": [agent_id],
            "permissionMode": "auto",
        })),
    )
    .await;
    assert_eq!(room.status, StatusCode::CREATED, "{:?}", room.body);
    room.body["id"].as_i64().unwrap()
}

async fn start_run(app: &TestApp, name: &str, room_id: i64) -> ApiResponse {
    host(
        app,
        Method::POST,
        &format!("/api/workflows/{name}/runs"),
        Some(json!({ "roomId": room_id })),
    )
    .await
}

async fn get_run(app: &TestApp, id: i64) -> ApiResponse {
    host(app, Method::GET, &format!("/api/workflows/runs/{id}"), None).await
}

async fn wait_status(app: &TestApp, id: i64, expected: &[&str]) -> Value {
    let mut last = Value::Null;
    for _ in 0..250 {
        let response = get_run(app, id).await;
        assert_eq!(response.status, StatusCode::OK, "{:?}", response.body);
        let status = response.body["run"]["status"].as_str().unwrap_or_default();
        if expected.contains(&status) {
            return response.body;
        }
        last = response.body;
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("运行 {id} 未进入状态 {expected:?}: {last}");
}

fn step<'a>(detail: &'a Value, name: &str) -> &'a Value {
    detail["steps"]
        .as_array()
        .unwrap()
        .iter()
        .find(|step| step["name"] == name)
        .unwrap_or_else(|| panic!("缺少步骤 {name}: {detail:?}"))
}

#[tokio::test]
async fn migrations_reach_trigger_schema() {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(dir.path().join("moon.db")).await.unwrap();
    assert_eq!(
        db.user_version().await.unwrap(),
        moon_server::db::migrations::LATEST_VERSION
    );
    let tables: Vec<String> = sqlx::query_scalar(
        "SELECT name FROM sqlite_master
          WHERE type = 'table' AND name IN ('workflow_triggers', 'workflow_trigger_deliveries')
          ORDER BY name",
    )
    .fetch_all(db.pool())
    .await
    .unwrap();
    assert_eq!(
        tables,
        vec!["workflow_trigger_deliveries", "workflow_triggers"]
    );
}

#[tokio::test]
async fn changed_script_does_not_consume_waiting_input() {
    let app = setup().await;
    let room_id = create_room(&app).await;
    for (action, expression, rejected, accepted) in [
        ("answer", r#"ask("gate", { question: "继续？" })"#,
         json!({"step":"gate", "answer":"old"}), json!({"step":"gate", "answer":"new"})),
        ("signal", r#"wait("gate")"#,
         json!({"name":"gate", "payload":"old"}), json!({"name":"gate", "payload":"new"})),
    ] {
        let source = format!(r#"workflow("input", {{version:1}}, function() {{ return {expression}; }});"#);
        write_script(&app, "input.js", &source);
        let started = start_run(&app, "input", room_id).await;
        let id = started.body["id"].as_i64().unwrap();
        let waiting = wait_status(&app, id, &["paused"]).await;
        let uri = format!("/api/workflows/runs/{id}/{action}");
        write_script(&app, "input.js", &source.replace("version:1", "version:2"));
        let conflict = host(&app, Method::POST, &uri, Some(rejected)).await;
        assert_eq!(conflict.status, StatusCode::CONFLICT);
        let paused = get_run(&app, id).await;
        assert_eq!(step(&paused.body, "gate"), step(&waiting, "gate"));
        write_script(&app, "input.js", &source);
        let (first, second) = tokio::join!(
            host(&app, Method::POST, &uri, Some(accepted.clone())),
            host(&app, Method::POST, &uri, Some(accepted)),
        );
        let statuses = [first.status, second.status];
        assert!(statuses.contains(&StatusCode::ACCEPTED) && statuses.contains(&StatusCode::CONFLICT));
        let completed = wait_status(&app, id, &["completed"]).await;
        assert_eq!(completed["run"]["result"], "new");
    }
}

#[tokio::test]
async fn ask_pauses_until_answer_then_continues() {
    let app = setup().await;
    let room_id = create_room(&app).await;
    write_script(
        &app,
        "ask.js",
        r#"workflow("askflow", { version: 1 }, function () {
  const answer = ask("confirm", { question: "继续吗？", options: ["是", "否"] });
  step("after", function () { return "continued"; });
  return { answer: answer };
});"#,
    );

    let started = start_run(&app, "askflow", room_id).await;
    assert_eq!(started.status, StatusCode::CREATED, "{:?}", started.body);
    let run_id = started.body["id"].as_i64().unwrap();
    let paused = wait_status(&app, run_id, &["paused"]).await;
    assert_eq!(paused["run"]["error"], "等待：继续吗？");
    let ask = step(&paused, "confirm");
    assert_eq!(ask["kind"], "ask");
    assert_eq!(ask["status"], "waiting");
    assert_eq!(ask["input"]["question"], "继续吗？");
    assert_eq!(ask["input"]["options"][0], "是");

    // 等待中的运行不能跳过回答直接 resume。
    let resumed = host(
        &app,
        Method::POST,
        &format!("/api/workflows/runs/{run_id}/resume"),
        None,
    )
    .await;
    assert_eq!(resumed.status, StatusCode::CONFLICT, "{:?}", resumed.body);

    // 步骤不存在 404；类型不匹配在 wait 测试里覆盖。
    let missing = host(
        &app,
        Method::POST,
        &format!("/api/workflows/runs/{run_id}/answer"),
        Some(json!({ "step": "nope", "answer": "是" })),
    )
    .await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND, "{:?}", missing.body);

    let answered = host(
        &app,
        Method::POST,
        &format!("/api/workflows/runs/{run_id}/answer"),
        Some(json!({ "step": "confirm", "answer": "是" })),
    )
    .await;
    assert_eq!(answered.status, StatusCode::ACCEPTED, "{:?}", answered.body);
    let completed = wait_status(&app, run_id, &["completed"]).await;
    assert_eq!(completed["run"]["result"]["answer"], "是");
    assert_eq!(step(&completed, "confirm")["status"], "done");
    assert_eq!(step(&completed, "after")["status"], "done");

    let repeated = host(
        &app,
        Method::POST,
        &format!("/api/workflows/runs/{run_id}/answer"),
        Some(json!({ "step": "confirm", "answer": "否" })),
    )
    .await;
    assert_eq!(repeated.status, StatusCode::CONFLICT, "{:?}", repeated.body);
}

#[tokio::test]
async fn wait_resumes_on_matching_signal() {
    let app = setup().await;
    let room_id = create_room(&app).await;
    write_script(
        &app,
        "wait.js",
        r#"workflow("waitflow", { version: 1 }, function () {
  const payload = wait("go");
  return { payload: payload };
});"#,
    );

    let started = start_run(&app, "waitflow", room_id).await;
    let run_id = started.body["id"].as_i64().unwrap();
    let paused = wait_status(&app, run_id, &["paused"]).await;
    assert_eq!(paused["run"]["error"], "等待：等待信号：go");
    assert_eq!(step(&paused, "go")["kind"], "wait");
    assert_eq!(step(&paused, "go")["status"], "waiting");

    let wrong = host(
        &app,
        Method::POST,
        &format!("/api/workflows/runs/{run_id}/signal"),
        Some(json!({ "name": "other" })),
    )
    .await;
    assert_eq!(wrong.status, StatusCode::NOT_FOUND, "{:?}", wrong.body);

    // 把 wait 步骤当 ask 来回答是类型不匹配。
    let wrong_kind = host(
        &app,
        Method::POST,
        &format!("/api/workflows/runs/{run_id}/answer"),
        Some(json!({ "step": "go", "answer": "是" })),
    )
    .await;
    assert_eq!(
        wrong_kind.status,
        StatusCode::BAD_REQUEST,
        "{:?}",
        wrong_kind.body
    );

    let signalled = host(
        &app,
        Method::POST,
        &format!("/api/workflows/runs/{run_id}/signal"),
        Some(json!({ "name": "go", "payload": { "ready": true } })),
    )
    .await;
    assert_eq!(signalled.status, StatusCode::ACCEPTED, "{:?}", signalled.body);
    let completed = wait_status(&app, run_id, &["completed"]).await;
    assert_eq!(completed["run"]["result"]["payload"]["ready"], true);

    let repeated = host(
        &app,
        Method::POST,
        &format!("/api/workflows/runs/{run_id}/signal"),
        Some(json!({ "name": "go" })),
    )
    .await;
    assert_eq!(repeated.status, StatusCode::CONFLICT, "{:?}", repeated.body);
}

#[tokio::test]
async fn cancel_and_restart_keep_waiting_consistent() {
    let app = setup().await;
    let room_id = create_room(&app).await;
    write_script(
        &app,
        "wait-cancel.js",
        r#"workflow("waitcancel", { version: 1 }, function () {
  wait("never");
  return 1;
});"#,
    );
    let started = start_run(&app, "waitcancel", room_id).await;
    let run_id = started.body["id"].as_i64().unwrap();
    wait_status(&app, run_id, &["paused"]).await;

    let cancelled = host(
        &app,
        Method::POST,
        &format!("/api/workflows/runs/{run_id}/cancel"),
        None,
    )
    .await;
    assert_eq!(cancelled.status, StatusCode::ACCEPTED, "{:?}", cancelled.body);
    let detail = wait_status(&app, run_id, &["cancelled"]).await;
    assert_eq!(step(&detail, "never")["status"], "failed");
    assert_eq!(step(&detail, "never")["error"], "运行已取消");

    // 另起一个等待中的运行，模拟重启后仍保持 waiting/paused。
    let started = start_run(&app, "waitcancel", room_id).await;
    let second_id = started.body["id"].as_i64().unwrap();
    wait_status(&app, second_id, &["paused"]).await;
    let restarted = open_state(&app.dir, Arc::new(AdapterState {
        calls: AtomicUsize::new(0),
    }))
    .await;
    let router = build_app(restarted);
    let response = router
        .oneshot(
            Request::builder()
                .uri(format!("/api/workflows/runs/{second_id}"))
                .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let body: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(body["run"]["status"], "paused");
    assert_eq!(body["steps"][0]["status"], "waiting");
}

#[tokio::test]
async fn trigger_lifecycle_idempotency_and_fixed_version() {
    let app = setup().await;
    let room_id = create_room(&app).await;
    write_script(
        &app,
        "triggered.js",
        r#"workflow("triggered", { version: 1 }, function (payload) {
  return { payload: payload };
});"#,
    );

    let created = host(
        &app,
        Method::POST,
        &format!("/api/rooms/{room_id}/workflow-triggers"),
        Some(json!({ "name": "CI", "workflowName": "triggered" })),
    )
    .await;
    assert_eq!(created.status, StatusCode::CREATED, "{:?}", created.body);
    let token = created.body["token"].as_str().unwrap().to_string();
    assert_eq!(created.body["trigger"]["version"], 1);
    let trigger_id = created.body["trigger"]["id"].as_i64().unwrap();

    let listed = host(
        &app,
        Method::GET,
        &format!("/api/rooms/{room_id}/workflow-triggers"),
        None,
    )
    .await;
    assert_eq!(listed.status, StatusCode::OK);
    assert!(listed.body.as_array().unwrap()[0].get("token").is_none());
    assert!(listed.body.as_array().unwrap()[0].get("tokenHash").is_none());

    // 新增 v2 文件但保留 v1：脚本升级后既有触发器仍固定 v1。
    write_script(
        &app,
        "triggered-v2.js",
        r#"workflow("triggered", { version: 2 }, function (payload) {
  return { payload: payload, version: 2 };
});"#,
    );

    let first = request(
        &app,
        Method::POST,
        "/api/workflows/trigger",
        false,
        &[
            ("x-moon-trigger-token", &token),
            ("x-moon-delivery", "delivery-1"),
        ],
        Some(json!({ "payload": { "n": 1 } })),
    )
    .await;
    assert_eq!(first.status, StatusCode::ACCEPTED, "{:?}", first.body);
    assert_eq!(first.body["run"]["version"], 1);
    let run_id = first.body["run"]["id"].as_i64().unwrap();

    let duplicate = request(
        &app,
        Method::POST,
        "/api/workflows/trigger",
        false,
        &[
            ("x-moon-trigger-token", &token),
            ("x-moon-delivery", "delivery-1"),
        ],
        Some(json!({ "payload": { "n": 2 } })),
    )
    .await;
    assert_eq!(duplicate.status, StatusCode::OK, "{:?}", duplicate.body);
    assert_eq!(duplicate.body["duplicate"], true);
    assert_eq!(duplicate.body["run"]["id"], run_id);

    let bad_token = request(
        &app,
        Method::POST,
        "/api/workflows/trigger",
        false,
        &[("x-moon-trigger-token", "bad")],
        None,
    )
    .await;
    assert_eq!(bad_token.status, StatusCode::UNAUTHORIZED);

    let removed = host(
        &app,
        Method::DELETE,
        &format!("/api/workflow-triggers/{trigger_id}"),
        None,
    )
    .await;
    assert_eq!(removed.status, StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn trigger_rate_limit_and_room_cascade() {
    let app = setup().await;
    let room_id = create_room(&app).await;
    write_script(
        &app,
        "limited.js",
        r#"workflow("limited", { version: 1 }, function () { return 1; });"#,
    );
    let created = host(
        &app,
        Method::POST,
        &format!("/api/rooms/{room_id}/workflow-triggers"),
        Some(json!({ "name": "限速", "workflowName": "limited" })),
    )
    .await;
    let token = created.body["token"].as_str().unwrap().to_string();
    let trigger_id = created.body["trigger"]["id"].as_i64().unwrap();

    for _ in 0..30 {
        let response = request(
            &app,
            Method::POST,
            "/api/workflows/trigger",
            false,
            &[("x-moon-trigger-token", &token)],
            None,
        )
        .await;
        assert_eq!(response.status, StatusCode::ACCEPTED, "{:?}", response.body);
    }
    let limited = request(
        &app,
        Method::POST,
        "/api/workflows/trigger",
        false,
        &[("x-moon-trigger-token", &token)],
        None,
    )
    .await;
    assert_eq!(limited.status, StatusCode::TOO_MANY_REQUESTS, "{:?}", limited.body);

    // 先放一条投递记录，验证房间删除同时级联清空投递表。
    sqlx::query(
        "INSERT INTO workflow_trigger_deliveries (trigger_id, delivery_id, created_at)
         VALUES (?, 'cascade', ?)",
    )
    .bind(trigger_id)
    .bind(now_ms())
    .execute(app.state.db.pool())
    .await
    .unwrap();

    let deleted = host(&app, Method::DELETE, &format!("/api/rooms/{room_id}"), None).await;
    assert_eq!(deleted.status, StatusCode::NO_CONTENT);
    let triggers: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM workflow_triggers")
        .fetch_one(app.state.db.pool())
        .await
        .unwrap();
    assert_eq!(triggers, 0);
    let deliveries: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM workflow_trigger_deliveries")
            .fetch_one(app.state.db.pool())
            .await
            .unwrap();
    assert_eq!(deliveries, 0);
}

async fn with_token(
    app: &TestApp,
    method: Method,
    uri: &str,
    token: &str,
    body: Option<Value>,
) -> ApiResponse {
    let authorization = format!("Bearer {token}");
    request(
        app,
        method,
        uri,
        false,
        &[("authorization", authorization.as_str())],
        body,
    )
    .await
}

async fn pair_read_only(app: &TestApp) -> String {
    let pairing = host(
        app,
        Method::POST,
        "/api/remote/pairing",
        Some(json!({ "scope": "read_only" })),
    )
    .await;
    assert_eq!(pairing.status, StatusCode::OK, "{:?}", pairing.body);
    let code = pairing.body["code"].as_str().expect("配对码").to_string();
    let paired = request(
        app,
        Method::POST,
        "/api/remote/pair",
        false,
        &[],
        Some(json!({ "code": code, "name": "只读设备" })),
    )
    .await;
    assert_eq!(paired.status, StatusCode::CREATED, "{:?}", paired.body);
    paired.body["token"]
        .as_str()
        .expect("设备令牌")
        .to_string()
}

#[tokio::test]
async fn read_only_device_can_list_but_not_manage_triggers() {
    let app = setup().await;
    let room_id = create_room(&app).await;
    write_script(
        &app,
        "device.js",
        r#"workflow("devflow", { version: 1 }, function () { return 1; });"#,
    );
    let created = host(
        &app,
        Method::POST,
        &format!("/api/rooms/{room_id}/workflow-triggers"),
        Some(json!({ "name": "CI", "workflowName": "devflow" })),
    )
    .await;
    assert_eq!(created.status, StatusCode::CREATED, "{:?}", created.body);
    let trigger_id = created.body["trigger"]["id"].as_i64().unwrap();

    let token = pair_read_only(&app).await;
    let listed = with_token(
        &app,
        Method::GET,
        &format!("/api/rooms/{room_id}/workflow-triggers"),
        &token,
        None,
    )
    .await;
    assert_eq!(listed.status, StatusCode::OK, "{:?}", listed.body);
    assert_eq!(listed.body.as_array().unwrap().len(), 1);

    let denied = with_token(
        &app,
        Method::POST,
        &format!("/api/rooms/{room_id}/workflow-triggers"),
        &token,
        Some(json!({ "name": "x", "workflowName": "devflow" })),
    )
    .await;
    assert_eq!(denied.status, StatusCode::FORBIDDEN, "{:?}", denied.body);

    let removed = with_token(
        &app,
        Method::DELETE,
        &format!("/api/workflow-triggers/{trigger_id}"),
        &token,
        None,
    )
    .await;
    assert_eq!(removed.status, StatusCode::FORBIDDEN, "{:?}", removed.body);
}

struct TestTrigger {
    id: i64,
    token: String,
}

async fn create_trigger(app: &TestApp, room_id: i64, workflow: &str) -> TestTrigger {
    let created = host(
        app,
        Method::POST,
        &format!("/api/rooms/{room_id}/workflow-triggers"),
        Some(json!({ "name": "CI", "workflowName": workflow })),
    )
    .await;
    assert_eq!(created.status, StatusCode::CREATED, "{:?}", created.body);
    TestTrigger {
        id: created.body["trigger"]["id"].as_i64().unwrap(),
        token: created.body["token"].as_str().unwrap().to_string(),
    }
}

async fn trigger_request(
    app: &TestApp,
    token: &str,
    delivery: Option<&str>,
    body: Option<Value>,
) -> ApiResponse {
    let mut headers = vec![("x-moon-trigger-token", token)];
    if let Some(delivery) = delivery {
        headers.push(("x-moon-delivery", delivery));
    }
    request(
        app,
        Method::POST,
        "/api/workflows/trigger",
        false,
        &headers,
        body,
    )
    .await
}

async fn run_count(app: &TestApp) -> i64 {
    sqlx::query_scalar("SELECT COUNT(*) FROM workflow_runs")
        .fetch_one(app.state.db.pool())
        .await
        .unwrap()
}

#[tokio::test]
async fn delivery_claim_in_flight_and_stale_recovery() {
    let app = setup().await;
    let room_id = create_room(&app).await;
    write_script(
        &app,
        "claim.js",
        r#"workflow("claim", { version: 1 }, function () { return 1; });"#,
    );
    let trigger = create_trigger(&app, room_id, "claim").await;

    // 未过期的占位表示同一投递仍在处理：409 且不启动运行。
    sqlx::query(
        "INSERT INTO workflow_trigger_deliveries (trigger_id, delivery_id, created_at)
         VALUES (?, 'fresh', ?)",
    )
    .bind(trigger.id)
    .bind(now_ms())
    .execute(app.state.db.pool())
    .await
    .unwrap();
    let in_flight = trigger_request(&app, &trigger.token, Some("fresh"), None).await;
    assert_eq!(
        in_flight.status,
        StatusCode::CONFLICT,
        "{:?}",
        in_flight.body
    );
    assert_eq!(run_count(&app).await, 0);

    // 超过 120s 仍未写回 run_id 的占位视为进程中断残留，可重新认领。
    sqlx::query(
        "INSERT INTO workflow_trigger_deliveries (trigger_id, delivery_id, created_at)
         VALUES (?, 'stale', ?)",
    )
    .bind(trigger.id)
    .bind(now_ms() - 180_000)
    .execute(app.state.db.pool())
    .await
    .unwrap();
    let recovered = trigger_request(&app, &trigger.token, Some("stale"), Some(json!({ "n": 1 }))).await;
    assert_eq!(recovered.status, StatusCode::ACCEPTED, "{:?}", recovered.body);
    assert_eq!(recovered.body["duplicate"], false);
    let run_id = recovered.body["run"]["id"].as_i64().unwrap();

    let duplicate = trigger_request(&app, &trigger.token, Some("stale"), None).await;
    assert_eq!(duplicate.status, StatusCode::OK, "{:?}", duplicate.body);
    assert_eq!(duplicate.body["duplicate"], true);
    assert_eq!(duplicate.body["run"]["id"], run_id);
}

#[tokio::test]
async fn failed_start_releases_delivery_for_retry() {
    let app = setup().await;
    let room_id = create_room(&app).await;
    write_script(
        &app,
        "retry.js",
        r#"workflow("retry", { version: 1 }, function () { return 1; });"#,
    );
    let trigger = create_trigger(&app, room_id, "retry").await;

    // 固定版本对应的脚本被删除后启动失败，占位必须释放以便同一投递重试。
    std::fs::remove_file(app.dir.path().join("workflows").join("retry.js")).unwrap();
    let failed = trigger_request(&app, &trigger.token, Some("delivery-retry"), None).await;
    assert_eq!(failed.status, StatusCode::NOT_FOUND, "{:?}", failed.body);
    let claimed: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM workflow_trigger_deliveries WHERE delivery_id = 'delivery-retry'",
    )
    .fetch_one(app.state.db.pool())
    .await
    .unwrap();
    assert_eq!(claimed, 0);

    write_script(
        &app,
        "retry.js",
        r#"workflow("retry", { version: 1 }, function () { return 2; });"#,
    );
    let retried = trigger_request(&app, &trigger.token, Some("delivery-retry"), None).await;
    assert_eq!(retried.status, StatusCode::ACCEPTED, "{:?}", retried.body);
    assert_eq!(retried.body["duplicate"], false);
}

#[tokio::test]
async fn trigger_creation_validates_room_and_workflow() {
    let app = setup().await;
    write_script(
        &app,
        "exists.js",
        r#"workflow("exists", { version: 1 }, function () { return 1; });"#,
    );

    let missing_room = host(
        &app,
        Method::POST,
        "/api/rooms/999/workflow-triggers",
        Some(json!({ "name": "x", "workflowName": "exists" })),
    )
    .await;
    assert_eq!(
        missing_room.status,
        StatusCode::NOT_FOUND,
        "{:?}",
        missing_room.body
    );

    let room_id = create_room(&app).await;
    let missing_workflow = host(
        &app,
        Method::POST,
        &format!("/api/rooms/{room_id}/workflow-triggers"),
        Some(json!({ "name": "x", "workflowName": "nope" })),
    )
    .await;
    assert_eq!(
        missing_workflow.status,
        StatusCode::NOT_FOUND,
        "{:?}",
        missing_workflow.body
    );

    // 空白投递头不能静默降级为「无投递」，否则幂等被绕过。
    let trigger = create_trigger(&app, room_id, "exists").await;
    let blank = trigger_request(&app, &trigger.token, Some("   "), None).await;
    assert_eq!(blank.status, StatusCode::BAD_REQUEST, "{:?}", blank.body);
    assert_eq!(run_count(&app).await, 0);
}

#[tokio::test]
async fn catching_wait_sentinel_keeps_run_waiting() {
    let app = setup().await;
    let room_id = create_room(&app).await;
    write_script(
        &app,
        "catch.js",
        r#"workflow("catchflow", { version: 1 }, function () {
  try { ask("confirm", { question: "继续吗？" }); } catch (error) {}
  return "completed-without-answer";
});"#,
    );

    let started = start_run(&app, "catchflow", room_id).await;
    let run_id = started.body["id"].as_i64().unwrap();
    let paused = wait_status(&app, run_id, &["paused"]).await;
    assert_eq!(paused["run"]["error"], "等待：继续吗？");
    assert_eq!(step(&paused, "confirm")["status"], "waiting");

    let answered = host(
        &app,
        Method::POST,
        &format!("/api/workflows/runs/{run_id}/answer"),
        Some(json!({ "step": "confirm", "answer": "是" })),
    )
    .await;
    assert_eq!(answered.status, StatusCode::ACCEPTED, "{:?}", answered.body);
    let completed = wait_status(&app, run_id, &["completed"]).await;
    assert_eq!(completed["run"]["result"], "completed-without-answer");
}
