//! 工作流迁移、定义、执行、恢复、取消与鉴权的端到端测试。

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::http::{header, Method, Request, StatusCode};
use http_body_util::BodyExt;
use moon_server::access::AccessGuard;
use moon_server::adapters::{AdapterFactory, EventStream, HarnessAdapter};
use moon_server::db::migrations::LATEST_VERSION;
use moon_server::db::Db;
use moon_server::domain::agent::{Agent, HarnessKind};
use moon_server::domain::now_ms;
use moon_server::domain::run_event::{RunEvent, RunInput};
use moon_server::{build_app, AppState, AppStateOptions};
use serde_json::{json, Value};
use tower::ServiceExt;

const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

#[derive(Default)]
struct AdapterState {
    started: AtomicUsize,
    calls: AtomicUsize,
    failures: usize,
    delay_ms: u64,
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
            state.started.fetch_add(1, Ordering::SeqCst);
            if state.delay_ms > 0 {
                tokio::time::sleep(Duration::from_millis(state.delay_ms)).await;
            }
            let call = state.calls.fetch_add(1, Ordering::SeqCst);
            if call < state.failures {
                Ok(RunEvent::Error("模拟智能体失败".to_string()))
            } else {
                Ok(RunEvent::Final("工作流智能体输出".to_string()))
            }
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
    adapter: Arc<AdapterState>,
}

async fn setup(failures: usize, delay_ms: u64) -> TestApp {
    let dir = tempfile::tempdir().unwrap();
    let adapter = Arc::new(AdapterState {
        failures,
        delay_ms,
        ..AdapterState::default()
    });
    let state = open_state(&dir, adapter.clone()).await;
    let router = build_app(state.clone());
    TestApp {
        router,
        state,
        dir,
        adapter,
    }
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
    request(app, method, uri, true, body).await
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
            "persona": "执行工作流步骤",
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

async fn start_run(app: &TestApp, name: &str, room_id: i64, payload: Value) -> ApiResponse {
    host(
        app,
        Method::POST,
        &format!("/api/workflows/{name}/runs"),
        Some(json!({ "roomId": room_id, "payload": payload })),
    )
    .await
}

async fn get_run(app: &TestApp, id: i64) -> ApiResponse {
    host(app, Method::GET, &format!("/api/workflows/runs/{id}"), None).await
}

/// 轮询运行直到进入期望状态。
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
async fn migrations_reach_workflow_schema() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("moon.db");
    let db = Db::open(&path).await.unwrap();
    assert_eq!(db.user_version().await.unwrap(), LATEST_VERSION);
    assert!(LATEST_VERSION >= 36, "工作流 schema 至少应包含 v36");

    let tables: Vec<String> = sqlx::query_scalar(
        "SELECT name FROM sqlite_master
          WHERE type = 'table' AND name IN ('workflow_runs', 'workflow_steps')
          ORDER BY name",
    )
    .fetch_all(db.pool())
    .await
    .unwrap();
    assert_eq!(tables, vec!["workflow_runs", "workflow_steps"]);

    let unique_index: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM sqlite_master
          WHERE type = 'index' AND name = 'idx_workflow_steps_run_name'",
    )
    .fetch_one(db.pool())
    .await
    .unwrap();
    assert_eq!(unique_index, 1);

    // 对同一数据库再次执行迁移必须幂等（v32 的 IF NOT EXISTS 可重放）。
    let reopened = Db::open(&path).await.unwrap();
    assert_eq!(reopened.user_version().await.unwrap(), LATEST_VERSION);
}

