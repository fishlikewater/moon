//! 审批持久化契约：跨端恢复、单次应答、运行结束/重启的无主化与超时落库。

use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::http::StatusCode;
use futures_util::StreamExt;
use moon_server::adapters::{AdapterFactory, EventStream, HarnessAdapter};
use moon_server::domain::agent::{Agent, HarnessKind};
use moon_server::domain::interaction::{
    default_expires_at, InteractionBroker, InteractionKind, InteractionOption, InteractionRequest,
};
use moon_server::domain::run_event::{RunEvent, RunInput};
use moon_server::error::AppError;
use moon_server::services::recovery::recover_interrupted;
use moon_server::{build_app, AppState};
use serde_json::{json, Value};
use tokio_tungstenite::tungstenite::Message;

use crate::common::{create_agent, create_room, get, post, setup_with_adapter, TestApp};

const REQUEST_ID: &str = "perm-persist";

fn approval_request() -> InteractionRequest {
    InteractionRequest {
        id: REQUEST_ID.to_string(),
        kind: InteractionKind::Permission,
        title: "Bash 请求授权".to_string(),
        detail: Some("需要执行命令".to_string()),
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

/// 发起一次审批并等待应答，用于验证运行期持久化与迟到应答。
struct PersistAdapter {
    /// 相对请求发出时刻的过期偏移（毫秒）；`None` 使用默认 300 秒。
    expires_in_ms: Option<i64>,
    /// 记录每次运行收到的 system prompt；用于验证重跑仍注入成员配置。
    system_prompts: Option<Arc<Mutex<Vec<Option<String>>>>>,
}

impl PersistAdapter {
    fn record_system_prompt(&self, input: &RunInput) {
        if let Some(slot) = &self.system_prompts {
            slot.lock().unwrap().push(input.system_prompt.clone());
        }
    }
}

impl HarnessAdapter for PersistAdapter {
    fn kind(&self) -> HarnessKind {
        HarnessKind::Fake
    }

    fn run(&self, input: RunInput) -> EventStream {
        self.record_system_prompt(&input);
        Box::pin(futures_util::stream::iter(vec![Ok(RunEvent::Final(
            "无需审批".to_string(),
        ))]))
    }

    fn run_with_interactions(
        &self,
        input: RunInput,
        interactions: Option<Arc<dyn InteractionBroker>>,
        _cancel: Option<Arc<std::sync::atomic::AtomicBool>>,
    ) -> EventStream {
        self.record_system_prompt(&input);
        let broker = interactions.expect("服务层必须为运行注入 broker");
        let mut request = approval_request();
        if let Some(offset) = self.expires_in_ms {
            request.expires_at = moon_server::domain::now_ms() + offset;
        }
        let waiting = request.clone();
        Box::pin(
            futures_util::stream::iter(vec![Ok::<_, AppError>(RunEvent::InteractionRequested {
                request,
            })])
            .chain(
                futures_util::stream::once(async move {
                    let decision = broker.request(waiting).await?;
                    Ok(vec![
                        RunEvent::InteractionResolved {
                            interaction_id: REQUEST_ID.to_string(),
                            decision,
                        },
                        RunEvent::Final("审批流程结束".to_string()),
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
    Arc::new(move |_agent: &Agent| {
        Ok(Arc::new(PersistAdapter {
            expires_in_ms: None,
            system_prompts: None,
        }) as Arc<dyn HarnessAdapter>)
    })
}

fn timeout_factory(expires_in_ms: i64) -> AdapterFactory {
    Arc::new(move |_agent: &Agent| {
        Ok(Arc::new(PersistAdapter {
            expires_in_ms: Some(expires_in_ms),
            system_prompts: None,
        }) as Arc<dyn HarnessAdapter>)
    })
}

/// 记录 system prompt 的工厂；返回工厂与共享记录槽。
fn recording_factory() -> (AdapterFactory, Arc<Mutex<Vec<Option<String>>>>) {
    let recorded = Arc::new(Mutex::new(Vec::new()));
    let slot = Arc::clone(&recorded);
    let factory: AdapterFactory = Arc::new(move |_agent: &Agent| {
        Ok(Arc::new(PersistAdapter {
            expires_in_ms: None,
            system_prompts: Some(Arc::clone(&slot)),
        }) as Arc<dyn HarnessAdapter>)
    });
    (factory, recorded)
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

async fn wait_for_run_final(app: &TestApp, room_id: i64, run_id: i64) {
    for _ in 0..400 {
        let response = get(app, &format!("/api/rooms/{room_id}/runs/{run_id}")).await;
        assert_eq!(response.status, StatusCode::OK);
        if response.body["run"]["status"] != "running" {
            return;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("等待运行结束超时");
}

async fn interaction_row(app: &TestApp, run_id: i64) -> Option<(String, Option<String>)> {
    sqlx::query_as::<_, (String, Option<String>)>(
        "SELECT status, decision_json FROM interactions WHERE run_id = ? ORDER BY id DESC LIMIT 1",
    )
    .bind(run_id)
    .fetch_optional(app.state.db.pool())
    .await
    .unwrap()
}

/// 等待交互行落库；内存登记可能先于 DB 写入可见。
async fn wait_for_interaction_row(app: &TestApp, run_id: i64) -> (String, Option<String>) {
    for _ in 0..250 {
        if let Some(row) = interaction_row(app, run_id).await {
            return row;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("等待交互落库超时");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn pending_survives_reconnect_and_resolves_once() {
    let app = setup_with_adapter(Some(factory())).await;
    let agent = create_agent(&app, "持久化成员").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let room = create_room(&app, "持久化房", &[agent_id]).await;
    let room_id = room["id"].as_i64().unwrap();

    post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "@持久化成员 请执行命令" }),
    )
    .await;
    let run_id = wait_for_run(&app, room_id).await;
    wait_for_interactions(&app, room_id, run_id).await;

    let pending = wait_for_interaction_row(&app, run_id).await;
    assert_eq!(pending.0, "pending");

    let first = post(
        &app,
        &format!("/api/rooms/{room_id}/runs/{run_id}/interactions"),
        json!({ "interactionId": REQUEST_ID, "action": "select", "optionId": "allow_once" }),
    )
    .await;
    assert_eq!(first.status, StatusCode::OK, "{:?}", first.body);

    // 第二个客户端迟到应答：内存登记已移除，条件更新 0 行 → 409。
    let second = post(
        &app,
        &format!("/api/rooms/{room_id}/runs/{run_id}/interactions"),
        json!({ "interactionId": REQUEST_ID, "action": "select", "optionId": "allow_once" }),
    )
    .await;
    assert_eq!(second.status, StatusCode::CONFLICT, "{:?}", second.body);

    wait_for_run_final(&app, room_id, run_id).await;
    let resolved = interaction_row(&app, run_id).await.expect("终态应已落库");
    assert_eq!(resolved.0, "resolved");
    let decision: Value = serde_json::from_str(resolved.1.as_deref().expect("决策 JSON")).unwrap();
    assert_eq!(decision["type"], "selected");
    assert_eq!(decision["optionId"], "allow_once");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn run_finish_marks_orphaned_and_broadcasts() {
    let app = setup_with_adapter(Some(factory())).await;
    let agent = create_agent(&app, "取消成员").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let room = create_room(&app, "取消房", &[agent_id]).await;
    let room_id = room["id"].as_i64().unwrap();

    let (address, server) = start_server(app.state.clone()).await;
    let url = format!("ws://{address}/ws?roomId={room_id}");
    let (mut socket, _) = tokio_tungstenite::connect_async(url)
        .await
        .expect("connect ws");

    post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "@取消成员 请执行命令" }),
    )
    .await;
    let run_id = wait_for_run(&app, room_id).await;
    wait_for_interactions(&app, room_id, run_id).await;

    let cancelled = post(
        &app,
        &format!("/api/rooms/{room_id}/runs/{run_id}/cancel"),
        json!({}),
    )
    .await;
    assert_eq!(cancelled.status, StatusCode::OK, "{:?}", cancelled.body);
    wait_for_run_final(&app, room_id, run_id).await;

    let row = wait_for_interaction_row(&app, run_id).await;
    assert_eq!(row.0, "orphaned", "运行结束未决审批应标为无主");

    let listed = get(
        &app,
        &format!("/api/rooms/{room_id}/runs/{run_id}/interactions"),
    )
    .await;
    assert!(
        listed.body.as_array().map(Vec::is_empty).unwrap_or(false),
        "运行结束后内存待审批应为空：{:?}",
        listed.body
    );

    let mut resolved_frames = 0;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while tokio::time::Instant::now() < deadline && resolved_frames == 0 {
        let incoming = tokio::time::timeout(Duration::from_millis(500), socket.next()).await;
        let Some(Ok(Message::Text(text))) = incoming.ok().flatten() else {
            continue;
        };
        let event: Value = serde_json::from_str(text.as_str()).unwrap();
        if event["type"] == "interaction_resolved" {
            assert_eq!(event["runId"], run_id);
            assert_eq!(event["interactionId"], REQUEST_ID);
            assert_eq!(event["decision"]["type"], "cancelled");
            resolved_frames += 1;
        }
    }
    assert_eq!(resolved_frames, 1, "运行结束应广播一次取消");
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn timeout_marks_expired_and_rejects_late_response() {
    let app = setup_with_adapter(Some(timeout_factory(150))).await;
    let agent = create_agent(&app, "超时成员").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let room = create_room(&app, "超时房", &[agent_id]).await;
    let room_id = room["id"].as_i64().unwrap();

    post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "@超时成员 请执行命令" }),
    )
    .await;
    let run_id = wait_for_run(&app, room_id).await;
    wait_for_run_final(&app, room_id, run_id).await;

    let row = wait_for_interaction_row(&app, run_id).await;
    assert_eq!(row.0, "expired");
    assert!(row.1.is_none());

    let late = post(
        &app,
        &format!("/api/rooms/{room_id}/runs/{run_id}/interactions"),
        json!({ "interactionId": REQUEST_ID, "action": "cancel" }),
    )
    .await;
    assert_eq!(late.status, StatusCode::CONFLICT, "{:?}", late.body);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn startup_marks_pending_orphaned() {
    let app = setup_with_adapter(None).await;
    let agent = create_agent(&app, "重启成员").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let room = create_room(&app, "重启房", &[agent_id]).await;
    let room_id = room["id"].as_i64().unwrap();

    let request = approval_request();
    let payload = serde_json::to_string(&request).unwrap();
    sqlx::query(
        "INSERT INTO agent_runs (room_id, agent_id, status, prompt, created_at)
         VALUES (?, ?, 'running', '旧任务', 1)",
    )
    .bind(room_id)
    .bind(agent_id)
    .execute(app.state.db.pool())
    .await
    .unwrap();
    let run_id: i64 = sqlx::query_scalar("SELECT MAX(id) FROM agent_runs")
        .fetch_one(app.state.db.pool())
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO interactions
           (room_id, run_id, request_id, kind, payload_json, status, created_at, expires_at)
         VALUES (?, ?, ?, 'permission', ?, 'pending', 1, ?)",
    )
    .bind(room_id)
    .bind(run_id)
    .bind(REQUEST_ID)
    .bind(payload)
    .bind(request.expires_at)
    .execute(app.state.db.pool())
    .await
    .unwrap();

    let recovery = recover_interrupted(&app.state.db, None, None, None)
        .await
        .unwrap();
    assert_eq!(recovery.orphaned_interactions, 1);

    let row = interaction_row(&app, run_id).await.expect("恢复后仍应可读");
    assert_eq!(row.0, "orphaned");

    // 恢复幂等：第二次执行不再迁移任何行。
    let again = recover_interrupted(&app.state.db, None, None, None)
        .await
        .unwrap();
    assert_eq!(again.orphaned_interactions, 0);
}


/// 等待房间级列表出现记录；覆盖内存登记已可见、DB 行尚未落库的窗口。
async fn wait_for_room_interactions(
    app: &TestApp,
    room_id: i64,
    status: Option<&str>,
) -> Vec<Value> {
    for _ in 0..250 {
        let rows = room_interactions(app, room_id, status).await;
        if !rows.is_empty() {
            return rows;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("等待房间级交互超时");
}

async fn room_interactions(app: &TestApp, room_id: i64, status: Option<&str>) -> Vec<Value> {
    let uri = match status {
        Some(status) => format!("/api/rooms/{room_id}/interactions?status={status}"),
        None => format!("/api/rooms/{room_id}/interactions"),
    };
    let response = get(app, &uri).await;
    assert_eq!(response.status, StatusCode::OK, "{:?}", response.body);
    response.body.as_array().cloned().unwrap_or_default()
}

async fn cancel_and_wait(app: &TestApp, room_id: i64, run_id: i64) {
    let cancelled = post(
        app,
        &format!("/api/rooms/{room_id}/runs/{run_id}/cancel"),
        json!({}),
    )
    .await;
    assert_eq!(cancelled.status, StatusCode::OK, "{:?}", cancelled.body);
    wait_for_run_final(app, room_id, run_id).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn room_list_returns_pending_and_orphaned_only() {
    let app = setup_with_adapter(Some(factory())).await;
    let agent = create_agent(&app, "房间列表成员").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let room = create_room(&app, "房间列表房", &[agent_id]).await;
    let room_id = room["id"].as_i64().unwrap();

    post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "@房间列表成员 请执行命令" }),
    )
    .await;
    let run_id = wait_for_run(&app, room_id).await;
    wait_for_interactions(&app, room_id, run_id).await;

    let pending = wait_for_room_interactions(&app, room_id, None).await;
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0]["status"], "pending");
    assert_eq!(pending[0]["runId"], run_id);
    assert_eq!(pending[0]["request"]["id"], REQUEST_ID);
    assert!(pending[0]["id"].as_i64().unwrap() > 0);

    let invalid = get(&app, &format!("/api/rooms/{room_id}/interactions?status=bogus")).await;
    assert_eq!(invalid.status, StatusCode::BAD_REQUEST, "{:?}", invalid.body);

    cancel_and_wait(&app, room_id, run_id).await;
    let orphaned = room_interactions(&app, room_id, None).await;
    assert_eq!(orphaned.len(), 1);
    assert_eq!(orphaned[0]["status"], "orphaned");

    assert!(
        room_interactions(&app, room_id, Some("resolved"))
            .await
            .is_empty(),
        "未决审批不应出现在 resolved 过滤中"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn retry_reenqueues_original_prompt() {
    let (factory, recorded_prompts) = recording_factory();
    let app = setup_with_adapter(Some(factory)).await;
    let agent = create_agent(&app, "重跑成员").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let room = create_room(&app, "重跑房", &[agent_id]).await;
    let room_id = room["id"].as_i64().unwrap();

    post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "@重跑成员 请执行命令" }),
    )
    .await;
    let run_id = wait_for_run(&app, room_id).await;
    wait_for_interactions(&app, room_id, run_id).await;
    let original_prompt: String =
        sqlx::query_scalar("SELECT prompt FROM agent_runs WHERE id = ?")
            .bind(run_id)
            .fetch_one(app.state.db.pool())
            .await
            .unwrap();

    cancel_and_wait(&app, room_id, run_id).await;
    let orphaned = wait_for_room_interactions(&app, room_id, Some("orphaned")).await;
    assert_eq!(orphaned.len(), 1);
    let interaction_id = orphaned[0]["id"].as_i64().unwrap();

    let retried = post(
        &app,
        &format!("/api/rooms/{room_id}/interactions/{interaction_id}/retry"),
        json!({}),
    )
    .await;
    assert_eq!(retried.status, StatusCode::OK, "{:?}", retried.body);
    let new_run_id = retried.body["id"].as_i64().unwrap();
    assert!(new_run_id > run_id, "retry 应创建新运行");
    assert_eq!(retried.body["agentId"], agent_id);
    let new_prompt = retried.body["prompt"].as_str().unwrap();
    assert_eq!(
        new_prompt, original_prompt,
        "重跑应原样重放 prompt，不再套历史信封"
    );
    let retry_system_prompt = recorded_prompts
        .lock()
        .unwrap()
        .last()
        .cloned()
        .flatten();
    assert!(
        retry_system_prompt.is_some(),
        "重跑必须按当前成员配置注入 system prompt"
    );
    assert_eq!(retried.body["status"], "running");

    let row = interaction_row(&app, run_id).await.expect("原交互");
    assert_eq!(row.0, "abandoned");

    let repeated = post(
        &app,
        &format!("/api/rooms/{room_id}/interactions/{interaction_id}/retry"),
        json!({}),
    )
    .await;
    assert_eq!(repeated.status, StatusCode::CONFLICT, "{:?}", repeated.body);

    // 新运行会再次请求同一审批；应答后让它自然结束，避免后台悬挂。
    wait_for_interactions(&app, room_id, new_run_id).await;
    let resolved = post(
        &app,
        &format!("/api/rooms/{room_id}/runs/{new_run_id}/interactions"),
        json!({ "interactionId": REQUEST_ID, "action": "select", "optionId": "allow_once" }),
    )
    .await;
    assert_eq!(resolved.status, StatusCode::OK, "{:?}", resolved.body);
    wait_for_run_final(&app, room_id, new_run_id).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn abandon_is_idempotent_only_once() {
    let app = setup_with_adapter(Some(factory())).await;
    let agent = create_agent(&app, "放弃成员").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let room = create_room(&app, "放弃房", &[agent_id]).await;
    let room_id = room["id"].as_i64().unwrap();

    post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "@放弃成员 请执行命令" }),
    )
    .await;
    let run_id = wait_for_run(&app, room_id).await;
    wait_for_interactions(&app, room_id, run_id).await;
    let pending = wait_for_room_interactions(&app, room_id, Some("pending")).await;
    let interaction_id = pending[0]["id"].as_i64().unwrap();

    let while_pending = post(
        &app,
        &format!("/api/rooms/{room_id}/interactions/{interaction_id}/abandon"),
        json!({}),
    )
    .await;
    assert_eq!(
        while_pending.status,
        StatusCode::CONFLICT,
        "运行中仍可应答的审批不能放弃"
    );

    cancel_and_wait(&app, room_id, run_id).await;
    let abandoned = post(
        &app,
        &format!("/api/rooms/{room_id}/interactions/{interaction_id}/abandon"),
        json!({}),
    )
    .await;
    assert_eq!(abandoned.status, StatusCode::OK, "{:?}", abandoned.body);
    assert_eq!(abandoned.body["abandoned"], true);

    let repeated = post(
        &app,
        &format!("/api/rooms/{room_id}/interactions/{interaction_id}/abandon"),
        json!({}),
    )
    .await;
    assert_eq!(repeated.status, StatusCode::CONFLICT, "{:?}", repeated.body);

    let rows = room_interactions(&app, room_id, Some("abandoned")).await;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["id"], interaction_id);
    assert!(
        room_interactions(&app, room_id, None).await.is_empty(),
        "已放弃审批不应出现在默认列表"
    );
}
