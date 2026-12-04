//! 「建议下一提示」端到端测试：假供应商 HTTP 服务 + 真实房间运行 + WS 事件。
//!
//! 覆盖正向（openai/anthropic）、关闭、失败运行与主持人运行四类路径；
//! 假服务记录请求体，用来锁定协议形状与密钥不外泄。


use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};
use crate::common::{create_agent, create_room, get, patch, post as post_json, setup_with_adapter};
use futures_util::StreamExt;
use moon_server::adapters::{AdapterFactory, EventStream, HarnessAdapter};
use moon_server::domain::agent::{Agent, HarnessKind};
use moon_server::domain::run_event::{RunEvent, RunInput};
use moon_server::error::AppError;
use moon_server::{build_app, AppState};
use serde_json::{json, Value};
use tokio_tungstenite::tungstenite::Message;

#[derive(Clone)]
struct FakeState {
    requests: Arc<Mutex<Vec<Value>>>,
    reply: String,
}

async fn fake_openai(
    State(state): State<FakeState>,
    Json(body): Json<Value>,
) -> Json<Value> {
    state.requests.lock().unwrap().push(body);
    Json(json!({
        "choices": [{ "message": { "content": state.reply } }]
    }))
}

async fn fake_anthropic(
    State(state): State<FakeState>,
    Json(body): Json<Value>,
) -> Json<Value> {
    state.requests.lock().unwrap().push(body);
    Json(json!({
        "content": [
            { "type": "thinking", "text": "忽略" },
            { "type": "text", "text": state.reply }
        ]
    }))
}

/// 启动假供应商；返回基址、请求记录与服务句柄。
async fn start_fake_provider(reply: &str) -> (String, Arc<Mutex<Vec<Value>>>, tokio::task::JoinHandle<()>) {
    let requests = Arc::new(Mutex::new(Vec::new()));
    let state = FakeState {
        requests: requests.clone(),
        reply: reply.to_string(),
    };
    let app = Router::new()
        .route("/v1/chat/completions", post(fake_openai))
        .route("/v1/messages", post(fake_anthropic))
        .with_state(state);
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .unwrap();
    let address = listener.local_addr().unwrap();
    let handle = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (format!("http://127.0.0.1:{}", address.port()), requests, handle)
}

#[derive(Clone)]
struct DelayedState {
    requests: Arc<Mutex<Vec<Value>>>,
    counter: Arc<AtomicUsize>,
    first_delay_ms: u64,
}

/// 第一次请求延迟返回，用来制造「旧运行建议晚到」的时序。
async fn delayed_openai(
    State(state): State<DelayedState>,
    Json(body): Json<Value>,
) -> Json<Value> {
    let index = state.counter.fetch_add(1, Ordering::SeqCst);
    state.requests.lock().unwrap().push(body);
    let text = if index == 0 {
        "第一条建议"
    } else {
        "第二条建议"
    };
    if index == 0 {
        tokio::time::sleep(Duration::from_millis(state.first_delay_ms)).await;
    }
    Json(json!({
        "choices": [{ "message": { "content": text } }]
    }))
}

/// 第一次请求延迟的假供应商；返回基址、请求记录与服务句柄。
async fn start_delayed_provider(
    first_delay_ms: u64,
) -> (String, Arc<Mutex<Vec<Value>>>, tokio::task::JoinHandle<()>) {
    let requests = Arc::new(Mutex::new(Vec::new()));
    let state = DelayedState {
        requests: requests.clone(),
        counter: Arc::new(AtomicUsize::new(0)),
        first_delay_ms,
    };
    let app = Router::new()
        .route("/v1/chat/completions", post(delayed_openai))
        .with_state(state);
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .unwrap();
    let address = listener.local_addr().unwrap();
    let handle = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (format!("http://127.0.0.1:{}", address.port()), requests, handle)
}

#[derive(Clone)]
struct BrokenState {
    requests: Arc<Mutex<Vec<Value>>>,
    mode: &'static str,
}

/// 供应商故意失败：HTTP 500 或返回非 JSON 文本。
async fn broken_openai(State(state): State<BrokenState>, Json(body): Json<Value>) -> Response {
    state.requests.lock().unwrap().push(body);
    if state.mode == "http_500" {
        (StatusCode::INTERNAL_SERVER_ERROR, "upstream exploded").into_response()
    } else {
        (StatusCode::OK, "not json at all").into_response()
    }
}

/// 启动失败供应商；返回基址、请求记录与服务句柄。
async fn start_broken_provider(
    mode: &'static str,
) -> (String, Arc<Mutex<Vec<Value>>>, tokio::task::JoinHandle<()>) {
    let requests = Arc::new(Mutex::new(Vec::new()));
    let state = BrokenState {
        requests: requests.clone(),
        mode,
    };
    let app = Router::new()
        .route("/v1/chat/completions", post(broken_openai))
        .with_state(state);
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .unwrap();
    let address = listener.local_addr().unwrap();
    let handle = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (format!("http://127.0.0.1:{}", address.port()), requests, handle)
}

