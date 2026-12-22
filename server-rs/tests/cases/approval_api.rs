//! 服务层审批契约：待审批查询、人工应答、运行结束清理与 WS 广播。


use std::sync::Arc;
use std::time::Duration;

use axum::http::StatusCode;
use crate::common::{create_agent, create_room, get, patch, post, setup_with_adapter, TestApp};
use futures_util::StreamExt;
use moon_server::adapters::{AdapterFactory, EventStream, HarnessAdapter};
use moon_server::db::Db;
use moon_server::domain::agent::{Agent, HarnessKind};
use moon_server::domain::interaction::{
    default_expires_at, InteractionBroker, InteractionDecision, InteractionKind, InteractionOption,
    InteractionRequest,
};
use moon_server::domain::run_event::{RunEvent, RunInput};
use moon_server::error::AppError;
use moon_server::{build_app, AppState, AppStateOptions};
use serde_json::{json, Value};
use tokio_tungstenite::tungstenite::Message;

fn pending_request() -> InteractionRequest {
    InteractionRequest {
        id: "perm-api".to_string(),
        kind: InteractionKind::Permission,
        title: "Bash 请求授权".to_string(),
        detail: Some("风险等级：high\n原因：需要执行命令".to_string()),
        options: vec![
            InteractionOption {
                id: "allow_once".to_string(),
                label: "允许一次".to_string(),
                description: None,
                kind: "allow_once".to_string(),
            },
            InteractionOption {
                id: "deny".to_string(),
                label: "拒绝".to_string(),
                description: None,
                kind: "deny".to_string(),
            },
        ],
        expires_at: default_expires_at(),
    }
}

/// 发一次审批并等待 HTTP 应答；没有 broker 时直接返回最终文本。
struct ApprovalAdapter;

impl HarnessAdapter for ApprovalAdapter {
    fn kind(&self) -> HarnessKind {
        HarnessKind::Fake
    }

    fn run(&self, _input: RunInput) -> EventStream {
        Box::pin(futures_util::stream::iter(vec![Ok(RunEvent::Final(
            "无需审批".to_string(),
        ))]))
    }

    fn run_with_interactions(
        &self,
        _input: RunInput,
        interactions: Option<Arc<dyn InteractionBroker>>,
        _cancel: Option<Arc<std::sync::atomic::AtomicBool>>,
    ) -> EventStream {
        let broker = interactions.expect("服务层必须为运行注入 broker");
        let request = pending_request();
        let waiting = request.clone();
        Box::pin(
            futures_util::stream::iter(vec![Ok::<_, AppError>(RunEvent::InteractionRequested {
                request,
            })])
            .chain(
                futures_util::stream::once(async move {
                    let decision = broker.request(waiting).await?;
                    let outcome = match &decision {
                        InteractionDecision::Selected { option_id } => {
                            format!("已允许：{option_id}")
                        }
                        InteractionDecision::Cancelled => "审批已取消".to_string(),
                        InteractionDecision::Declined => "审批被拒绝".to_string(),
                        InteractionDecision::Answered { text } => text.clone(),
                    };
                    Ok(vec![
                        RunEvent::InteractionResolved {
                            interaction_id: "perm-api".to_string(),
                            decision,
                        },
                        RunEvent::Final(outcome),
                    ])
                })
                .flat_map(|result: Result<Vec<RunEvent>, AppError>| {
                    let items: Vec<Result<RunEvent, AppError>> = match result {
                        Ok(items) => items.into_iter().map(Ok).collect(),
                        Err(error) => vec![Err(error)],
                    };
                    futures_util::stream::iter(items)
                }),
            ),
        )
    }
}