#[tokio::test]
async fn runs_step_agent_and_title() {
    let app = setup(0, 0).await;
    let room_id = create_room(&app).await;
    write_script(
        &app,
        "demo.js",
        r#"
workflow("demo", { version: 1 }, function (payload, run) {
  title("演示 " + payload.name);
  const prepared = step("prepare", function () {
    return { greeting: "hi", n: 1 };
  });
  const reply = agent("ask", { brief: "请回答" });
  return { prepared: prepared, reply: reply.value, runId: run.id };
});
"#,
    );

    let started = start_run(&app, "demo", room_id, json!({ "name": "甲" })).await;
    assert_eq!(started.status, StatusCode::CREATED, "{:?}", started.body);
    let run_id = started.body["id"].as_i64().unwrap();
    assert_eq!(started.body["name"], "demo");
    assert_eq!(started.body["version"], 1);
    assert_eq!(started.body["roomId"], room_id);
    assert_eq!(started.body["status"], "running");
    assert!(started.body["title"].is_null());

    let detail = wait_status(&app, run_id, &["completed"]).await;
    assert_eq!(detail["run"]["title"], "演示 甲");
    assert_eq!(detail["run"]["result"]["prepared"]["greeting"], "hi");
    assert_eq!(detail["run"]["result"]["reply"], "工作流智能体输出");
    assert_eq!(detail["run"]["result"]["runId"], run_id);
    let member_id: i64 = sqlx::query_scalar("SELECT agent_id FROM room_members WHERE room_id = ?")
        .bind(room_id)
        .fetch_one(app.state.db.pool())
        .await
        .unwrap();
    let ask = step(&detail, "ask");
    assert_eq!(ask["kind"], "agent");
    assert_eq!(ask["status"], "done");
    assert_eq!(ask["result"]["value"], "工作流智能体输出");
    assert!(ask["result"]["runId"].as_i64().is_some());
    assert_eq!(ask["result"]["agentId"], member_id);
    assert_eq!(app.adapter.calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn resume_uses_cached_step_and_retries_agent() {
    let app = setup(1, 0).await;
    let room_id = create_room(&app).await;
    write_script(
        &app,
        "resume.js",
        r#"
workflow("resume", { version: 1 }, function () {
  const stamp = step("stamp", function () { return Date.now(); });
  agent("work", { brief: "第一次失败，恢复后成功" });
  return { stamp: stamp };
});
"#,
    );

    let started = start_run(&app, "resume", room_id, Value::Null).await;
    assert_eq!(started.status, StatusCode::CREATED);
    let run_id = started.body["id"].as_i64().unwrap();
    let paused = wait_status(&app, run_id, &["paused"]).await;
    assert!(paused["run"]["error"]
        .as_str()
        .unwrap_or_default()
        .contains("模拟智能体失败"));
    let stamp = step(&paused, "stamp")["result"].clone();
    assert!(stamp.is_number());

    let resumed = host(
        &app,
        Method::POST,
        &format!("/api/workflows/runs/{run_id}/resume"),
        None,
    )
    .await;
    assert_eq!(resumed.status, StatusCode::ACCEPTED, "{:?}", resumed.body);

    let completed = wait_status(&app, run_id, &["completed"]).await;
    assert_eq!(completed["run"]["result"]["stamp"], stamp);
    assert_eq!(app.adapter.calls.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn title_truncates_to_200_chars() {
    let app = setup(0, 0).await;
    let room_id = create_room(&app).await;
    write_script(
        &app,
        "longtitle.js",
        r#"workflow("longtitle", { version: 1 }, function () {
  title("x".repeat(300));
  return 1;
});"#,
    );

    let started = start_run(&app, "longtitle", room_id, Value::Null).await;
    let run_id = started.body["id"].as_i64().unwrap();
    let detail = wait_status(&app, run_id, &["completed"]).await;
    assert_eq!(
        detail["run"]["title"].as_str().unwrap_or_default().chars().count(),
        200
    );
}

#[tokio::test]
async fn stop_ends_run_with_reason() {
    let app = setup(0, 0).await;
    let room_id = create_room(&app).await;
    write_script(
        &app,
        "halt.js",
        r#"workflow("halt", { version: 1 }, function () {
  step("before", function () { return "ok"; });
  stop("人工中止");
  step("after", function () { return "不应执行"; });
  return 1;
});"#,
    );

    let started = start_run(&app, "halt", room_id, Value::Null).await;
    let run_id = started.body["id"].as_i64().unwrap();
    let detail = wait_status(&app, run_id, &["stopped"]).await;
    assert_eq!(detail["run"]["error"], "人工中止");
    assert_eq!(step(&detail, "before")["status"], "done");
    assert!(detail["steps"]
        .as_array()
        .unwrap()
        .iter()
        .all(|step| step["name"] != "after"));
}

#[tokio::test]
async fn repeated_step_name_overwrites_and_unserializable_result_pauses() {
    let app = setup(0, 0).await;
    let room_id = create_room(&app).await;
    write_script(
        &app,
        "dup.js",
        r#"workflow("dup", { version: 1 }, function () {
  step("twice", function () { return 1; });
  step("twice", function () { return 2; });
  const loop = {};
  loop.self = loop;
  step("bad", function () { return loop; });
  return 1;
});"#,
    );

    let started = start_run(&app, "dup", room_id, Value::Null).await;
    let run_id = started.body["id"].as_i64().unwrap();
    let detail = wait_status(&app, run_id, &["paused"]).await;
    assert!(!detail["run"]["error"].is_null());
    let twice: Vec<&Value> = detail["steps"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|step| step["name"] == "twice")
        .collect();
    assert_eq!(twice.len(), 1, "同名步骤必须落在唯一一行：{detail:?}");
    // 第二次同名 step 命中缓存，不执行第二个函数，结果保持第一次的值。
    assert_eq!(twice[0]["result"], 1);
    assert!(detail["steps"]
        .as_array()
        .unwrap()
        .iter()
        .all(|step| step["name"] != "bad"));
}