#[derive(Clone)]
struct TrailingState {
    requests: Arc<Mutex<Vec<Value>>>,
    reply: String,
}

/// 非流式 JSON 正文后追加 `data: [DONE]`：部分 OpenAI 兼容 relay 的实际响应形态。
async fn trailing_openai(
    State(state): State<TrailingState>,
    Json(body): Json<Value>,
) -> Response {
    state.requests.lock().unwrap().push(body);
    let payload = json!({
        "choices": [{ "message": { "content": state.reply } }]
    });
    (StatusCode::OK, format!("{payload}data: [DONE]\n\n")).into_response()
}

/// 启动尾随 SSE 终止符的假供应商；返回基址、请求记录与服务句柄。
async fn start_trailing_provider(
    reply: &str,
) -> (String, Arc<Mutex<Vec<Value>>>, tokio::task::JoinHandle<()>) {
    let requests = Arc::new(Mutex::new(Vec::new()));
    let state = TrailingState {
        requests: requests.clone(),
        reply: reply.to_string(),
    };
    let app = Router::new()
        .route("/v1/chat/completions", post(trailing_openai))
        .with_state(state);
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .unwrap();
    let address = listener.local_addr().unwrap();
    let handle = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (format!("http://127.0.0.1:{}", address.port()), requests, handle)
}

async fn start_server(state: AppState) -> (String, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .unwrap();
    let address = listener.local_addr().unwrap();
    let handle = tokio::spawn(async move {
        let _ = axum::serve(listener, build_app(state)).await;
    });
    (format!("127.0.0.1:{}", address.port()), handle)
}

struct ScriptAdapter {
    events: Vec<RunEvent>,
}

impl HarnessAdapter for ScriptAdapter {
    fn kind(&self) -> HarnessKind {
        HarnessKind::Fake
    }

    fn run(&self, _input: RunInput) -> EventStream {
        Box::pin(tokio_stream::iter(
            self.events.clone().into_iter().map(Ok::<_, AppError>),
        ))
    }
}

fn factory(events: Vec<RunEvent>) -> AdapterFactory {
    Arc::new(move |_agent: &Agent| {
        Ok(Arc::new(ScriptAdapter {
            events: events.clone(),
        }) as Arc<dyn HarnessAdapter>)
    })
}

/// 失败适配器：流里直接给 Err。
fn failing_factory() -> AdapterFactory {
    Arc::new(|_agent: &Agent| {
        Ok(Arc::new(ScriptAdapter {
            events: vec![RunEvent::Error("模拟上游失败".to_string())],
        }) as Arc<dyn HarnessAdapter>)
    })
}

#[derive(Clone, Copy, Default)]
struct DelegationIds {
    moderator: i64,
    member: i64,
}

/// 委派场景：主持人聊天输出委派 JSON、轮次评审直接停止，成员正常完成。
struct DelegationAdapter {
    agent_id: i64,
    ids: Arc<Mutex<DelegationIds>>,
}

impl HarnessAdapter for DelegationAdapter {
    fn kind(&self) -> HarnessKind {
        HarnessKind::Fake
    }

    fn run(&self, input: RunInput) -> EventStream {
        let ids = *self.ids.lock().unwrap();
        let reply = if self.agent_id == ids.moderator {
            if input.prompt.contains("moon-round-review") {
                "```moon-round-review\n{\"decision\":\"stop\",\"reason\":\"已完成\",\"summary\":\"成员已完成工作。\"}\n```".to_string()
            } else if input.prompt.contains("请四选一") {
                format!(
                    "```moon-delegation\n{}\n```",
                    json!({
                        "summary": "安排本轮工作",
                        "assignments": [
                            {"agentId": ids.member, "instruction": "完成这项工作"}
                        ],
                    })
                )
            } else {
                "主持人普通回复".to_string()
            }
        } else {
            "成员完成工作".to_string()
        };
        Box::pin(tokio_stream::iter(vec![Ok(RunEvent::Final(reply))]))
    }
}

fn delegation_factory(ids: Arc<Mutex<DelegationIds>>) -> AdapterFactory {
    Arc::new(move |agent: &Agent| {
        Ok(Arc::new(DelegationAdapter {
            agent_id: agent.id,
            ids: Arc::clone(&ids),
        }) as Arc<dyn HarnessAdapter>)
    })
}

/// 读到 `stop` 返回 true 或超时为止；返回全部文本帧。
async fn collect_until<S>(
    socket: &mut S,
    stop: impl Fn(&Value) -> bool,
    timeout: Duration,
) -> Vec<Value>
where
    S: futures_util::Stream<
            Item = Result<Message, tokio_tungstenite::tungstenite::Error>,
        > + Unpin,
{
    let mut frames = Vec::new();
    let deadline = tokio::time::Instant::now() + timeout;
    while tokio::time::Instant::now() < deadline {
        let incoming =
            tokio::time::timeout(Duration::from_millis(300), socket.next()).await;
        let Some(Ok(Message::Text(text))) = incoming.ok().flatten() else {
            continue;
        };
        let frame: Value = serde_json::from_str(text.as_str()).unwrap();
        let done = stop(&frame);
        frames.push(frame);
        if done {
            break;
        }
    }
    frames
}

