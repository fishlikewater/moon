//! 模型候选链：配置校验、运行换路与尝试链落库的集成测试。

mod common;

use std::sync::{Arc, Mutex};

use axum::http::StatusCode;
use common::{
    create_room, get, patch, post, put, setup_with_adapter, wait_for_runs, TestApp,
};
use moon_server::adapters::{AdapterFactory, EventStream, HarnessAdapter};
use moon_server::domain::agent::{Agent, HarnessKind};
use moon_server::domain::interaction::{InteractionKind, InteractionRequest};
use moon_server::domain::run_event::{RunEvent, RunInput};
use moon_server::error::ErrorCode;
use moon_server::store::RunStore;
use serde_json::{json, Value};

struct ScriptedAdapter {
    script: Arc<dyn Fn(&str) -> Vec<RunEvent> + Send + Sync>,
    calls: Arc<Mutex<Vec<String>>>,
}

impl HarnessAdapter for ScriptedAdapter {
    fn kind(&self) -> HarnessKind {
        HarnessKind::Fake
    }

    fn run(&self, input: RunInput) -> EventStream {
        let model = input
            .config
            .as_ref()
            .and_then(|config| config.get("model"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        self.calls.lock().unwrap().push(model.clone());
        let events = (self.script)(&model);
        Box::pin(tokio_stream::iter(
            events.into_iter().map(Ok::<_, moon_server::error::AppError>),
        ))
    }
}

fn scripted_factory(
    script: impl Fn(&str) -> Vec<RunEvent> + Send + Sync + 'static,
) -> (AdapterFactory, Arc<Mutex<Vec<String>>>) {
    let calls = Arc::new(Mutex::new(Vec::new()));
    let captured = calls.clone();
    let script = Arc::new(script);
    let factory: AdapterFactory = Arc::new(move |_agent: &Agent| {
        Ok(Arc::new(ScriptedAdapter {
            script: script.clone(),
            calls: captured.clone(),
        }))
    });
    (factory, calls)
}

async fn create_agent_with_model(app: &TestApp, name: &str, model_config: Value) -> i64 {
    let response = post(
        app,
        "/api/agents",
        json!({
            "name": name,
            "persona": format!("{name} 的人设"),
            "harness": "fake",
            "modelConfig": model_config,
        }),
    )
    .await;
    assert_eq!(response.status, StatusCode::CREATED, "{:?}", response.body);
    response.body["id"].as_i64().unwrap()
}

async fn room_with_model(app: &TestApp, name: &str, model_config: Value) -> i64 {
    let agent_id = create_agent_with_model(app, name, model_config).await;
    let room = create_room(app, &format!("{name}的房间"), &[agent_id]).await;
    room["id"].as_i64().unwrap()
}

async fn trigger_run(app: &TestApp, room_id: i64, name: &str) -> i64 {
    let response = post(
        app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": format!("@{name} 跑一次") }),
    )
    .await;
    assert_eq!(response.status, StatusCode::ACCEPTED, "{:?}", response.body);
    let runs = wait_for_runs(app, room_id, 1).await;
    runs[0]["id"].as_i64().unwrap()
}

async fn run_detail(app: &TestApp, room_id: i64, run_id: i64) -> Value {
    let response = get(app, &format!("/api/rooms/{room_id}/runs/{run_id}")).await;
    assert_eq!(response.status, StatusCode::OK, "{:?}", response.body);
    response.body["run"].clone()
}

fn attempts(run: &Value) -> Vec<Value> {
    run["modelAttempts"]
        .as_array()
        .expect("modelAttempts 应为数组")
        .clone()
}

#[tokio::test]
async fn quota_primary_switches_to_candidate_and_succeeds() {
    let (factory, calls) = scripted_factory(|model| match model {
        "primary" => vec![RunEvent::Error(
            "HTTP 402 Payment Required: insufficient quota".to_string(),
        )],
        "backup" => vec![RunEvent::Final("候选回复".to_string())],
        other => vec![RunEvent::Final(format!("未知模型 {other}"))],
    });
    let app = setup_with_adapter(Some(factory)).await;
    let price = put(
        &app,
        "/api/usage/prices",
        json!({ "modelId": "backup", "pricePerMillionMicros": 250000 }),
    )
    .await;
    assert_eq!(price.status, StatusCode::OK, "{:?}", price.body);

    let room_id = room_with_model(
        &app,
        "主候选",
        json!({ "model": "primary", "fallbacks": [{ "model": "backup" }] }),
    )
    .await;
    let run_id = trigger_run(&app, room_id, "主候选").await;
    let run = run_detail(&app, room_id, run_id).await;

    assert_eq!(run["status"], "succeeded");
    assert_eq!(run["result"], "候选回复");
    assert_eq!(run["modelId"], "backup");
    assert_eq!(run["modelPriceMicros"], 250000);
    assert_eq!(run["failureKind"], Value::Null);
    let attempts = attempts(&run);
    assert_eq!(attempts.len(), 2, "{attempts:?}");
    assert_eq!(attempts[0]["model"], "primary");
    assert_eq!(attempts[0]["failureKind"], "quota");
    assert_eq!(attempts[1]["model"], "backup");
    assert_eq!(attempts[1]["failureKind"], Value::Null);
    assert_eq!(
        calls.lock().unwrap().as_slice(),
        ["primary".to_string(), "backup".to_string()]
    );
}

async fn assert_switchable_failure(primary_error: &'static str) {
    let (factory, calls) = scripted_factory(move |model| match model {
        "primary" => vec![RunEvent::Error(primary_error.to_string())],
        "backup" => vec![RunEvent::Final("候选回复".to_string())],
        _ => vec![],
    });
    let app = setup_with_adapter(Some(factory)).await;
    let room_id = room_with_model(
        &app,
        "可换路",
        json!({ "model": "primary", "fallbacks": [{ "model": "backup" }] }),
    )
    .await;
    let run_id = trigger_run(&app, room_id, "可换路").await;
    let run = run_detail(&app, room_id, run_id).await;

    assert_eq!(run["status"], "succeeded", "{run:?}");
    assert_eq!(run["result"], "候选回复");
    assert_eq!(run["modelId"], "backup");
    let attempts = attempts(&run);
    assert_eq!(attempts.len(), 2);
    assert_eq!(attempts[1]["model"], "backup");
    assert_eq!(
        calls.lock().unwrap().as_slice(),
        ["primary".to_string(), "backup".to_string()]
    );
}

#[tokio::test]
async fn auth_failure_switches_to_candidate() {
    assert_switchable_failure("HTTP 401 Unauthorized").await;
}

#[tokio::test]
async fn timeout_failure_switches_to_candidate() {
    assert_switchable_failure("运行超过 1800 秒未结束，已终止").await;
}

#[tokio::test]
async fn provider_failure_switches_to_candidate() {
    assert_switchable_failure("HTTP 502 Bad Gateway").await;
}

#[tokio::test]
async fn non_switchable_failure_does_not_switch() {
    let (factory, calls) = scripted_factory(|model| match model {
        "primary" => vec![RunEvent::Error(
            "输出解析失败：内容被拒绝".to_string(),
        )],
        "backup" => vec![RunEvent::Final("候选回复".to_string())],
        _ => vec![],
    });
    let app = setup_with_adapter(Some(factory)).await;
    let room_id = room_with_model(
        &app,
        "不可换路",
        json!({ "model": "primary", "fallbacks": [{ "model": "backup" }] }),
    )
    .await;
    let run_id = trigger_run(&app, room_id, "不可换路").await;
    let run = run_detail(&app, room_id, run_id).await;

    assert_eq!(run["status"], "failed");
    assert_eq!(run["failureKind"], "output");
    let attempts = attempts(&run);
    assert_eq!(attempts.len(), 1);
    assert_eq!(attempts[0]["model"], "primary");
    assert_eq!(attempts[0]["failureKind"], "output");
    assert_eq!(calls.lock().unwrap().as_slice(), ["primary".to_string()]);
}

#[tokio::test]
async fn no_candidate_does_not_retry() {
    let (factory, calls) = scripted_factory(|model| match model {
        "primary" => vec![RunEvent::Error(
            "HTTP 402 Payment Required: insufficient quota".to_string(),
        )],
        other => vec![RunEvent::Final(format!("未知模型 {other}"))],
    });
    let app = setup_with_adapter(Some(factory)).await;
    let room_id = room_with_model(&app, "无候选", json!({ "model": "primary" })).await;
    let run_id = trigger_run(&app, room_id, "无候选").await;
    let run = run_detail(&app, room_id, run_id).await;

    assert_eq!(run["status"], "failed");
    assert_eq!(run["failureKind"], "quota");
    let attempts = attempts(&run);
    assert_eq!(attempts.len(), 1);
    assert_eq!(attempts[0]["failureKind"], "quota");
    assert_eq!(calls.lock().unwrap().as_slice(), ["primary".to_string()]);
}

#[tokio::test]
async fn visible_output_blocks_switch_and_is_kept() {
    let (factory, calls) = scripted_factory(|model| match model {
        "primary" => vec![
            RunEvent::TextDelta("部分".to_string()),
            RunEvent::Error("HTTP 402 Payment Required: insufficient quota".to_string()),
        ],
        "backup" => vec![RunEvent::Final("候选回复".to_string())],
        _ => vec![],
    });
    let app = setup_with_adapter(Some(factory)).await;
    let room_id = room_with_model(
        &app,
        "部分输出",
        json!({ "model": "primary", "fallbacks": [{ "model": "backup" }] }),
    )
    .await;
    let run_id = trigger_run(&app, room_id, "部分输出").await;
    let run = run_detail(&app, room_id, run_id).await;

    assert_eq!(run["status"], "failed");
    assert_eq!(run["failureKind"], "quota");
    assert_eq!(run["result"], "部分");
    let attempts = attempts(&run);
    assert_eq!(attempts.len(), 1);
    assert_eq!(calls.lock().unwrap().as_slice(), ["primary".to_string()]);

    let messages = get(&app, &format!("/api/rooms/{room_id}/messages")).await;
    let failed = messages
        .body
        .as_array()
        .unwrap()
        .iter()
        .find(|message| message["senderType"] == "agent" && message["status"] == "failed")
        .expect("失败消息");
    assert_eq!(failed["content"], "部分");
}

#[tokio::test]
async fn final_text_blocks_switch() {
    let (factory, calls) = scripted_factory(|model| match model {
        "primary" => vec![
            RunEvent::Final("已有结论".to_string()),
            RunEvent::Error("HTTP 402 Payment Required: insufficient quota".to_string()),
        ],
        "backup" => vec![RunEvent::Final("候选回复".to_string())],
        _ => vec![],
    });
    let app = setup_with_adapter(Some(factory)).await;
    let room_id = room_with_model(
        &app,
        "已有结论",
        json!({ "model": "primary", "fallbacks": [{ "model": "backup" }] }),
    )
    .await;
    let run_id = trigger_run(&app, room_id, "已有结论").await;
    let run = run_detail(&app, room_id, run_id).await;

    assert_eq!(run["status"], "failed");
    assert_eq!(run["failureKind"], "quota");
    let attempts = attempts(&run);
    assert_eq!(attempts.len(), 1);
    assert_eq!(attempts[0]["model"], "primary");
    assert_eq!(calls.lock().unwrap().as_slice(), ["primary".to_string()]);
}

#[tokio::test]
async fn pending_approval_blocks_switch() {
    let (factory, calls) = scripted_factory(|model| match model {
        "primary" => vec![
            RunEvent::InteractionRequested {
                request: InteractionRequest {
                    id: "req-1".to_string(),
                    kind: InteractionKind::Permission,
                    title: "等待审批".to_string(),
                    detail: None,
                    options: Vec::new(),
                    expires_at: i64::MAX,
                },
            },
            RunEvent::Error("HTTP 402 Payment Required: insufficient quota".to_string()),
        ],
        "backup" => vec![RunEvent::Final("候选回复".to_string())],
        _ => vec![],
    });
    let app = setup_with_adapter(Some(factory)).await;
    let room_id = room_with_model(
        &app,
        "待审批",
        json!({ "model": "primary", "fallbacks": [{ "model": "backup" }] }),
    )
    .await;
    let run_id = trigger_run(&app, room_id, "待审批").await;
    let run = run_detail(&app, room_id, run_id).await;

    assert_eq!(run["status"], "failed");
    assert_eq!(run["failureKind"], "quota");
    let attempts = attempts(&run);
    assert_eq!(attempts.len(), 1);
    assert_eq!(attempts[0]["model"], "primary");
    assert_eq!(calls.lock().unwrap().as_slice(), ["primary".to_string()]);
}

#[tokio::test]
async fn tool_call_blocks_switch() {
    let (factory, calls) = scripted_factory(|model| match model {
        "primary" => vec![
            RunEvent::ToolStart {
                tool_call_id: "call-1".to_string(),
                name: "shell".to_string(),
                input: json!({ "command": "echo hi" }),
            },
            RunEvent::Error("HTTP 402 Payment Required: insufficient quota".to_string()),
        ],
        "backup" => vec![RunEvent::Final("候选回复".to_string())],
        _ => vec![],
    });
    let app = setup_with_adapter(Some(factory)).await;
    let room_id = room_with_model(
        &app,
        "工具后失败",
        json!({ "model": "primary", "fallbacks": [{ "model": "backup" }] }),
    )
    .await;
    let run_id = trigger_run(&app, room_id, "工具后失败").await;
    let run = run_detail(&app, room_id, run_id).await;

    assert_eq!(run["status"], "failed");
    assert_eq!(run["failureKind"], "quota");
    let attempts = attempts(&run);
    assert_eq!(attempts.len(), 1);
    assert_eq!(attempts[0]["model"], "primary");
    assert_eq!(calls.lock().unwrap().as_slice(), ["primary".to_string()]);
}

#[tokio::test]
async fn both_candidates_quota_stop_after_exactly_two_attempts() {
    let (factory, calls) = scripted_factory(|model| match model {
        "primary" => vec![RunEvent::Error(
            "HTTP 402 Payment Required: primary quota".to_string(),
        )],
        "backup" => vec![RunEvent::Error(
            "HTTP 402 Payment Required: backup quota".to_string(),
        )],
        _ => vec![],
    });
    let app = setup_with_adapter(Some(factory)).await;
    let room_id = room_with_model(
        &app,
        "全额度失败",
        json!({ "model": "primary", "fallbacks": [{ "model": "backup" }] }),
    )
    .await;
    let run_id = trigger_run(&app, room_id, "全额度失败").await;
    let run = run_detail(&app, room_id, run_id).await;

    assert_eq!(run["status"], "failed");
    assert_eq!(run["failureKind"], "quota");
    assert!(
        run["error"]
            .as_str()
            .unwrap()
            .contains("backup quota"),
        "终态错误应来自最后一次尝试：{}",
        run["error"]
    );
    let chain = attempts(&run);
    assert_eq!(chain.len(), 2);
    assert_eq!(chain[0]["model"], "primary");
    assert_eq!(chain[0]["failureKind"], "quota");
    assert_eq!(chain[1]["model"], "backup");
    assert_eq!(chain[1]["failureKind"], "quota");
    assert_eq!(
        calls.lock().unwrap().as_slice(),
        ["primary".to_string(), "backup".to_string()]
    );

    // 运行列表与详情返回同一尝试链。
    let runs = get(&app, &format!("/api/rooms/{room_id}/runs")).await;
    let listed = runs
        .body
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["id"] == run_id)
        .expect("列表中的运行");
    assert_eq!(attempts(listed), chain);
}

#[tokio::test]
async fn api_validates_fallbacks_and_keeps_config_unchanged() {
    let app = setup_with_adapter(None).await;
    let agent_id =
        create_agent_with_model(&app, "校验助手", json!({ "model": "primary" })).await;
    let invalid = [
        json!({ "model": "primary", "fallbacks": "backup" }),
        json!({ "model": "primary", "fallbacks": [{ "model": "  " }] }),
        json!({ "model": "primary", "fallbacks": [{ "model": "primary" }] }),
        json!({ "model": "primary", "fallbacks": [{ "model": "a" }, { "model": "b" }] }),
        json!({ "model": "primary", "fallbacks": [{ "model": "backup", "fallbacks": [] }] }),
    ];
    for payload in invalid {
        let response = patch(
            &app,
            &format!("/api/agents/{agent_id}"),
            json!({ "modelConfig": payload }),
        )
        .await;
        assert_eq!(response.status, StatusCode::BAD_REQUEST, "{:?}", response.body);
        assert_eq!(response.body["error"]["code"], "VALIDATION_FAILED");
    }

    let listed = get(&app, "/api/agents").await;
    let agent = listed
        .body
        .as_array()
        .unwrap()
        .iter()
        .find(|agent| agent["id"] == agent_id)
        .expect("智能体");
    assert_eq!(agent["modelConfig"], json!({ "model": "primary" }));

    let saved = patch(
        &app,
        &format!("/api/agents/{agent_id}"),
        json!({
            "modelConfig": {
                "model": "primary",
                "fallbacks": [{ "model": "backup", "reasoningLevel": "low" }]
            }
        }),
    )
    .await;
    assert_eq!(saved.status, StatusCode::OK, "{:?}", saved.body);
    let listed = get(&app, "/api/agents").await;
    let agent = listed
        .body
        .as_array()
        .unwrap()
        .iter()
        .find(|agent| agent["id"] == agent_id)
        .expect("智能体");
    assert_eq!(
        agent["modelConfig"]["fallbacks"],
        json!([{ "model": "backup", "reasoningLevel": "low" }])
    );
}

#[tokio::test]
async fn invalid_model_attempts_json_returns_internal_error() {
    let app = setup_with_adapter(None).await;
    let agent_id = create_agent_with_model(&app, "损坏链", json!({ "model": "primary" })).await;
    let room = create_room(&app, "损坏链房间", &[agent_id]).await;
    let room_id = room["id"].as_i64().unwrap();
    let inserted = sqlx::query(
        "INSERT INTO agent_runs (room_id, agent_id, status, prompt, created_at)
         VALUES (?, ?, 'succeeded', '旧运行', 1)",
    )
    .bind(room_id)
    .bind(agent_id)
    .execute(app.state.db.pool())
    .await
    .unwrap();
    let run_id = inserted.last_insert_rowid();
    sqlx::query("UPDATE agent_runs SET model_attempts_json = '{bad' WHERE id = ?")
        .bind(run_id)
        .execute(app.state.db.pool())
        .await
        .unwrap();

    let error = RunStore::new(app.state.db.clone())
        .get_by_id(run_id)
        .await
        .unwrap_err();
    assert_eq!(error.code, ErrorCode::InternalError);
}