#[tokio::test]
async fn agent_must_be_room_member() {
    let app = setup(0, 0).await;
    let room_id = create_room(&app).await;
    let outsider = host(
        &app,
        Method::POST,
        "/api/agents",
        Some(json!({
            "name": "房间外智能体",
            "persona": "不应被调用",
            "harness": "fake",
        })),
    )
    .await;
    assert_eq!(outsider.status, StatusCode::CREATED, "{:?}", outsider.body);
    let outsider_id = outsider.body["id"].as_i64().unwrap();
    write_script(
        &app,
        "member.js",
        &format!(
            r#"workflow("member", {{ version: 1 }}, function () {{
  agent("outsider", {{ agentId: {outsider_id}, brief: "不应运行" }});
  return 1;
}});"#
        ),
    );

    let started = start_run(&app, "member", room_id, Value::Null).await;
    let run_id = started.body["id"].as_i64().unwrap();
    let detail = wait_status(&app, run_id, &["paused"]).await;
    assert!(detail["run"]["error"]
        .as_str()
        .unwrap_or_default()
        .contains("不是房间成员"));
    assert_eq!(app.adapter.calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn resume_rejects_running_and_terminal_runs() {
    let app = setup(0, 250).await;
    let room_id = create_room(&app).await;
    write_script(
        &app,
        "slow.js",
        r#"workflow("slow", { version: 1 }, function () {
  agent("slow", { brief: "慢运行" });
  return 1;
});"#,
    );

    let started = start_run(&app, "slow", room_id, Value::Null).await;
    let run_id = started.body["id"].as_i64().unwrap();
    let running = host(
        &app,
        Method::POST,
        &format!("/api/workflows/runs/{run_id}/resume"),
        None,
    )
    .await;
    assert_eq!(running.status, StatusCode::CONFLICT, "{:?}", running.body);

    wait_status(&app, run_id, &["completed"]).await;
    let terminal = host(
        &app,
        Method::POST,
        &format!("/api/workflows/runs/{run_id}/resume"),
        None,
    )
    .await;
    assert_eq!(terminal.status, StatusCode::CONFLICT, "{:?}", terminal.body);
}

#[tokio::test]
async fn script_has_no_host_capabilities() {
    let app = setup(0, 0).await;
    let room_id = create_room(&app).await;
    write_script(
        &app,
        "sandbox.js",
        r#"workflow("sandbox", { version: 1 }, function () {
  return step("probe", function () {
    return {
      require: typeof require,
      fetch: typeof fetch,
      process: typeof process,
      importModule: typeof importModule,
    };
  });
});"#,
    );

    let started = start_run(&app, "sandbox", room_id, Value::Null).await;
    let run_id = started.body["id"].as_i64().unwrap();
    let detail = wait_status(&app, run_id, &["completed"]).await;
    assert_eq!(detail["run"]["result"]["require"], "undefined");
    assert_eq!(detail["run"]["result"]["fetch"], "undefined");
    assert_eq!(detail["run"]["result"]["process"], "undefined");
    assert_eq!(detail["run"]["result"]["importModule"], "undefined");
}

#[tokio::test]
async fn resume_rejects_changed_script() {
    let app = setup(1, 0).await;
    let room_id = create_room(&app).await;
    write_script(
        &app,
        "changed.js",
        r#"workflow("changed", { version: 1 }, function () {
  agent("work", { brief: "失败后暂停" });
  return 1;
});"#,
    );

    let started = start_run(&app, "changed", room_id, Value::Null).await;
    let run_id = started.body["id"].as_i64().unwrap();
    wait_status(&app, run_id, &["paused"]).await;

    write_script(
        &app,
        "changed.js",
        r#"workflow("changed", { version: 1 }, function () {
  // 内容变化但名称与版本相同
  agent("work", { brief: "失败后暂停" });
  return 2;
});"#,
    );
    let resumed = host(
        &app,
        Method::POST,
        &format!("/api/workflows/runs/{run_id}/resume"),
        None,
    )
    .await;
    assert_eq!(resumed.status, StatusCode::CONFLICT, "{:?}", resumed.body);
}