#[derive(Clone)]
struct OrchestrationState {
    ids: Arc<Mutex<DelegationIds>>,
    plans: Arc<Mutex<Vec<String>>>,
    plan_calls: Arc<AtomicUsize>,
}

/// 任务编排场景：主持人按计划序列输出 assign/done，成员完成分派工作。
struct OrchestrationAdapter {
    agent_id: i64,
    state: Arc<OrchestrationState>,
}

impl HarnessAdapter for OrchestrationAdapter {
    fn kind(&self) -> HarnessKind {
        HarnessKind::Fake
    }

    fn run(&self, input: RunInput) -> EventStream {
        let state = Arc::clone(&self.state);
        let agent_id = self.agent_id;
        Box::pin(futures_util::stream::once(async move {
            let ids = *state.ids.lock().unwrap();
            if agent_id == ids.moderator {
                if input
                    .prompt
                    .contains("assignments.agentId 必须严格使用下列 id")
                {
                    let call = state.plan_calls.fetch_add(1, Ordering::SeqCst);
                    let plans = state.plans.lock().unwrap();
                    return Ok(RunEvent::Final(plans[call.min(plans.len() - 1)].clone()));
                }
                return Ok(RunEvent::Final("主持人普通回复".to_string()));
            }
            Ok(RunEvent::Final("成员完成".to_string()))
        }))
    }
}

fn orchestration_factory(state: Arc<OrchestrationState>) -> AdapterFactory {
    Arc::new(move |agent: &Agent| {
        Ok(Arc::new(OrchestrationAdapter {
            agent_id: agent.id,
            state: Arc::clone(&state),
        }) as Arc<dyn HarnessAdapter>)
    })
}

async fn create_provider(app: &crate::common::TestApp, base_url: &str, protocol: &str) -> i64 {
    let created = post_json(
        app,
        "/api/api-providers",
        json!({
            "name": format!("建议供应商-{protocol}"),
            "protocol": protocol,
            "baseUrl": base_url,
            "apiKey": "secret-should-not-leak",
            "enabled": true,
            "models": [{ "id": "suggest-model", "name": "Suggest" }],
        }),
    )
    .await;
    assert_eq!(created.status, 201, "{:?}", created.body);
    created.body["id"].as_i64().expect("provider id")
}

async fn enable_suggestion(app: &crate::common::TestApp, provider_id: i64) {
    let response = patch(
        app,
        "/api/settings",
        json!({
            "suggestNextPromptEnabled": true,
            "suggestNextPromptProviderId": provider_id,
            "suggestNextPromptModelId": "suggest-model",
        }),
    )
    .await;
    assert_eq!(response.status, 200, "{:?}", response.body);
}

#[tokio::test]
async fn successful_openai_run_emits_suggestion_and_serves_it() {
    let reply = "补充一条回归测试并运行全量后端测试";
    let (base_url, requests, fake) = start_fake_provider(reply).await;
    let app = setup_with_adapter(Some(factory(vec![
        RunEvent::TextDelta("好的".to_string()),
        RunEvent::Final("已经完成检查".to_string()),
    ])))
    .await;
    let provider_id = create_provider(&app, &base_url, "openai").await;
    enable_suggestion(&app, provider_id).await;
    let agent = create_agent(&app, "建议成员").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let room = create_room(&app, "建议房间", &[agent_id]).await;
    let room_id = room["id"].as_i64().unwrap();

    let (address, server) = start_server(app.state.clone()).await;
    let (mut socket, _) = tokio_tungstenite::connect_async(format!(
        "ws://{address}/ws?roomId={room_id}"
    ))
    .await
    .expect("connect ws");

    let sent = post_json(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "@建议成员 检查一下" }),
    )
    .await;
    assert_eq!(sent.status, 202, "{:?}", sent.body);

    let frames = collect_until(
        &mut socket,
        |frame| frame["type"] == "suggestion_updated",
        Duration::from_secs(10),
    )
    .await;
    let suggestion = frames
        .iter()
        .find(|frame| frame["type"] == "suggestion_updated")
        .expect("应收到 suggestion_updated");
    assert_eq!(suggestion["roomId"], room_id);
    assert_eq!(suggestion["suggestion"]["text"], reply);
    assert!(suggestion["suggestion"]["runId"].as_i64().is_some());
    assert_eq!(suggestion["suggestion"]["roomId"], room_id);

    let fetched = get(&app, &format!("/api/rooms/{room_id}/suggestion")).await;
    assert_eq!(fetched.status, 200, "{:?}", fetched.body);
    assert_eq!(fetched.body["suggestion"]["text"], reply);
    assert_eq!(
        fetched.body["suggestion"]["runId"],
        suggestion["suggestion"]["runId"]
    );

    let captured = requests.lock().unwrap().clone();
    assert_eq!(captured.len(), 1, "应只调用一次假供应商");
    assert_eq!(captured[0]["model"], "suggest-model");
    assert!(captured[0]["messages"].as_array().is_some_and(|items| !items.is_empty()));
    assert!(
        !captured[0].to_string().contains("secret-should-not-leak"),
        "请求体不应包含 API Key"
    );

    server.abort();
    fake.abort();
}