fn factory() -> AdapterFactory {
    Arc::new(move |_agent: &Agent| Ok(Arc::new(ApprovalAdapter) as Arc<dyn HarnessAdapter>))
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

async fn wait_for_run(app: &TestApp, room_id: i64) -> i64 {
    for _ in 0..250 {
        let response = get(app, &format!("/api/rooms/{room_id}/runs")).await;
        assert_eq!(response.status, StatusCode::OK);
        if let Some(run) = response.body.as_array().and_then(|runs| runs.first()) {
            if let Some(id) = run["id"].as_i64() {
                return id;
            }
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("等待运行出现超时");
}

async fn wait_for_interactions(app: &TestApp, room_id: i64, run_id: i64) -> Vec<Value> {
    for _ in 0..250 {
        let response = get(
            app,
            &format!("/api/rooms/{room_id}/runs/{run_id}/interactions"),
        )
        .await;
        assert_eq!(response.status, StatusCode::OK);
        let items = response.body.as_array().cloned().unwrap_or_default();
        if !items.is_empty() {
            return items;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("等待待审批超时");
}

async fn wait_for_run_final(app: &TestApp, room_id: i64, run_id: i64) -> Value {
    for _ in 0..400 {
        let response = get(app, &format!("/api/rooms/{room_id}/runs/{run_id}")).await;
        assert_eq!(response.status, StatusCode::OK);
        if response.body["run"]["status"] != "running" {
            return response.body;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("等待运行结束超时");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn approval_api_lists_and_resolves_pending() {
    let app = setup_with_adapter(Some(factory())).await;
    let agent = create_agent(&app, "审批成员").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let room = create_room(&app, "审批房", &[agent_id]).await;
    let room_id = room["id"].as_i64().unwrap();

    let (address, server) = start_server(app.state.clone()).await;
    let url = format!("ws://{address}/ws?roomId={room_id}");
    let (mut socket, _) = tokio_tungstenite::connect_async(url)
        .await
        .expect("connect ws");

    let accepted = post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "@审批成员 请执行命令" }),
    )
    .await;
    assert_eq!(accepted.status, StatusCode::ACCEPTED, "{:?}", accepted.body);

    let run_id = wait_for_run(&app, room_id).await;
    let pending = wait_for_interactions(&app, room_id, run_id).await;
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0]["id"], "perm-api");
    assert_eq!(pending[0]["title"], "Bash 请求授权");
    assert_eq!(pending[0]["options"][0]["id"], "allow_once");
    assert!(pending[0]["expiresAt"].as_i64().unwrap() > 0);

    let resolved = post(
        &app,
        &format!("/api/rooms/{room_id}/runs/{run_id}/interactions"),
        json!({ "interactionId": "perm-api", "action": "select", "optionId": "allow_once" }),
    )
    .await;
    assert_eq!(resolved.status, StatusCode::OK, "{:?}", resolved.body);
    assert_eq!(resolved.body["decision"]["type"], "selected");
    assert_eq!(resolved.body["decision"]["optionId"], "allow_once");

    let detail = wait_for_run_final(&app, room_id, run_id).await;
    let activities = detail["activities"].as_array().cloned().unwrap_or_default();
    assert!(
        activities
            .iter()
            .any(|activity| activity["kind"] == "approval"
                && activity["title"] == "Bash 请求授权"),
        "运行详情应记录审批请求：{activities:?}"
    );
    assert!(
        activities
            .iter()
            .any(|activity| activity["kind"] == "approval"
                && activity["detail"]
                    .as_str()
                    .unwrap_or_default()
                    .contains("允许一次")),
        "运行详情应记录审批结果：{activities:?}"
    );

    let after = get(
        &app,
        &format!("/api/rooms/{room_id}/runs/{run_id}/interactions"),
    )
    .await;
    assert_eq!(after.status, StatusCode::OK);
    assert!(
        after.body.as_array().map(Vec::is_empty).unwrap_or(false),
        "应答后不应再有待审批：{:?}",
        after.body
    );

    // WS 应收到请求与结果各一次；多余帧（消息/活动）忽略。
    let mut requested = 0;
    let mut resolved_frames = 0;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while tokio::time::Instant::now() < deadline && (requested == 0 || resolved_frames == 0) {
        let incoming = tokio::time::timeout(Duration::from_millis(500), socket.next()).await;
        let Some(Ok(Message::Text(text))) = incoming.ok().flatten() else {
            continue;
        };
        let event: Value = serde_json::from_str(text.as_str()).unwrap();
        match event["type"].as_str() {
            Some("interaction_requested") => {
                requested += 1;
                assert_eq!(event["runId"], run_id);
                assert_eq!(event["request"]["id"], "perm-api");
            }
            Some("interaction_resolved") => {
                resolved_frames += 1;
                assert_eq!(event["runId"], run_id);
                assert_eq!(event["interactionId"], "perm-api");
                assert_eq!(event["decision"]["optionId"], "allow_once");
            }
            _ => {}
        }
    }
    assert_eq!(requested, 1, "请求事件应恰好广播一次");
    assert_eq!(resolved_frames, 1, "结果事件应恰好广播一次");
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn approval_api_rejects_late_or_unknown_response() {
    let app = setup_with_adapter(Some(factory())).await;
    let agent = create_agent(&app, "审批成员").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let room = create_room(&app, "过期审批房", &[agent_id]).await;
    let room_id = room["id"].as_i64().unwrap();

    post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "@审批成员 请执行命令" }),
    )
    .await;
    let run_id = wait_for_run(&app, room_id).await;
    let pending = wait_for_interactions(&app, room_id, run_id).await;
    assert_eq!(pending.len(), 1);

    // 未知交互 id：409。
    let unknown = post(
        &app,
        &format!("/api/rooms/{room_id}/runs/{run_id}/interactions"),
        json!({ "interactionId": "missing", "action": "select", "optionId": "allow_once" }),
    )
    .await;
    assert_eq!(unknown.status, StatusCode::CONFLICT, "{:?}", unknown.body);

    // 未知选项：400。
    let bad_option = post(
        &app,
        &format!("/api/rooms/{room_id}/runs/{run_id}/interactions"),
        json!({ "interactionId": "perm-api", "action": "select", "optionId": "bogus" }),
    )
    .await;
    assert_eq!(
        bad_option.status,
        StatusCode::BAD_REQUEST,
        "{:?}",
        bad_option.body
    );

    // 取消：运行继续收尾，随后同一请求不能再次应答。
    let cancelled = post(
        &app,
        &format!("/api/rooms/{room_id}/runs/{run_id}/interactions"),
        json!({ "interactionId": "perm-api", "action": "cancel" }),
    )
    .await;
    assert_eq!(cancelled.status, StatusCode::OK, "{:?}", cancelled.body);
    wait_for_run_final(&app, room_id, run_id).await;

    let late = post(
        &app,
        &format!("/api/rooms/{room_id}/runs/{run_id}/interactions"),
        json!({ "interactionId": "perm-api", "action": "cancel" }),
    )
    .await;
    assert_eq!(late.status, StatusCode::CONFLICT, "{:?}", late.body);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn approval_api_rejects_malformed_requests() {
    let app = setup_with_adapter(Some(factory())).await;
    let agent = create_agent(&app, "审批成员").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let room = create_room(&app, "审批参数房", &[agent_id]).await;
    let room_id = room["id"].as_i64().unwrap();

    let missing = post(
        &app,
        &format!("/api/rooms/{room_id}/runs/1/interactions"),
        json!({ "action": "cancel" }),
    )
    .await;
    assert_eq!(missing.status, StatusCode::BAD_REQUEST, "{:?}", missing.body);

    let bad_action = post(
        &app,
        &format!("/api/rooms/{room_id}/runs/1/interactions"),
        json!({ "interactionId": "perm-api", "action": "approve" }),
    )
    .await;
    assert_eq!(
        bad_action.status,
        StatusCode::BAD_REQUEST,
        "{:?}",
        bad_action.body
    );

    let select_without_option = post(
        &app,
        &format!("/api/rooms/{room_id}/runs/1/interactions"),
        json!({ "interactionId": "perm-api", "action": "select" }),
    )
    .await;
    assert_eq!(
        select_without_option.status,
        StatusCode::BAD_REQUEST,
        "{:?}",
        select_without_option.body
    );

    let bad_run = get(
        &app,
        &format!("/api/rooms/{room_id}/runs/not-a-number/interactions"),
    )
    .await;
    assert_eq!(bad_run.status, StatusCode::BAD_REQUEST, "{:?}", bad_run.body);
}

/// 直接装配一个未注入适配器的状态，用于验证未运行时查询为空。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn approval_api_lists_empty_without_pending() {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(dir.path().join("moon.db")).await.unwrap();
    let state = AppState::new_with_options(
        db,
        dir.path().join("sessions"),
        AppStateOptions::default(),
    )
    .await
    .unwrap();
    let app = TestApp {
        router: build_app(state.clone()),
        state,
        dir,
    };
    let agent = create_agent(&app, "空闲成员").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let room = create_room(&app, "空闲房", &[agent_id]).await;
    let room_id = room["id"].as_i64().unwrap();

    let response = get(
        &app,
        &format!("/api/rooms/{room_id}/runs/1/interactions"),
    )
    .await;
    assert_eq!(response.status, StatusCode::OK);
    assert_eq!(response.body, json!([]));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn approval_api_switching_room_to_full_auto_resolves_pending() {
    let app = setup_with_adapter(Some(factory())).await;
    let agent = create_agent(&app, "审批成员").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let room = create_room(&app, "自动放行房", &[agent_id]).await;
    let room_id = room["id"].as_i64().unwrap();

    let accepted = post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "@审批成员 请执行命令" }),
    )
    .await;
    assert_eq!(accepted.status, StatusCode::ACCEPTED, "{:?}", accepted.body);
    let run_id = wait_for_run(&app, room_id).await;
    let pending = wait_for_interactions(&app, room_id, run_id).await;
    assert_eq!(pending.len(), 1);

    let patched = patch(
        &app,
        &format!("/api/rooms/{room_id}"),
        json!({ "permissionMode": "full" }),
    )
    .await;
    assert_eq!(patched.status, StatusCode::OK, "{:?}", patched.body);
    assert_eq!(patched.body["permissionMode"], "full");

    let detail = wait_for_run_final(&app, room_id, run_id).await;
    assert_eq!(detail["run"]["status"], "succeeded", "{detail:?}");
    let after = get(
        &app,
        &format!("/api/rooms/{room_id}/runs/{run_id}/interactions"),
    )
    .await;
    assert!(
        after.body.as_array().map(Vec::is_empty).unwrap_or(false),
        "自动放行后不应残留待审批：{:?}",
        after.body
    );
    let messages = get(&app, &format!("/api/rooms/{room_id}/messages")).await;
    assert!(
        messages.body.to_string().contains("已允许：allow_once"),
        "运行应按完全访问自动放行：{:?}",
        messages.body
    );
}