#[tokio::test]
async fn resume_rejects_changed_version() {
    let app = setup(1, 0).await;
    let room_id = create_room(&app).await;
    write_script(
        &app,
        "versioned.js",
        r#"workflow("versioned", { version: 1 }, function () {
  agent("work", { brief: "失败后暂停" });
  return 1;
});"#,
    );

    let started = start_run(&app, "versioned", room_id, Value::Null).await;
    let run_id = started.body["id"].as_i64().unwrap();
    wait_status(&app, run_id, &["paused"]).await;

    // 版本变化后，原 version 已不存在；恢复应拒绝而不是报告 404。
    write_script(
        &app,
        "versioned.js",
        r#"workflow("versioned", { version: 2 }, function () {
  agent("work", { brief: "失败后暂停" });
  return 2;
});"#,
    );
    let resumed = host(
        &app,
        Method::POST,
        &format!("/api/workflows/runs/{run_id}/resume"),
        None,
    )
    .await;
    assert_eq!(resumed.status, StatusCode::CONFLICT, "{:?}", resumed.body);
}

#[tokio::test]
async fn concurrent_resume_runs_once() {
    let app = setup(1, 0).await;
    let room_id = create_room(&app).await;
    write_script(
        &app,
        "once.js",
        r#"workflow("once", { version: 1 }, function () {
  agent("work", { brief: "只应重试一次" });
  return 1;
});"#,
    );

    let started = start_run(&app, "once", room_id, Value::Null).await;
    let run_id = started.body["id"].as_i64().unwrap();
    wait_status(&app, run_id, &["paused"]).await;
    assert_eq!(app.adapter.calls.load(Ordering::SeqCst), 1);

    // 同一个 paused 运行被并发恢复：条件状态更新只允许一个进入执行。
    let resume_uri = format!("/api/workflows/runs/{run_id}/resume");
    let (first, second) = tokio::join!(
        host(&app, Method::POST, &resume_uri, None),
        host(&app, Method::POST, &resume_uri, None)
    );
    let statuses = [first.status, second.status];
    assert!(
        statuses.contains(&StatusCode::ACCEPTED) && statuses.contains(&StatusCode::CONFLICT),
        "并发 resume 必须一成一败：{:?}",
        statuses
    );
    wait_status(&app, run_id, &["completed"]).await;
    assert_eq!(app.adapter.calls.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn cancel_takes_effect_before_next_step() {
    let app = setup(0, 250).await;
    let room_id = create_room(&app).await;
    write_script(
        &app,
        "cancel.js",
        r#"workflow("cancel", { version: 1 }, function () {
  title("进行中");
  agent("slow", { brief: "慢运行" });
  step("after", function () { stop("after 不应执行"); return "不应执行"; });
  return 1;
});"#,
    );

    let started = start_run(&app, "cancel", room_id, Value::Null).await;
    let run_id = started.body["id"].as_i64().unwrap();
    // 等工作流真正进入 agent 运行后再取消，保证取消发生在步骤边界。
    for _ in 0..200 {
        let detail = get_run(&app, run_id).await;
        let running = detail.body["steps"]
            .as_array()
            .is_some_and(|steps| {
                steps
                    .iter()
                    .any(|step| step["name"] == "slow" && step["status"] == "running")
            });
        if running {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let cancelled = host(
        &app,
        Method::POST,
        &format!("/api/workflows/runs/{run_id}/cancel"),
        None,
    )
    .await;
    assert_eq!(cancelled.status, StatusCode::ACCEPTED, "{:?}", cancelled.body);

    let detail = wait_status(&app, run_id, &["cancelled"]).await;
    assert_eq!(detail["run"]["title"], "进行中");
    assert!(detail["steps"]
        .as_array()
        .unwrap()
        .iter()
        .all(|step| step["name"] != "after"));
}

#[tokio::test]
async fn restart_pauses_running_run() {
    let app = setup(0, 0).await;
    let room_id = create_room(&app).await;
    let now = now_ms();
    sqlx::query(
        "INSERT INTO workflow_runs
            (name, version, script_hash, room_id, status, payload_json, created_at, updated_at)
         VALUES ('legacy', 1, 'hash', ?, 'running', 'null', ?, ?)",
    )
    .bind(room_id)
    .bind(now)
    .bind(now)
    .execute(app.state.db.pool())
    .await
    .unwrap();
    let run_id: i64 = sqlx::query_scalar("SELECT id FROM workflow_runs WHERE name = 'legacy'")
        .fetch_one(app.state.db.pool())
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO workflow_steps (run_id, name, kind, status, started_at)
         VALUES (?, 'legacy-step', 'step', 'running', ?)",
    )
    .bind(run_id)
    .bind(now)
    .execute(app.state.db.pool())
    .await
    .unwrap();

    // 模拟进程重启：用同一数据库重新构造 AppState。
    let restarted = open_state(&app.dir, app.adapter.clone()).await;
    let router = build_app(restarted.clone());
    let response = router
        .oneshot(
            Request::builder()
                .uri(format!("/api/workflows/runs/{run_id}"))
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
    assert!(body["run"]["error"]
        .as_str()
        .unwrap_or_default()
        .contains("进程重启"));
    assert_eq!(body["steps"][0]["status"], "failed");
    assert!(body["steps"][0]["error"]
        .as_str()
        .unwrap_or_default()
        .contains("步骤中断"));
}

#[tokio::test]
async fn definitions_list_invalid_script() {
    let app = setup(0, 0).await;
    write_script(
        &app,
        "good.js",
        r#"workflow("good", { version: 1 }, function () { return 1; });"#,
    );
    write_script(&app, "broken.js", "workflow(");

    let response = host(&app, Method::GET, "/api/workflows", None).await;
    assert_eq!(response.status, StatusCode::OK);
    let definitions = response.body.as_array().unwrap();
    assert!(definitions
        .iter()
        .any(|item| item["name"] == "good" && item["valid"] == true));
    assert!(definitions
        .iter()
        .any(|item| item["file"] == "broken.js" && item["valid"] == false));
}

#[tokio::test]
async fn deleting_room_cascades_runs_and_steps() {
    let app = setup(0, 0).await;
    let room_id = create_room(&app).await;
    write_script(
        &app,
        "cascade.js",
        r#"workflow("cascade", { version: 1 }, function () {
  return step("only", function () { return 1; });
});"#,
    );
    let started = start_run(&app, "cascade", room_id, Value::Null).await;
    let run_id = started.body["id"].as_i64().unwrap();
    wait_status(&app, run_id, &["completed"]).await;

    let deleted = host(&app, Method::DELETE, &format!("/api/rooms/{room_id}"), None).await;
    assert_eq!(deleted.status, StatusCode::NO_CONTENT, "{:?}", deleted.body);

    let runs: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM workflow_runs")
        .fetch_one(app.state.db.pool())
        .await
        .unwrap();
    let steps: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM workflow_steps")
        .fetch_one(app.state.db.pool())
        .await
        .unwrap();
    assert_eq!(runs, 0, "房间删除必须级联清空工作流运行");
    assert_eq!(steps, 0, "房间删除必须级联清空工作流步骤");
}