#[tokio::test]
async fn trailing_sse_terminator_still_yields_suggestion() {
    let reply = "补充一条尾随终止符的回归测试";
    let (base_url, requests, fake) = start_trailing_provider(reply).await;
    let app = setup_with_adapter(Some(factory(vec![RunEvent::Final(
        "完成".to_string(),
    )])))
    .await;
    let provider_id = create_provider(&app, &base_url, "openai").await;
    enable_suggestion(&app, provider_id).await;
    let agent = create_agent(&app, "建议成员").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let room = create_room(&app, "尾随终止符房间", &[agent_id]).await;
    let room_id = room["id"].as_i64().unwrap();

    let (address, server) = start_server(app.state.clone()).await;
    let (mut socket, _) = tokio_tungstenite::connect_async(format!(
        "ws://{address}/ws?roomId={room_id}"
    ))
    .await
    .expect("connect ws");

    let sent = post_json(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "@建议成员 检查一下" }),
    )
    .await;
    assert_eq!(sent.status, 202, "{:?}", sent.body);

    let frames = collect_until(
        &mut socket,
        |frame| frame["type"] == "suggestion_updated",
        Duration::from_secs(10),
    )
    .await;
    let suggestion = frames
        .iter()
        .find(|frame| frame["type"] == "suggestion_updated")
        .expect("尾随 data: [DONE] 时仍应收到 suggestion_updated");
    assert_eq!(suggestion["suggestion"]["text"], reply);

    let fetched = get(&app, &format!("/api/rooms/{room_id}/suggestion")).await;
    assert_eq!(fetched.status, 200, "{:?}", fetched.body);
    assert_eq!(fetched.body["suggestion"]["text"], reply);
    assert_eq!(
        fetched.body["suggestion"]["runId"],
        suggestion["suggestion"]["runId"]
    );
    assert_eq!(requests.lock().unwrap().len(), 1, "应只调用一次假供应商");

    server.abort();
    fake.abort();
}

#[tokio::test]
async fn anthropic_protocol_uses_messages_endpoint() {
    let reply = "继续完善规范文档";
    let (base_url, requests, fake) = start_fake_provider(reply).await;
    let app = setup_with_adapter(Some(factory(vec![RunEvent::Final(
        "完成".to_string(),
    )])))
    .await;
    let provider_id = create_provider(&app, &base_url, "anthropic").await;
    enable_suggestion(&app, provider_id).await;
    let agent = create_agent(&app, "建议成员").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let room = create_room(&app, "建议房间", &[agent_id]).await;
    let room_id = room["id"].as_i64().unwrap();
    let (address, server) = start_server(app.state.clone()).await;
    let (mut socket, _) = tokio_tungstenite::connect_async(format!(
        "ws://{address}/ws?roomId={room_id}"
    ))
    .await
    .expect("connect ws");

    post_json(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "@建议成员 继续" }),
    )
    .await;

    let frames = collect_until(
        &mut socket,
        |frame| frame["type"] == "suggestion_updated",
        Duration::from_secs(10),
    )
    .await;
    assert!(
        frames
            .iter()
            .any(|frame| frame["type"] == "suggestion_updated"
                && frame["suggestion"]["text"] == reply),
        "Anthropic 协议也应生成建议：{frames:?}"
    );
    let captured = requests.lock().unwrap().clone();
    assert_eq!(captured.len(), 1);
    assert_eq!(captured[0]["system"].as_str().is_some(), true);
    assert!(captured[0]["messages"][0]["role"] == "user");

    server.abort();
    fake.abort();
}

#[tokio::test]
async fn disabled_suggestion_skips_provider_calls() {
    let (base_url, requests, fake) = start_fake_provider("不应出现").await;
    let app = setup_with_adapter(Some(factory(vec![RunEvent::Final(
        "完成".to_string(),
    )])))
    .await;
    let agent = create_agent(&app, "建议成员").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let room = create_room(&app, "建议房间", &[agent_id]).await;
    let room_id = room["id"].as_i64().unwrap();
    // 供应商存在但开关保持默认关闭。
    let provider_id = create_provider(&app, &base_url, "openai").await;
    assert!(provider_id > 0);

    let (address, server) = start_server(app.state.clone()).await;
    let (mut socket, _) = tokio_tungstenite::connect_async(format!(
        "ws://{address}/ws?roomId={room_id}"
    ))
    .await
    .expect("connect ws");
    post_json(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "@建议成员 你好" }),
    )
    .await;

    let frames = collect_until(
        &mut socket,
        |frame| {
            frame["type"] == "message_final" && frame["message"]["senderType"] == "agent"
        },
        Duration::from_secs(5),
    )
    .await;
    assert!(frames.iter().any(|frame| frame["type"] == "message_final"));
    // 给异步生成留出时间窗口，确认不会偷偷调用供应商。
    tokio::time::sleep(Duration::from_millis(800)).await;
    assert!(requests.lock().unwrap().is_empty(), "关闭时不应请求供应商");
    let fetched = get(&app, &format!("/api/rooms/{room_id}/suggestion")).await;
    assert_eq!(fetched.status, 200);
    assert_eq!(fetched.body["suggestion"], Value::Null);

    server.abort();
    fake.abort();
}

#[tokio::test]
async fn failed_run_does_not_generate_suggestion() {
    let (base_url, requests, fake) = start_fake_provider("不应出现").await;
    let app = setup_with_adapter(Some(failing_factory())).await;
    let provider_id = create_provider(&app, &base_url, "openai").await;
    enable_suggestion(&app, provider_id).await;
    let agent = create_agent(&app, "失败成员").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let room = create_room(&app, "失败房间", &[agent_id]).await;
    let room_id = room["id"].as_i64().unwrap();

    let (address, server) = start_server(app.state.clone()).await;
    let (mut socket, _) = tokio_tungstenite::connect_async(format!(
        "ws://{address}/ws?roomId={room_id}"
    ))
    .await
    .expect("connect ws");
    post_json(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "@失败成员 试试" }),
    )
    .await;

    let frames = collect_until(
        &mut socket,
        |frame| {
            frame["type"] == "message_final" && frame["message"]["senderType"] == "agent"
        },
        Duration::from_secs(5),
    )
    .await;
    assert!(
        frames
            .iter()
            .any(|frame| frame["type"] == "message_final"
                && frame["message"]["status"] == "failed"),
        "失败终态应广播：{frames:?}"
    );
    tokio::time::sleep(Duration::from_millis(800)).await;
    assert!(requests.lock().unwrap().is_empty(), "失败运行不应生成建议");
    let fetched = get(&app, &format!("/api/rooms/{room_id}/suggestion")).await;
    assert_eq!(fetched.body["suggestion"], Value::Null);

    server.abort();
    fake.abort();
}

#[tokio::test]
async fn disabling_provider_after_enabling_stops_generation() {
    let (base_url, requests, fake) = start_fake_provider("不应出现").await;
    let app = setup_with_adapter(Some(factory(vec![RunEvent::Final(
        "完成".to_string(),
    )])))
    .await;
    let provider_id = create_provider(&app, &base_url, "openai").await;
    enable_suggestion(&app, provider_id).await;
    // 开启之后把供应商停用：设置仍指向它，但生成阶段必须跳过。
    let disabled = patch(
        &app,
        &format!("/api/api-providers/{provider_id}"),
        json!({ "enabled": false }),
    )
    .await;
    assert_eq!(disabled.status, 200, "{:?}", disabled.body);

    let agent = create_agent(&app, "建议成员").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let room = create_room(&app, "停用供应商房间", &[agent_id]).await;
    let room_id = room["id"].as_i64().unwrap();
    let (address, server) = start_server(app.state.clone()).await;
    let (mut socket, _) = tokio_tungstenite::connect_async(format!(
        "ws://{address}/ws?roomId={room_id}"
    ))
    .await
    .expect("connect ws");
    post_json(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "@建议成员 你好" }),
    )
    .await;

    let frames = collect_until(
        &mut socket,
        |frame| {
            frame["type"] == "message_final" && frame["message"]["senderType"] == "agent"
        },
        Duration::from_secs(5),
    )
    .await;
    assert!(frames.iter().any(|frame| frame["type"] == "message_final"));
    tokio::time::sleep(Duration::from_millis(800)).await;
    assert!(
        requests.lock().unwrap().is_empty(),
        "停用供应商后不应请求模型"
    );
    let fetched = get(&app, &format!("/api/rooms/{room_id}/suggestion")).await;
    assert_eq!(fetched.body["suggestion"], Value::Null);

    server.abort();
    fake.abort();
}