#[tokio::test]
async fn definitions_reject_top_level_infinite_loop() {
    let app = setup(0, 0).await;
    // 有界忙等避免测试进程在变异验证时留下永不返回的阻塞线程。
    write_script(
        &app,
        "spin.js",
        "const started = Date.now(); while (Date.now() - started < 3000) {}",
    );

    let response = tokio::time::timeout(
        Duration::from_secs(6),
        host(&app, Method::GET, "/api/workflows", None),
    )
    .await
    .expect("定义列表不能被脚本顶层死循环永久阻塞");
    assert_eq!(response.status, StatusCode::OK);
    let spin = response
        .body
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["file"] == "spin.js")
        .expect("死循环脚本必须出现在列表中");
    assert_eq!(spin["valid"], false);
    assert!(spin["error"]
        .as_str()
        .unwrap_or_default()
        .contains("超时"));
}

#[tokio::test]
async fn workflow_api_requires_auth_and_validates_start() {
    let app = setup(0, 0).await;
    let room_id = create_room(&app).await;
    write_script(
        &app,
        "demo.js",
        r#"workflow("demo", { version: 1 }, function () { return 1; });"#,
    );

    let unauth = request(&app, Method::GET, "/api/workflows", false, None).await;
    assert_eq!(unauth.status, StatusCode::UNAUTHORIZED);
    let unauth_start = request(
        &app,
        Method::POST,
        "/api/workflows/demo/runs",
        false,
        Some(json!({ "roomId": room_id })),
    )
    .await;
    assert_eq!(unauth_start.status, StatusCode::UNAUTHORIZED);

    let unknown = start_run(&app, "missing", room_id, Value::Null).await;
    assert_eq!(unknown.status, StatusCode::NOT_FOUND);

    let bad_room = host(
        &app,
        Method::POST,
        "/api/workflows/demo/runs",
        Some(json!({ "roomId": 999999 })),
    )
    .await;
    assert_eq!(bad_room.status, StatusCode::NOT_FOUND);

    let missing_room = host(
        &app,
        Method::POST,
        "/api/workflows/demo/runs",
        Some(json!({})),
    )
    .await;
    assert_eq!(missing_room.status, StatusCode::BAD_REQUEST);
}