#[tokio::test]
async fn moderator_room_run_skips_suggestion() {
    let (base_url, requests, fake) = start_fake_provider("不应出现").await;
    let app = setup_with_adapter(Some(factory(vec![RunEvent::Final(
        "收到，我来处理。".to_string(),
    )])))
    .await;
    let provider_id = create_provider(&app, &base_url, "openai").await;
    enable_suggestion(&app, provider_id).await;
    let agent = create_agent(&app, "普通成员").await;
    let agent_id = agent["id"].as_i64().unwrap();
    // 主持人模式：没有 @ 也由内置主持人接管，属于本任务要排除的运行。
    let room = post_json(
        &app,
        "/api/rooms",
        json!({
            "name": "主持人建议房间",
            "workspaceDir": crate::common::workspace(&app),
            "memberIds": [agent_id],
            "noMentionMode": "moderator",
        }),
    )
    .await;
    assert_eq!(room.status, 201, "{:?}", room.body);
    let room_id = room.body["id"].as_i64().unwrap();

    let (address, server) = start_server(app.state.clone()).await;
    let (mut socket, _) = tokio_tungstenite::connect_async(format!(
        "ws://{address}/ws?roomId={room_id}"
    ))
    .await
    .expect("connect ws");
    post_json(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "帮我看看" }),
    )
    .await;

    let frames = collect_until(
        &mut socket,
        |frame| {
            frame["type"] == "message_final" && frame["message"]["senderType"] == "agent"
        },
        Duration::from_secs(8),
    )
    .await;
    assert!(
        frames.iter().any(|frame| frame["type"] == "message_final"),
        "主持人运行应有终态：{frames:?}"
    );
    tokio::time::sleep(Duration::from_millis(800)).await;
    assert!(
        requests.lock().unwrap().is_empty(),
        "主持人运行不应生成建议"
    );

    server.abort();
    fake.abort();
}

#[tokio::test]
async fn collaboration_member_runs_skip_suggestion() {
    let (base_url, requests, fake) = start_fake_provider("不应出现").await;
    let ids = Arc::new(Mutex::new(DelegationIds::default()));
    let app = setup_with_adapter(Some(delegation_factory(Arc::clone(&ids)))).await;
    let provider_id = create_provider(&app, &base_url, "openai").await;
    enable_suggestion(&app, provider_id).await;
    let agent = create_agent(&app, "协作成员").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let moderator_id = crate::common::builtin_moderator_id(&app).await;
    *ids.lock().unwrap() = DelegationIds {
        moderator: moderator_id,
        member: agent_id,
    };
    // 主持人房间：成员 assignment 运行带 collaboration 标记，属于要排除的批次。
    let room = post_json(
        &app,
        "/api/rooms",
        json!({
            "name": "协作建议房间",
            "workspaceDir": crate::common::workspace(&app),
            "memberIds": [agent_id],
            "noMentionMode": "moderator",
        }),
    )
    .await;
    assert_eq!(room.status, 201, "{:?}", room.body);
    let room_id = room.body["id"].as_i64().unwrap();

    let (address, server) = start_server(app.state.clone()).await;
    let (mut socket, _) = tokio_tungstenite::connect_async(format!(
        "ws://{address}/ws?roomId={room_id}"
    ))
    .await
    .expect("connect ws");
    post_json(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "请安排成员完成工作" }),
    )
    .await;

    // 等委派批次结束；期间成员 assignment 运行都成功终态。
    let mut completed = false;
    for _ in 0..400 {
        let latest = get(&app, &format!("/api/rooms/{room_id}/collaborations/latest")).await;
        assert_eq!(latest.status, 200, "{:?}", latest.body);
        if !latest.body.is_null() && latest.body["status"] == "completed" {
            completed = true;
            break;
        }
        if !latest.body.is_null() && latest.body["awaitingStep"] == true {
            let batch_id = latest.body["id"].as_i64().unwrap();
            let continued = post_json(
                &app,
                &format!("/api/rooms/{room_id}/collaborations/{batch_id}/continue"),
                Value::Null,
            )
            .await;
            assert_eq!(continued.status, 200, "{:?}", continued.body);
        }
        tokio::time::sleep(Duration::from_millis(15)).await;
    }
    assert!(completed, "委派批次应完成");
    // 批次收尾后仍有异步窗口：等生成器若被错误触发也能观察到请求。
    tokio::time::sleep(Duration::from_millis(800)).await;
    assert!(
        requests.lock().unwrap().is_empty(),
        "协作批次运行不应生成建议"
    );
    let fetched = get(&app, &format!("/api/rooms/{room_id}/suggestion")).await;
    assert_eq!(fetched.body["suggestion"], Value::Null);
    // 会话里不应出现 suggestion_updated；收集已到达的帧即可（批次已结束）。
    let frames = collect_until(&mut socket, |_| false, Duration::from_millis(200)).await;
    assert!(
        !frames.iter().any(|frame| frame["type"] == "suggestion_updated"),
        "不应广播建议：{frames:?}"
    );

    server.abort();
    fake.abort();
}

#[tokio::test]
async fn late_suggestion_from_older_run_does_not_override() {
    let (base_url, requests, fake) = start_delayed_provider(1_200).await;
    let app = setup_with_adapter(Some(factory(vec![RunEvent::Final(
        "完成".to_string(),
    )])))
    .await;
    let provider_id = create_provider(&app, &base_url, "openai").await;
    enable_suggestion(&app, provider_id).await;
    let agent = create_agent(&app, "建议成员").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let room = create_room(&app, "乱序建议房间", &[agent_id]).await;
    let room_id = room["id"].as_i64().unwrap();
    let (address, server) = start_server(app.state.clone()).await;
    let (mut socket, _) = tokio_tungstenite::connect_async(format!(
        "ws://{address}/ws?roomId={room_id}"
    ))
    .await
    .expect("connect ws");

    // 第一次运行的建议会延迟 1.2s 返回；第二次运行的生成立即返回。
    post_json(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "@建议成员 第一次" }),
    )
    .await;
    collect_until(
        &mut socket,
        |frame| {
            frame["type"] == "message_final"
                && frame["message"]["senderType"] == "agent"
                && frame["message"]["status"] == "final"
        },
        Duration::from_secs(5),
    )
    .await;
    post_json(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "@建议成员 第二次" }),
    )
    .await;
    let frames = collect_until(
        &mut socket,
        |frame| frame["type"] == "suggestion_updated",
        Duration::from_secs(5),
    )
    .await;
    assert!(
        frames.iter().any(|frame| frame["type"] == "suggestion_updated"
            && frame["suggestion"]["text"] == "第二条建议"),
        "第二次运行应推送新建议：{frames:?}"
    );

    // 等旧建议的延迟响应返回；守卫必须丢弃它。
    tokio::time::sleep(Duration::from_millis(1_600)).await;
    let fetched = get(&app, &format!("/api/rooms/{room_id}/suggestion")).await;
    assert_eq!(fetched.body["suggestion"]["text"], "第二条建议");
    assert_eq!(requests.lock().unwrap().len(), 2, "两次运行各生成一次");

    server.abort();
    fake.abort();
}

#[tokio::test]
async fn suggestion_endpoint_returns_404_for_missing_room() {
    let app = setup_with_adapter(None).await;
    let fetched = get(&app, "/api/rooms/9999/suggestion").await;
    assert_eq!(fetched.status, 404, "{:?}", fetched.body);
}

#[tokio::test]
async fn workflow_agent_steps_skip_suggestion() {
    let (base_url, requests, fake) = start_fake_provider("不应出现").await;
    let app = setup_with_adapter(Some(factory(vec![RunEvent::Final(
        "完成".to_string(),
    )])))
    .await;
    let provider_id = create_provider(&app, &base_url, "openai").await;
    enable_suggestion(&app, provider_id).await;
    let agent = create_agent(&app, "工作流成员").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let room = create_room(&app, "工作流建议房间", &[agent_id]).await;
    let room_id = room["id"].as_i64().unwrap();
    // 脚本化工作流的 agent() 步骤以 skip_room_context 运行，属于自动化路径。
    let dir = app.dir.path().join("workflows");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("suggest.js"),
        "workflow(\"suggest\", { version: 1 }, function (payload, run) {\n  \
         const reply = agent(\"ask\", { brief: \"请回答\" });\n  \
         return { reply: reply.value };\n});\n",
    )
    .unwrap();

    let started = post_json(
        &app,
        "/api/workflows/suggest/runs",
        json!({ "roomId": room_id }),
    )
    .await;
    assert_eq!(started.status, 201, "{:?}", started.body);
    let run_id = started.body["id"].as_i64().unwrap();
    let mut completed = false;
    for _ in 0..250 {
        let detail = get(&app, &format!("/api/workflows/runs/{run_id}")).await;
        assert_eq!(detail.status, 200, "{:?}", detail.body);
        if detail.body["run"]["status"] == "completed" {
            completed = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(completed, "工作流应在超时前完成");
    tokio::time::sleep(Duration::from_millis(800)).await;
    assert!(
        requests.lock().unwrap().is_empty(),
        "工作流 agent() 步骤不应生成建议"
    );
    let fetched = get(&app, &format!("/api/rooms/{room_id}/suggestion")).await;
    assert_eq!(fetched.body["suggestion"], Value::Null);

    fake.abort();
}

async fn generation_failure_degrades_silently(mode: &'static str) {
    let (base_url, requests, fake) = start_broken_provider(mode).await;
    let app = setup_with_adapter(Some(factory(vec![RunEvent::Final(
        "完成".to_string(),
    )])))
    .await;
    let provider_id = create_provider(&app, &base_url, "openai").await;
    enable_suggestion(&app, provider_id).await;
    let agent = create_agent(&app, "降级成员").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let room = create_room(&app, "降级建议房间", &[agent_id]).await;
    let room_id = room["id"].as_i64().unwrap();
    let (address, server) = start_server(app.state.clone()).await;
    let (mut socket, _) = tokio_tungstenite::connect_async(format!(
        "ws://{address}/ws?roomId={room_id}"
    ))
    .await
    .expect("connect ws");

    post_json(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "@降级成员 你好" }),
    )
    .await;
    let frames = collect_until(
        &mut socket,
        |frame| {
            frame["type"] == "message_final"
                && frame["message"]["senderType"] == "agent"
                && frame["message"]["status"] == "final"
        },
        Duration::from_secs(5),
    )
    .await;
    assert!(
        frames.iter().any(|frame| frame["type"] == "message_final"
            && frame["message"]["status"] == "final"),
        "建议生成失败不能影响运行终态：{frames:?}"
    );
    // 给异步生成留出完整窗口：任何用户可见的错误广播都会被收集到。
    let later = collect_until(&mut socket, |_| false, Duration::from_millis(800)).await;
    assert!(
        !later
            .iter()
            .any(|frame| frame["type"] == "suggestion_updated"),
        "生成失败不应广播建议：{later:?}"
    );
    assert_eq!(
        requests.lock().unwrap().len(),
        1,
        "应尝试生成一次（失败后不重试）"
    );
    let fetched = get(&app, &format!("/api/rooms/{room_id}/suggestion")).await;
    assert_eq!(fetched.status, 200);
    assert_eq!(fetched.body["suggestion"], Value::Null);

    server.abort();
    fake.abort();
}

#[tokio::test]
async fn provider_http_error_degrades_without_user_visible_effect() {
    generation_failure_degrades_silently("http_500").await;
}

#[tokio::test]
async fn malformed_provider_response_degrades_without_user_visible_effect() {
    generation_failure_degrades_silently("malformed").await;
}

#[tokio::test]
async fn task_orchestration_runs_skip_suggestion() {
    let (base_url, requests, fake) = start_fake_provider("不应出现").await;
    let ids = Arc::new(Mutex::new(DelegationIds::default()));
    let plans = Arc::new(Mutex::new(Vec::<String>::new()));
    let plan_calls = Arc::new(AtomicUsize::new(0));
    let app = setup_with_adapter(Some(orchestration_factory(Arc::new(
        OrchestrationState {
            ids: Arc::clone(&ids),
            plans: Arc::clone(&plans),
            plan_calls: Arc::clone(&plan_calls),
        },
    ))))
    .await;
    let provider_id = create_provider(&app, &base_url, "openai").await;
    enable_suggestion(&app, provider_id).await;
    let agent = create_agent(&app, "任务成员").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let moderator_id = crate::common::builtin_moderator_id(&app).await;
    *ids.lock().unwrap() = DelegationIds {
        moderator: moderator_id,
        member: agent_id,
    };
    let room = post_json(
        &app,
        "/api/rooms",
        json!({
            "name": "任务编排建议房间",
            "workspaceDir": crate::common::workspace(&app),
            "memberIds": [agent_id],
            "noMentionMode": "moderator",
        }),
    )
    .await;
    assert_eq!(room.status, 201, "{:?}", room.body);
    let room_id = room.body["id"].as_i64().unwrap();
    let task = post_json(
        &app,
        &format!("/api/rooms/{room_id}/tasks"),
        json!({
            "title": "任务编排建议",
            "description": "端到端编排测试任务",
            "plan": {
                "goal": "完成可核对的功能",
                "acceptanceCriteria": ["AC-001 功能可用"],
                "verification": ["cargo test"],
                "scope": ["server-rs"]
            }
        }),
    )
    .await;
    assert_eq!(task.status, 201, "{:?}", task.body);
    let task_id = task.body["id"].as_i64().unwrap();
    *plans.lock().unwrap() = vec![
        json!({
            "type": "assign",
            "assignments": [{
                "agentId": agent_id,
                "instruction": "实现功能",
                "kind": "work",
                "expectedOutput": "可核对产出",
                "acceptanceCriteria": ["AC-001"],
            }]
        })
        .to_string(),
        json!({
            "type": "assign",
            "assignments": [{
                "agentId": agent_id,
                "instruction": "复核功能",
                "kind": "review",
                "expectedOutput": "可核对产出",
                "acceptanceCriteria": ["AC-001"],
            }]
        })
        .to_string(),
        json!({
            "type": "done",
            "summary": "已完成",
            "verification": ["cargo test"],
        })
        .to_string(),
    ];

    let activated = post_json(
        &app,
        &format!("/api/tasks/{task_id}/activate"),
        Value::Null,
    )
    .await;
    assert_eq!(activated.status, 202, "{:?}", activated.body);
    // 编排完成后的终态是 review（等待人工验收）。
    let mut finished = false;
    for _ in 0..400 {
        let list = get(&app, &format!("/api/rooms/{room_id}/tasks")).await;
        assert_eq!(list.status, 200, "{:?}", list.body);
        if list.body.as_array().is_some_and(|items| {
            items
                .iter()
                .any(|item| item["id"] == task_id && item["status"] == "review")
        }) {
            finished = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(15)).await;
    }
    if !finished {
        let list = get(&app, &format!("/api/rooms/{room_id}/tasks")).await;
        let messages = get(&app, &format!("/api/rooms/{room_id}/messages")).await;
        panic!("任务编排应进入 review：tasks={:?} messages={:?}", list.body, messages.body);
    }
    tokio::time::sleep(Duration::from_millis(800)).await;
    assert!(
        requests.lock().unwrap().is_empty(),
        "任务编排成员运行不应生成建议"
    );
    let fetched = get(&app, &format!("/api/rooms/{room_id}/suggestion")).await;
    assert_eq!(fetched.body["suggestion"], Value::Null);

    fake.abort();
}
