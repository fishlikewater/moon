//! 委派批次端到端测试：自动复核、续轮、失败记录、停止与查询语义。


use std::collections::HashSet;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::http::StatusCode;
use crate::common::{builtin_moderator_id, create_agent, delete, get, post, put, setup_with_adapter};
use futures_util::StreamExt;
use moon_server::adapters::{AdapterFactory, EventStream, HarnessAdapter};
use moon_server::domain::agent::{Agent, HarnessKind};
use moon_server::domain::collaboration::CollaborationAssignmentStatus;
use moon_server::domain::message::MessageSenderType;
use moon_server::domain::run_event::{RunEvent, RunInput};
use moon_server::error::AppError;
use moon_server::store::messages::AppendMessageInput;
use moon_server::store::MessageStore;
use moon_server::{build_app, AppState};
use serde_json::{json, Value};
use tokio_tungstenite::tungstenite::Message;

#[derive(Debug, Clone, Copy, Default)]
struct Ids {
    a: i64,
    b: i64,
    moderator: i64,
}

type ModeratorChatFn = Arc<dyn Fn(Ids) -> String + Send + Sync>;
type ReviewFn = Arc<dyn Fn(usize, Ids) -> String + Send + Sync>;
type MemberFn = Arc<dyn Fn(i64) -> String + Send + Sync>;

struct Behavior {
    ids: Mutex<Ids>,
    fail_agents: Mutex<HashSet<i64>>,
    delays: Mutex<Vec<(i64, u64)>>,
    moderator_chat: ModeratorChatFn,
    review: ReviewFn,
    member: MemberFn,
    review_calls: AtomicUsize,
    runs: Mutex<Vec<(i64, String)>>,
}

impl Behavior {
    fn new(moderator_chat: ModeratorChatFn, review: ReviewFn, member: MemberFn) -> Self {
        Self {
            ids: Mutex::new(Ids::default()),
            fail_agents: Mutex::new(HashSet::new()),
            delays: Mutex::new(Vec::new()),
            moderator_chat,
            review,
            member,
            review_calls: AtomicUsize::new(0),
            runs: Mutex::new(Vec::new()),
        }
    }

    fn set_ids(&self, a: i64, b: i64, moderator: i64) {
        *self.ids.lock().unwrap() = Ids { a, b, moderator };
    }

    fn fail(&self, agent_id: i64) {
        self.fail_agents.lock().unwrap().insert(agent_id);
    }

    fn delay(&self, agent_id: i64, milliseconds: u64) {
        self.delays.lock().unwrap().push((agent_id, milliseconds));
    }

    fn delay_for(&self, agent_id: i64) -> u64 {
        self.delays
            .lock()
            .unwrap()
            .iter()
            .find(|(id, _)| *id == agent_id)
            .map(|(_, delay)| *delay)
            .unwrap_or(0)
    }

    fn run_ids(&self) -> Vec<i64> {
        self.runs
            .lock()
            .unwrap()
            .iter()
            .map(|(agent_id, _)| *agent_id)
            .collect()
    }
}

struct CollaborationAdapter {
    agent_id: i64,
    behavior: Arc<Behavior>,
}

impl HarnessAdapter for CollaborationAdapter {
    fn kind(&self) -> HarnessKind {
        HarnessKind::Fake
    }

    fn run(&self, input: RunInput) -> EventStream {
        let behavior = Arc::clone(&self.behavior);
        let agent_id = self.agent_id;
        Box::pin(futures_util::stream::once(async move {
            let prompt = input.prompt.clone();
            behavior
                .runs
                .lock()
                .unwrap()
                .push((agent_id, prompt.clone()));
            let ids = *behavior.ids.lock().unwrap();

            if agent_id == ids.moderator {
                if prompt.contains("moon-round-review") {
                    let call = behavior.review_calls.fetch_add(1, Ordering::SeqCst);
                    return Ok(RunEvent::Final((behavior.review)(call, ids)));
                }
                if prompt.contains("请四选一") {
                    return Ok(RunEvent::Final((behavior.moderator_chat)(ids)));
                }
                return Ok(RunEvent::Final("主持人普通回复".to_string()));
            }

            if behavior.fail_agents.lock().unwrap().contains(&agent_id) {
                return Err(AppError::harness_run_failed("模拟成员故障"));
            }
            let delay = behavior.delay_for(agent_id);
            if delay > 0 {
                tokio::time::sleep(Duration::from_millis(delay)).await;
            }
            Ok(RunEvent::Final((behavior.member)(agent_id)))
        }))
    }
}

fn factory(behavior: Arc<Behavior>) -> AdapterFactory {
    Arc::new(move |agent: &Agent| {
        Ok(Arc::new(CollaborationAdapter {
            agent_id: agent.id,
            behavior: Arc::clone(&behavior),
        }) as Arc<dyn HarnessAdapter>)
    })
}

fn delegation_text(ids: Ids, include_b: bool) -> String {
    let mut assignments = vec![json!({"agentId": ids.a, "instruction": "完成 A 的工作"})];
    if include_b {
        assignments.push(json!({"agentId": ids.b, "instruction": "完成 B 的工作"}));
    }
    format!(
        "我来安排成员执行。\n```moon-delegation\n{}\n```",
        json!({"summary": "安排本轮工作", "assignments": assignments})
    )
}

fn review_continue(ids: Ids, round: usize) -> String {
    format!(
        "第 {round} 轮完成。\n```moon-round-review\n{}\n```",
        json!({
            "decision": "continue",
            "reason": "还需要下一轮",
            "summary": format!("第 {round} 轮汇总"),
            "nextAssignments": [
                {"agentId": ids.a, "instruction": "继续 A"},
                {"agentId": ids.b, "instruction": "继续 B"}
            ],
        })
    )
}

fn review_stop(summary: &str) -> String {
    format!(
        "```moon-round-review\n{}\n```",
        json!({"decision": "stop", "reason": "已完成", "summary": summary})
    )
}

async fn create_room(app: &crate::common::TestApp, member_ids: &[i64]) -> i64 {
    let response = post(
        app,
        "/api/rooms",
        json!({
            "name": "委派测试房间",
            "workspaceDir": app.dir.path().to_string_lossy(),
            "memberIds": member_ids,
            "noMentionMode": "moderator",
        }),
    )
    .await;
    assert_eq!(response.status, StatusCode::CREATED, "{:?}", response.body);
    response.body["id"].as_i64().unwrap()
}

async fn wait_batch(
    app: &crate::common::TestApp,
    room_id: i64,
    predicate: impl Fn(&Value) -> bool,
) -> Value {
    for _ in 0..400 {
        let response = get(app, &format!("/api/rooms/{room_id}/collaborations/latest")).await;
        assert_eq!(response.status, StatusCode::OK);
        if !response.body.is_null() && predicate(&response.body) {
            return response.body;
        }
        tokio::time::sleep(Duration::from_millis(15)).await;
    }
    let latest = get(app, &format!("/api/rooms/{room_id}/collaborations/latest")).await;
    panic!("等待委派批次超时：{:?}", latest.body);
}

async fn continue_batch(app: &crate::common::TestApp, room_id: i64, batch_id: i64) -> Value {
    let response = post(
        app,
        &format!("/api/rooms/{room_id}/collaborations/{batch_id}/continue"),
        Value::Null,
    )
    .await;
    assert_eq!(response.status, StatusCode::OK, "{:?}", response.body);
    response.body
}

async fn skip_step(app: &crate::common::TestApp, room_id: i64, batch_id: i64) -> Value {
    let response = post(
        app,
        &format!("/api/rooms/{room_id}/collaborations/{batch_id}/skip"),
        Value::Null,
    )
    .await;
    assert_eq!(response.status, StatusCode::OK, "{:?}", response.body);
    response.body
}

async fn rework_step(app: &crate::common::TestApp, room_id: i64, batch_id: i64, note: Value) -> Value {
    let response = post(
        app,
        &format!("/api/rooms/{room_id}/collaborations/{batch_id}/rework"),
        json!({ "note": note }),
    )
    .await;
    assert_eq!(response.status, StatusCode::OK, "{:?}", response.body);
    response.body
}

async fn drive_batch_to_completion(app: &crate::common::TestApp, room_id: i64) -> Value {
    for _ in 0..20 {
        let batch = wait_batch(app, room_id, |value| {
            value["status"] == "completed" || value["awaitingStep"] == true
        })
        .await;
        if batch["status"] == "completed" {
            return batch;
        }
        continue_batch(app, room_id, batch["id"].as_i64().unwrap()).await;
    }
    panic!("委派批次未在 20 次继续内完成");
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

/// 创建两位成员、设置 id 映射并建立主持人回复模式房间。
async fn prepare(behavior: Arc<Behavior>) -> (crate::common::TestApp, i64, i64, i64) {
    let app = setup_with_adapter(Some(factory(behavior.clone()))).await;
    let first = create_agent(&app, "执行甲").await;
    let second = create_agent(&app, "执行乙").await;
    let a_id = first["id"].as_i64().unwrap();
    let b_id = second["id"].as_i64().unwrap();
    let moderator_id = builtin_moderator_id(&app).await;
    behavior.set_ids(a_id, b_id, moderator_id);
    let room_id = create_room(&app, &[a_id, b_id]).await;
    (app, room_id, a_id, b_id)
}

#[tokio::test]
async fn review_wait_survives_recovery_without_replaying_members() {
    let behavior = Arc::new(Behavior::new(
        Arc::new(|ids| delegation_text(ids, false)),
        Arc::new(|_, _| review_stop("已复核")),
        Arc::new(|_| "已交付".to_string()),
    ));
    let (app, room_id, _, _) = prepare(behavior.clone()).await;
    post(&app, &format!("/api/rooms/{room_id}/messages"), json!({ "content": "请分工" })).await;
    let batch = wait_batch(&app, room_id, |snapshot| {
        snapshot["awaitingStep"] == true && snapshot["assignments"][0]["status"] == "succeeded"
    }).await;
    let batch_id = batch["id"].as_i64().unwrap();
    let original = behavior.run_ids();
    for _ in 0..2 {
        let result = moon_server::services::recovery::recover_interrupted(
            &app.state.db, None, Some(&app.state.collaboration_service.store), None,
        ).await.unwrap();
        assert_eq!(result.interrupted_collaborations, 0);
        let inbox = get(&app, "/api/inbox").await;
        let review = inbox.body["items"].as_array().unwrap().iter()
            .find(|item| item["reason"] == "collaboration_review").unwrap();
        assert_eq!(review["roomId"], room_id);
        assert_eq!(review["section"], "needs_you");
        assert!(app.state.inbox_service.mark_done(review["key"].as_str().unwrap()).await.is_err());
        assert_eq!(behavior.run_ids(), original);
    }
    let uri = format!("/api/rooms/{room_id}/collaborations/{batch_id}/continue");
    let (first, second) = tokio::join!(post(&app, &uri, Value::Null), post(&app, &uri, Value::Null));
    let statuses = [first.status, second.status];
    assert!(statuses.contains(&StatusCode::OK) && statuses.contains(&StatusCode::CONFLICT));
    let finished = wait_batch(&app, room_id, |snapshot| snapshot["status"] == "completed").await;
    assert_eq!(finished["assignments"], batch["assignments"]);
    assert_eq!(behavior.run_ids().len(), original.len() + 1);
    let inbox = get(&app, "/api/inbox").await;
    assert!(inbox.body["items"].as_array().unwrap().iter()
        .all(|item| item["reason"] != "collaboration_review"));
}

#[tokio::test]
async fn review_wait_does_not_preserve_a_queued_member() {
    let behavior = Arc::new(Behavior::new(
        Arc::new(|ids| delegation_text(ids, true)),
        Arc::new(|_, _| review_stop("不应触发")),
        Arc::new(|_| "完成".to_string()),
    ));
    let (app, room_id, _, _) = prepare(behavior).await;
    post(&app, &format!("/api/rooms/{room_id}/messages"), json!({ "content": "分工" })).await;
    let batch = wait_batch(&app, room_id, |snapshot| snapshot["awaitingStep"] == true).await;
    let id = batch["id"].as_i64().unwrap();
    sqlx::query("UPDATE collaboration_batches SET pending_assignment_id = NULL WHERE id = ?")
        .bind(id).execute(app.state.db.pool()).await.unwrap();
    let store = &app.state.collaboration_service.store;
    assert!(!store.claim_review(id, 1).await.unwrap());
    let result = moon_server::services::recovery::recover_interrupted(
        &app.state.db, None, Some(store), None,
    ).await.unwrap();
    assert_eq!(result.interrupted_collaborations, 1);
    let finished = wait_batch(&app, room_id, |snapshot| snapshot["status"] == "failed").await;
    assert_eq!(finished["stopReason"], "interrupted");
    assert_eq!(finished["assignments"][1]["status"], "failed");
}

#[tokio::test]
async fn reviews_completed_round_and_continues_to_next() {
    let behavior = Arc::new(Behavior::new(
        Arc::new(|ids| delegation_text(ids, true)),
        Arc::new(|call, ids| {
            if call == 0 {
                review_continue(ids, 1)
            } else {
                review_stop("两轮工作均已完成。")
            }
        }),
        Arc::new(|agent_id| format!("成员 {agent_id} 完成")),
    ));
    let (app, room_id, a_id, b_id) = prepare(behavior.clone()).await;
    let moderator_id = behavior.ids.lock().unwrap().moderator;
    // 轮次评审使用 skip_room_context，房间闲聊不得双注入。
    MessageStore::new(app.state.db.clone())
        .append(AppendMessageInput::final_message(
            room_id,
            MessageSenderType::User,
            None,
            "房间闲聊不应进入轮次评审",
        ))
        .await
        .unwrap();

    let (address, server) = start_server(app.state.clone()).await;
    let (mut socket, _) =
        tokio_tungstenite::connect_async(format!("ws://{address}/ws?roomId={room_id}"))
            .await
            .expect("connect ws");

    let sent = post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "请安排两位成员各自完成工作" }),
    )
    .await;
    assert_eq!(sent.status, StatusCode::ACCEPTED, "{:?}", sent.body);

    let first = wait_batch(&app, room_id, |value| {
        value["awaitingStep"] == true
            && value["currentRound"] == 1
            && value["assignments"][0]["status"] == "succeeded"
            && value["assignments"][1]["status"] == "queued"
    })
    .await;
    assert_eq!(
        first["pendingAssignmentId"], first["assignments"][1]["id"],
        "首步完成后应等待用户继续下一步"
    );
    let batch_id = first["id"].as_i64().unwrap();
    let continued = continue_batch(&app, room_id, batch_id).await;
    assert_eq!(continued["assignments"][1]["status"], "running");
    assert_eq!(continued["awaitingStep"], false);

    wait_batch(&app, room_id, |value| {
        value["awaitingStep"] == true
            && value["currentRound"] == 1
            && value["pendingAssignmentId"].is_null()
            && value["assignments"][1]["status"] == "succeeded"
    })
    .await;
    continue_batch(&app, room_id, batch_id).await;

    wait_batch(&app, room_id, |value| {
        value["awaitingStep"] == true
            && value["currentRound"] == 2
            && value["assignments"][2]["status"] == "succeeded"
            && value["assignments"][3]["status"] == "queued"
    })
    .await;
    continue_batch(&app, room_id, batch_id).await;
    wait_batch(&app, room_id, |value| {
        value["awaitingStep"] == true
            && value["currentRound"] == 2
            && value["pendingAssignmentId"].is_null()
            && value["assignments"][3]["status"] == "succeeded"
    })
    .await;
    continue_batch(&app, room_id, batch_id).await;

    let batch = wait_batch(&app, room_id, |value| value["status"] == "completed").await;
    assert_eq!(batch["status"], "completed");
    assert_eq!(batch["stopReason"], "moderator_stop");
    assert_eq!(batch["currentRound"], 2);
    assert_eq!(batch["maxRounds"], 3);
    assert_eq!(batch["summary"], "两轮工作均已完成。");
    assert_eq!(batch["userMessageId"], sent.body["userMessage"]["id"]);
    assert_eq!(batch["stopRequested"], false);

    let assignments = batch["assignments"].as_array().unwrap();
    assert_eq!(assignments.len(), 4);
    assert!(assignments
        .iter()
        .all(|assignment| assignment["status"] == "succeeded"));
    assert!(assignments
        .iter()
        .all(|assignment| assignment["messageId"].as_i64().is_some()));
    assert_eq!(
        assignments
            .iter()
            .map(|assignment| assignment["round"].as_i64().unwrap())
            .collect::<Vec<_>>(),
        vec![1, 1, 2, 2]
    );

    assert_eq!(
        behavior.run_ids(),
        vec![
            moderator_id,
            a_id,
            b_id,
            moderator_id,
            a_id,
            b_id,
            moderator_id
        ]
    );
    let prompts = behavior.runs.lock().unwrap().clone();
    assert!(prompts[0].1.contains("moon-delegation"));
    assert!(prompts[3].1.contains("moon-round-review"));
    assert!(prompts[3].1.contains("完成 A 的工作"));
    assert!(prompts[3].1.contains("第 1/3 轮"));
    for index in [3, 6] {
        assert!(
            !prompts[index].1.contains("房间闲聊不应进入轮次评审"),
            "轮次评审不应注入房间历史：{}",
            prompts[index].1
        );
    }
    assert!(
        prompts[4].1.contains("主持人概述：第 1 轮汇总"),
        "第二轮应带上一轮结论：{}",
        prompts[4].1
    );
    for (index, (_, prompt)) in prompts.iter().enumerate() {
        assert!(
            prompt.contains("【房间上下文】"),
            "委派第 {index} 次运行缺少信封：{prompt}"
        );
        assert!(prompt.contains("房间：委派测试房间"));
        assert!(prompt.contains("成员："));
        assert!(prompt.contains("低信任声明："));
    }
    let envelope = prompts[3].1.find("【房间上下文】").unwrap();
    let review = prompts[3].1.find("moon-round-review").unwrap();
    assert!(envelope < review, "信封必须在轮次评审指令之前");

    let messages = get(&app, &format!("/api/rooms/{room_id}/messages")).await;
    let messages = messages.body.as_array().unwrap();
    assert!(messages.iter().any(|message| {
        message["senderType"] == "agent"
            && message["senderAgentId"] == moderator_id
            && message["collaboration"]["role"] == "summary"
            && message["content"] == "两轮工作均已完成。"
    }));
    assert!(messages.iter().any(|message| {
        message["senderType"] == "agent"
            && message["senderAgentId"] == a_id
            && message["collaboration"]["role"] == "assignment"
    }));

    let mut events = Vec::new();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    while tokio::time::Instant::now() < deadline {
        let incoming = tokio::time::timeout(Duration::from_millis(200), socket.next()).await;
        let Some(Ok(Message::Text(text))) = incoming.ok().flatten() else {
            continue;
        };
        events.push(serde_json::from_str::<Value>(text.as_str()).unwrap());
    }
    assert!(events.iter().any(|event| {
        event["type"] == "state_changed"
            && event["state"]["unit"] == "collaboration"
            && event["state"]["snapshot"]["status"] == "running"
    }));
    assert!(events.iter().any(|event| {
        event["type"] == "state_changed"
            && event["state"]["unit"] == "collaboration"
            && event["state"]["snapshot"]["status"] == "completed"
            && event["state"]["snapshot"]["currentRound"] == 2
    }));
    server.abort();
}

#[tokio::test]
async fn member_failure_is_recorded_and_still_reviewed() {
    let behavior = Arc::new(Behavior::new(
        Arc::new(|ids| delegation_text(ids, true)),
        Arc::new(|_, _| review_stop("已处理成员失败。")),
        Arc::new(|agent_id| format!("成员 {agent_id} 完成")),
    ));
    let (app, room_id, a_id, b_id) = prepare(behavior.clone()).await;
    let moderator_id = behavior.ids.lock().unwrap().moderator;
    behavior.fail(a_id);

    post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "请安排成员工作，允许失败" }),
    )
    .await;

    let batch = drive_batch_to_completion(&app, room_id).await;
    assert_eq!(batch["stopReason"], "moderator_stop");
    let assignments = batch["assignments"].as_array().unwrap();
    assert_eq!(assignments.len(), 2);
    assert_eq!(assignments[0]["agentId"], a_id);
    assert_eq!(assignments[0]["status"], "failed");
    assert!(assignments[0]["error"]
        .as_str()
        .unwrap()
        .contains("模拟成员故障"));
    assert_eq!(assignments[1]["agentId"], b_id);
    assert_eq!(assignments[1]["status"], "succeeded");

    assert_eq!(behavior.review_calls.load(Ordering::SeqCst), 1);
    let review_prompt = behavior
        .runs
        .lock()
        .unwrap()
        .iter()
        .find(|(agent_id, prompt)| {
            *agent_id == moderator_id && prompt.contains("moon-round-review")
        })
        .map(|(_, prompt)| prompt.clone())
        .expect("review prompt");
    assert!(review_prompt.contains("模拟成员故障"));
    assert!(review_prompt.contains("状态：失败"));
    assert!(review_prompt.contains("状态：成功"));

    let messages = get(&app, &format!("/api/rooms/{room_id}/messages")).await;
    assert!(messages.body.as_array().unwrap().iter().any(|message| {
        message["senderType"] == "agent"
            && message["senderAgentId"] == a_id
            && message["status"] == "failed"
    }));
}

#[tokio::test]
async fn user_stop_finishes_batch_without_review() {
    let behavior = Arc::new(Behavior::new(
        Arc::new(|ids| delegation_text(ids, false)),
        Arc::new(|_, _| review_stop("不应执行复核")),
        Arc::new(|agent_id| format!("成员 {agent_id} 完成")),
    ));
    let (app, room_id, a_id, _) = prepare(behavior.clone()).await;
    behavior.delay(a_id, 400);

    post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "请安排甲执行长任务" }),
    )
    .await;

    let running = wait_batch(&app, room_id, |value| {
        value["assignments"]
            .as_array()
            .is_some_and(|items| items.iter().any(|item| item["status"] == "running"))
    })
    .await;
    let batch_id = running["id"].as_i64().unwrap();

    // 等成员运行真正开始：仅看到 assignment 处于 running 时，运行可能还在
    // 队列里，停止请求会被出队守卫拦下，测不到「运行中停止」。
    let mut started = false;
    for _ in 0..200 {
        if behavior.run_ids().contains(&a_id) {
            started = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(started, "成员运行未在预期时间内开始");

    let stopped = post(
        &app,
        &format!("/api/rooms/{room_id}/collaborations/{batch_id}/stop"),
        Value::Null,
    )
    .await;
    assert_eq!(stopped.status, StatusCode::OK, "{:?}", stopped.body);
    assert_eq!(stopped.body["status"], "running");
    assert_eq!(stopped.body["stopRequested"], true);

    let batch = wait_batch(&app, room_id, |value| value["status"] == "stopped").await;
    assert_eq!(batch["stopReason"], "user_stop");
    assert_eq!(batch["summary"], "用户停止了委派批次。");
    assert_eq!(batch["stopRequested"], true);
    assert_eq!(behavior.review_calls.load(Ordering::SeqCst), 0);
    let moderator_id = behavior.ids.lock().unwrap().moderator;
    assert_eq!(behavior.run_ids(), vec![moderator_id, a_id]);

    let messages = crate::common::wait_for_system_message(&app, room_id, "主持人委派已停止。").await;
    assert!(messages
        .iter()
        .any(|message| message["senderType"] == "system"
            && message["content"] == "主持人委派已停止。"));
}

#[tokio::test]
async fn continue_at_last_round_degrades_to_max_rounds() {
    let behavior = Arc::new(Behavior::new(
        Arc::new(|ids| delegation_text(ids, true)),
        Arc::new(|call, ids| review_continue(ids, call + 1)),
        Arc::new(|agent_id| format!("成员 {agent_id} 完成")),
    ));
    let (app, room_id, _, _) = prepare(behavior.clone()).await;

    post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "请安排两轮以上工作" }),
    )
    .await;

    let batch = drive_batch_to_completion(&app, room_id).await;
    assert_eq!(batch["currentRound"], 3);
    assert_eq!(batch["maxRounds"], 3);
    assert_eq!(batch["stopReason"], "max_rounds");
    assert_eq!(batch["summary"], "第 3 轮汇总");
    assert_eq!(batch["assignments"].as_array().unwrap().len(), 6);
    assert_eq!(behavior.review_calls.load(Ordering::SeqCst), 3);
    let messages = get(&app, &format!("/api/rooms/{room_id}/messages")).await;
    assert!(messages
        .body
        .as_array()
        .unwrap()
        .iter()
        .any(|message| message["senderType"] == "system"
            && message["content"]
                .as_str()
                .is_some_and(|content| content.contains("已达到最大轮次"))));
}

#[tokio::test]
async fn latest_and_stop_report_room_scoped_not_found() {
    let behavior = Arc::new(Behavior::new(
        Arc::new(|ids| delegation_text(ids, false)),
        Arc::new(|_, _| review_stop("完成。")),
        Arc::new(|agent_id| format!("成员 {agent_id} 完成")),
    ));
    let (app, room_id, a_id, _) = prepare(behavior.clone()).await;

    let invalid = get(&app, "/api/rooms/abc/collaborations/latest").await;
    assert_eq!(invalid.status, StatusCode::BAD_REQUEST);
    assert_eq!(invalid.body["error"]["code"], "VALIDATION_FAILED");

    let missing = get(&app, "/api/rooms/999999/collaborations/latest").await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);

    let empty = get(&app, &format!("/api/rooms/{room_id}/collaborations/latest")).await;
    assert_eq!(empty.status, StatusCode::OK);
    assert!(empty.body.is_null());

    let other_response = post(
        &app,
        "/api/rooms",
        json!({
            "name": "另一房间",
            "workspaceDir": app.dir.path().to_string_lossy(),
            "memberIds": [a_id],
            "noMentionMode": "moderator",
        }),
    )
    .await;
    assert_eq!(other_response.status, StatusCode::CREATED);
    let other_room = other_response.body["id"].as_i64().unwrap();

    let missing_batch = post(
        &app,
        &format!("/api/rooms/{room_id}/collaborations/999999/stop"),
        Value::Null,
    )
    .await;
    assert_eq!(missing_batch.status, StatusCode::NOT_FOUND);

    post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "请安排甲执行" }),
    )
    .await;
    let batch = drive_batch_to_completion(&app, room_id).await;
    let batch_id = batch["id"].as_i64().unwrap();

    let cross_room = post(
        &app,
        &format!("/api/rooms/{other_room}/collaborations/{batch_id}/stop"),
        Value::Null,
    )
    .await;
    assert_eq!(cross_room.status, StatusCode::NOT_FOUND);

    let idempotent = post(
        &app,
        &format!("/api/rooms/{room_id}/collaborations/{batch_id}/stop"),
        Value::Null,
    )
    .await;
    assert_eq!(idempotent.status, StatusCode::OK);
    assert_eq!(idempotent.body["status"], "completed");
    assert_eq!(idempotent.body["stopReason"], "moderator_stop");
}

#[tokio::test]
async fn deleting_running_batch_room_or_member_is_rejected() {
    let behavior = Arc::new(Behavior::new(
        Arc::new(|ids| delegation_text(ids, false)),
        Arc::new(|_, _| review_stop("完成。")),
        Arc::new(|agent_id| format!("成员 {agent_id} 完成")),
    ));
    let (app, room_id, a_id, _) = prepare(behavior.clone()).await;
    behavior.delay(a_id, 300);

    post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "请安排甲执行长任务" }),
    )
    .await;
    let running = wait_batch(&app, room_id, |value| {
        value["assignments"]
            .as_array()
            .is_some_and(|items| items.iter().any(|item| item["status"] == "running"))
    })
    .await;

    let agent_delete = delete(&app, &format!("/api/agents/{a_id}")).await;
    assert_eq!(agent_delete.status, StatusCode::CONFLICT);
    assert_eq!(agent_delete.body["error"]["code"], "CONSTRAINT_VIOLATION");
    assert!(agent_delete.body["error"]["message"]
        .as_str()
        .unwrap()
        .contains("进行中的委派"));

    let room_delete = delete(&app, &format!("/api/rooms/{room_id}")).await;
    assert_eq!(room_delete.status, StatusCode::CONFLICT);
    assert!(room_delete.body["error"]["message"]
        .as_str()
        .unwrap()
        .contains("进行中的委派"));

    let batch_id = running["id"].as_i64().unwrap();
    post(
        &app,
        &format!("/api/rooms/{room_id}/collaborations/{batch_id}/stop"),
        Value::Null,
    )
    .await;
    wait_batch(&app, room_id, |value| value["status"] == "stopped").await;
}

#[tokio::test]
async fn waiting_step_is_not_timed_and_continue_starts_exactly_one() {
    let behavior = Arc::new(Behavior::new(
        Arc::new(|ids| delegation_text(ids, true)),
        Arc::new(|_, _| review_stop("完成。")),
        Arc::new(|agent_id| format!("成员 {agent_id} 完成")),
    ));
    let (app, room_id, a_id, b_id) = prepare(behavior.clone()).await;
    let moderator_id = behavior.ids.lock().unwrap().moderator;

    post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "请安排甲和乙" }),
    )
    .await;

    let waiting = wait_batch(&app, room_id, |value| {
        value["awaitingStep"] == true
            && value["assignments"][0]["status"] == "succeeded"
            && value["assignments"][1]["status"] == "queued"
    })
    .await;
    let batch_id = waiting["id"].as_i64().unwrap();
    let pending_id = waiting["pendingAssignmentId"].as_i64().unwrap();
    assert_eq!(
        pending_id,
        waiting["assignments"][1]["id"].as_i64().unwrap()
    );
    assert!(waiting["assignments"][0]["startedAt"].as_i64().is_some());
    assert!(waiting["assignments"][0]["finishedAt"].as_i64().is_some());
    assert!(waiting["assignments"][1]["startedAt"].is_null());
    tokio::time::sleep(Duration::from_millis(80)).await;
    let still_waiting = get(&app, &format!("/api/rooms/{room_id}/collaborations/latest")).await;
    assert!(still_waiting.body["assignments"][1]["startedAt"].is_null());
    assert_eq!(behavior.run_ids(), vec![moderator_id, a_id]);

    let paused = put(
        &app,
        &format!("/api/rooms/{room_id}/queue/pause"),
        json!({ "paused": true }),
    )
    .await;
    assert_eq!(paused.status, StatusCode::OK);
    let claimed_at = moon_server::domain::now_ms();
    continue_batch(&app, room_id, batch_id).await;
    let claimed = wait_batch(&app, room_id, |value| {
        value["assignments"][1]["status"] == "running"
            && value["assignments"][1]["startedAt"].is_null()
    })
    .await;
    assert_eq!(claimed["assignments"][1]["status"], "running");
    tokio::time::sleep(Duration::from_millis(120)).await;
    let still_claimed = get(&app, &format!("/api/rooms/{room_id}/collaborations/latest")).await;
    assert!(still_claimed.body["assignments"][1]["startedAt"].is_null());
    let resumed = put(
        &app,
        &format!("/api/rooms/{room_id}/queue/pause"),
        json!({ "paused": false }),
    )
    .await;
    assert_eq!(resumed.status, StatusCode::OK);
    let done = wait_batch(&app, room_id, |value| {
        value["awaitingStep"] == true
            && value["pendingAssignmentId"].is_null()
            && value["assignments"][1]["status"] == "succeeded"
    })
    .await;
    let started = done["assignments"][1]["startedAt"].as_i64().unwrap();
    let finished = done["assignments"][1]["finishedAt"].as_i64().unwrap();
    assert!(finished >= started);
    assert!(
        started >= claimed_at + 100,
        "排队等待不得计入执行用时：claimed_at={claimed_at}, started={started}"
    );
    let run_id = done["assignments"][1]["runId"].as_i64().unwrap();
    let run_created_at: i64 = sqlx::query_scalar("SELECT created_at FROM agent_runs WHERE id = ?")
        .bind(run_id)
        .fetch_one(app.state.db.pool())
        .await
        .unwrap();
    assert_eq!(
        started, run_created_at,
        "startedAt 必须取真实运行的 created_at"
    );
    assert_eq!(behavior.run_ids(), vec![moderator_id, a_id, b_id]);
}

#[tokio::test]
async fn skip_marks_pending_step_and_advances_without_run() {
    let behavior = Arc::new(Behavior::new(
        Arc::new(|ids| delegation_text(ids, true)),
        Arc::new(|_, _| review_stop("完成。")),
        Arc::new(|agent_id| format!("成员 {agent_id} 完成")),
    ));
    let (app, room_id, a_id, b_id) = prepare(behavior.clone()).await;
    let moderator_id = behavior.ids.lock().unwrap().moderator;

    post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "请安排甲和乙，乙可跳过" }),
    )
    .await;
    let waiting = wait_batch(&app, room_id, |value| {
        value["awaitingStep"] == true && value["assignments"][1]["status"] == "queued"
    })
    .await;
    let batch_id = waiting["id"].as_i64().unwrap();

    let skipped = skip_step(&app, room_id, batch_id).await;
    assert_eq!(skipped["assignments"][1]["status"], "skipped");
    assert_eq!(skipped["awaitingStep"], true);
    assert!(skipped["pendingAssignmentId"].is_null());
    assert_eq!(behavior.run_ids(), vec![moderator_id, a_id]);
    assert!(!behavior.run_ids().contains(&b_id));

    let conflict = post(
        &app,
        &format!("/api/rooms/{room_id}/collaborations/{batch_id}/skip"),
        Value::Null,
    )
    .await;
    assert_eq!(conflict.status, StatusCode::CONFLICT);

    continue_batch(&app, room_id, batch_id).await;
    let batch = wait_batch(&app, room_id, |value| value["status"] == "completed").await;
    assert_eq!(batch["stopReason"], "moderator_stop");
}

#[tokio::test]
async fn rework_reruns_latest_step_with_feedback_and_increments_attempt() {
    let behavior = Arc::new(Behavior::new(
        Arc::new(|ids| delegation_text(ids, false)),
        Arc::new(|_, _| review_stop("完成。")),
        Arc::new(|agent_id| format!("成员 {agent_id} 完成")),
    ));
    let (app, room_id, a_id, _) = prepare(behavior.clone()).await;
    let moderator_id = behavior.ids.lock().unwrap().moderator;

    post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "请安排甲执行" }),
    )
    .await;
    let waiting = wait_batch(&app, room_id, |value| {
        value["awaitingStep"] == true
            && value["pendingAssignmentId"].is_null()
            && value["assignments"][0]["status"] == "succeeded"
    })
    .await;
    let batch_id = waiting["id"].as_i64().unwrap();

    let reworked = rework_step(&app, room_id, batch_id, json!("补充测试")).await;
    assert_eq!(reworked["assignments"][0]["status"], "running");
    assert_eq!(reworked["assignments"][0]["attempt"], 2);
    assert_eq!(reworked["assignments"][0]["feedback"], "补充测试");
    assert!(reworked["pendingAssignmentId"].is_null());

    let first_attempt_finished = wait_batch(&app, room_id, |value| {
        value["awaitingStep"] == true && value["assignments"][0]["status"] == "succeeded"
    })
    .await["assignments"][0]["finishedAt"]
        .as_i64()
        .unwrap();

    let blank = rework_step(&app, room_id, batch_id, json!("   ")).await;
    assert_eq!(blank["assignments"][0]["attempt"], 3);
    assert!(blank["assignments"][0]["feedback"].is_null());
    let third = wait_batch(&app, room_id, |value| {
        value["awaitingStep"] == true
            && value["assignments"][0]["status"] == "succeeded"
            && value["assignments"][0]["attempt"] == 3
    })
    .await;
    assert!(third["assignments"][0]["startedAt"].as_i64().unwrap() >= first_attempt_finished);

    let prompts = behavior.runs.lock().unwrap().clone();
    assert!(prompts
        .iter()
        .any(|(_, prompt)| { prompt.contains("返工要求：补充测试") }));
    let blank_prompt = prompts
        .iter()
        .rev()
        .find(|(agent_id, prompt)| *agent_id == a_id && !prompt.contains("返工要求：补充测试"))
        .map(|(_, prompt)| prompt.clone())
        .expect("第三次成员运行");
    assert!(!blank_prompt.contains("返工要求："));
    assert_eq!(behavior.run_ids(), vec![moderator_id, a_id, a_id, a_id]);

    let messages = get(&app, &format!("/api/rooms/{room_id}/messages")).await;
    let replies = messages
        .body
        .as_array()
        .unwrap()
        .iter()
        .filter(|message| {
            message["senderType"] == "agent"
                && message["senderAgentId"] == a_id
                && message["collaboration"]["role"] == "assignment"
        })
        .count();
    assert_eq!(replies, 3, "返工不删除旧回复");

    continue_batch(&app, room_id, batch_id).await;
    wait_batch(&app, room_id, |value| value["status"] == "completed").await;
}

#[tokio::test]
async fn rework_with_explicit_older_assignment_is_a_conflict() {
    let behavior = Arc::new(Behavior::new(
        Arc::new(|ids| delegation_text(ids, true)),
        Arc::new(|_, _| review_stop("完成。")),
        Arc::new(|agent_id| format!("成员 {agent_id} 完成")),
    ));
    let (app, room_id, _, _) = prepare(behavior.clone()).await;

    post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "请安排甲和乙" }),
    )
    .await;
    let waiting = wait_batch(&app, room_id, |value| {
        value["awaitingStep"] == true
            && value["assignments"][0]["status"] == "succeeded"
            && value["assignments"][1]["status"] == "queued"
    })
    .await;
    let batch_id = waiting["id"].as_i64().unwrap();
    continue_batch(&app, room_id, batch_id).await;
    let ready = wait_batch(&app, room_id, |value| {
        value["awaitingStep"] == true
            && value["pendingAssignmentId"].is_null()
            && value["assignments"][1]["status"] == "succeeded"
    })
    .await;
    let older_id = ready["assignments"][0]["id"].as_i64().unwrap();
    let latest_id = ready["assignments"][1]["id"].as_i64().unwrap();

    let older = post(
        &app,
        &format!("/api/rooms/{room_id}/collaborations/{batch_id}/rework"),
        json!({ "note": null, "assignmentId": older_id }),
    )
    .await;
    assert_eq!(older.status, StatusCode::CONFLICT, "{:?}", older.body);

    let latest = post(
        &app,
        &format!("/api/rooms/{room_id}/collaborations/{batch_id}/rework"),
        json!({ "note": null, "assignmentId": latest_id }),
    )
    .await;
    assert_eq!(latest.status, StatusCode::OK, "{:?}", latest.body);
    assert_eq!(latest.body["assignments"][1]["status"], "running");
    assert_eq!(latest.body["assignments"][1]["attempt"], 2);
    assert_eq!(latest.body["assignments"][0]["attempt"], 1);
}

#[tokio::test]
async fn settle_does_not_reopen_waiting_while_rework_is_running() {
    let behavior = Arc::new(Behavior::new(
        Arc::new(|ids| delegation_text(ids, true)),
        Arc::new(|_, _| review_stop("不应复核")),
        Arc::new(|agent_id| format!("成员 {agent_id} 完成")),
    ));
    let (app, room_id, _, _) = prepare(behavior.clone()).await;

    post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "请安排甲和乙" }),
    )
    .await;
    let waiting = wait_batch(&app, room_id, |value| {
        value["awaitingStep"] == true
            && value["assignments"][0]["status"] == "succeeded"
            && value["assignments"][1]["status"] == "queued"
    })
    .await;
    let batch_id = waiting["id"].as_i64().unwrap();
    let latest_id = waiting["assignments"][0]["id"].as_i64().unwrap();
    let store = &app.state.collaboration_service.store;

    // 模拟 skip 已读到等待态、rework 先提交：settle 不得再把批次置回等待。
    assert!(store
        .reset_for_rework(batch_id, latest_id, None)
        .await
        .unwrap());
    let reopened = store.await_step(batch_id, None).await.unwrap();
    assert!(reopened.is_none(), "running 指派存在时不得重新进入等待");

    let batch = store.get_by_id(batch_id).await.unwrap().unwrap();
    assert!(!batch.awaiting_step);
    assert!(batch.pending_assignment_id.is_none());
    assert_eq!(
        batch.assignments[0].status,
        CollaborationAssignmentStatus::Running
    );
    assert_eq!(
        batch.assignments[1].status,
        CollaborationAssignmentStatus::Queued
    );

    // 即使存在陈旧的 awaiting 标记，running 指派也必须阻止复核认领。
    sqlx::query(
        "UPDATE collaboration_batches
            SET awaiting_step = 1, pending_assignment_id = NULL
          WHERE id = ?",
    )
    .bind(batch_id)
    .execute(app.state.db.pool())
    .await
    .unwrap();
    assert!(!store
        .claim_review(batch_id, batch.current_round)
        .await
        .unwrap());
}

#[tokio::test]
async fn concurrent_continues_start_exactly_one_step() {
    let behavior = Arc::new(Behavior::new(
        Arc::new(|ids| delegation_text(ids, true)),
        Arc::new(|_, _| review_stop("完成。")),
        Arc::new(|agent_id| format!("成员 {agent_id} 完成")),
    ));
    let (app, room_id, _, _) = prepare(behavior.clone()).await;
    let moderator_id = behavior.ids.lock().unwrap().moderator;

    post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "请安排甲和乙" }),
    )
    .await;
    let waiting = wait_batch(&app, room_id, |value| {
        value["awaitingStep"] == true
            && value["assignments"][0]["status"] == "succeeded"
            && value["assignments"][1]["status"] == "queued"
    })
    .await;
    let batch_id = waiting["id"].as_i64().unwrap();

    let mut lock = app.state.db.pool().acquire().await.unwrap();
    sqlx::query("BEGIN IMMEDIATE")
        .execute(&mut *lock)
        .await
        .unwrap();
    let chat = app.state.chat.clone();
    let room_label = room_id.to_string();
    let batch_label = batch_id.to_string();
    let first = tokio::spawn({
        let chat = chat.clone();
        let room = room_label.clone();
        let batch = batch_label.clone();
        async move { chat.continue_collaboration(&room, &batch).await }
    });
    let second = tokio::spawn({
        let chat = chat.clone();
        let room = room_label.clone();
        let batch = batch_label.clone();
        async move { chat.continue_collaboration(&room, &batch).await }
    });
    tokio::time::sleep(Duration::from_millis(250)).await;
    sqlx::query("COMMIT").execute(&mut *lock).await.unwrap();
    drop(lock);

    let first = first.await.unwrap();
    let second = second.await.unwrap();
    assert_eq!(
        [&first, &second].iter().filter(|result| result.is_ok()).count(),
        1,
        "并发继续只能有一个成功：{first:?} / {second:?}"
    );
    let done = wait_batch(&app, room_id, |value| {
        value["assignments"][1]["status"] == "succeeded"
    })
    .await;
    assert_eq!(done["assignments"][1]["status"], "succeeded");
    assert_eq!(
        behavior.run_ids().len(),
        3,
        "只允许启动一次第二步运行：{:?}",
        behavior.run_ids()
    );
    assert!(behavior.run_ids().contains(&moderator_id));
}

#[tokio::test]
async fn stop_requested_waiting_batch_rejects_step_actions() {
    let behavior = Arc::new(Behavior::new(
        Arc::new(|ids| delegation_text(ids, true)),
        Arc::new(|_, _| review_stop("不应复核")),
        Arc::new(|agent_id| format!("成员 {agent_id} 完成")),
    ));
    let (app, room_id, _, _) = prepare(behavior.clone()).await;

    post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "请安排甲和乙" }),
    )
    .await;
    let waiting = wait_batch(&app, room_id, |value| {
        value["awaitingStep"] == true
            && value["assignments"][0]["status"] == "succeeded"
            && value["assignments"][1]["status"] == "queued"
    })
    .await;
    let batch_id = waiting["id"].as_i64().unwrap();
    let (_, requested) = app
        .state
        .collaboration_service
        .store
        .request_stop(batch_id)
        .await
        .unwrap()
        .unwrap();
    assert!(requested.stop_requested);
    assert!(requested.awaiting_step);

    for path in ["continue", "skip", "rework"] {
        let response = post(
            &app,
            &format!("/api/rooms/{room_id}/collaborations/{batch_id}/{path}"),
            Value::Null,
        )
        .await;
        assert_eq!(
            response.status,
            StatusCode::CONFLICT,
            "stop_requested 等待态 {path} 应返回 409：{:?}",
            response.body
        );
    }
}

#[tokio::test]
async fn stop_while_awaiting_finishes_immediately_and_skips_pending() {
    let behavior = Arc::new(Behavior::new(
        Arc::new(|ids| delegation_text(ids, true)),
        Arc::new(|_, _| review_stop("不应复核")),
        Arc::new(|agent_id| format!("成员 {agent_id} 完成")),
    ));
    let (app, room_id, a_id, _) = prepare(behavior.clone()).await;
    let moderator_id = behavior.ids.lock().unwrap().moderator;

    post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "请安排甲和乙" }),
    )
    .await;
    let waiting = wait_batch(&app, room_id, |value| {
        value["awaitingStep"] == true && value["assignments"][1]["status"] == "queued"
    })
    .await;
    let batch_id = waiting["id"].as_i64().unwrap();

    let stopped = post(
        &app,
        &format!("/api/rooms/{room_id}/collaborations/{batch_id}/stop"),
        Value::Null,
    )
    .await;
    assert_eq!(stopped.status, StatusCode::OK, "{:?}", stopped.body);
    assert_eq!(stopped.body["status"], "stopped");
    assert_eq!(stopped.body["assignments"][1]["status"], "skipped");
    assert_eq!(behavior.review_calls.load(Ordering::SeqCst), 0);
    assert_eq!(behavior.run_ids(), vec![moderator_id, a_id]);
}

#[tokio::test]
async fn request_stop_transitions_only_once() {
    let behavior = Arc::new(Behavior::new(
        Arc::new(|ids| delegation_text(ids, true)),
        Arc::new(|_, _| review_stop("不应复核")),
        Arc::new(|agent_id| format!("成员 {agent_id} 完成")),
    ));
    let (app, room_id, _, _) = prepare(behavior.clone()).await;

    post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "请安排甲和乙" }),
    )
    .await;
    let waiting = wait_batch(&app, room_id, |value| {
        value["awaitingStep"] == true
            && value["assignments"][0]["status"] == "succeeded"
            && value["assignments"][1]["status"] == "queued"
    })
    .await;
    let batch_id = waiting["id"].as_i64().unwrap();
    let store = &app.state.collaboration_service.store;

    let (first_transitioned, first) = store.request_stop(batch_id).await.unwrap().unwrap();
    assert!(first_transitioned);
    assert!(first.stop_requested);
    assert_eq!(first.status.as_str(), "running");

    let (second_transitioned, second) = store.request_stop(batch_id).await.unwrap().unwrap();
    assert!(!second_transitioned);
    assert!(second.stop_requested);
    assert_eq!(second.status.as_str(), "running");
}

#[tokio::test]
async fn concurrent_stops_while_awaiting_write_one_message_and_return_stopped() {
    let behavior = Arc::new(Behavior::new(
        Arc::new(|ids| delegation_text(ids, true)),
        Arc::new(|_, _| review_stop("不应复核")),
        Arc::new(|agent_id| format!("成员 {agent_id} 完成")),
    ));
    let (app, room_id, _, _) = prepare(behavior.clone()).await;

    post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "请安排甲和乙" }),
    )
    .await;
    let waiting = wait_batch(&app, room_id, |value| {
        value["awaitingStep"] == true
            && value["assignments"][0]["status"] == "succeeded"
            && value["assignments"][1]["status"] == "queued"
    })
    .await;
    let batch_id = waiting["id"].as_i64().unwrap();

    // 占住写锁，让两个停止请求都先读到 running，再依次执行条件更新。
    let mut lock = app.state.db.pool().acquire().await.unwrap();
    sqlx::query("BEGIN IMMEDIATE")
        .execute(&mut *lock)
        .await
        .unwrap();
    let service = app.state.collaboration_service.clone();
    let room_label = room_id.to_string();
    let batch_label = batch_id.to_string();
    let first = tokio::spawn({
        let service = service.clone();
        let room = room_label.clone();
        let batch = batch_label.clone();
        async move { service.stop(&room, &batch).await }
    });
    let second = tokio::spawn({
        let service = service.clone();
        let room = room_label.clone();
        let batch = batch_label.clone();
        async move { service.stop(&room, &batch).await }
    });
    tokio::time::sleep(Duration::from_millis(250)).await;
    sqlx::query("COMMIT").execute(&mut *lock).await.unwrap();
    drop(lock);

    let first = first.await.unwrap().unwrap();
    let second = second.await.unwrap().unwrap();
    for batch in [&first, &second] {
        assert_eq!(batch.status.as_str(), "stopped");
        assert_eq!(
            batch.stop_reason.map(|reason| reason.as_str()),
            Some("user_stop")
        );
        assert!(batch
            .assignments
            .iter()
            .all(|assignment| assignment.status.as_str() != "queued"));
    }

    let messages = get(&app, &format!("/api/rooms/{room_id}/messages")).await;
    let stopped_messages = messages
        .body
        .as_array()
        .unwrap()
        .iter()
        .filter(|message| {
            message["senderType"] == "system" && message["content"] == "主持人委派已停止。"
        })
        .count();
    assert_eq!(stopped_messages, 1);
}

#[tokio::test]
async fn concurrent_stops_while_running_request_stop_once() {
    let behavior = Arc::new(Behavior::new(
        Arc::new(|ids| delegation_text(ids, false)),
        Arc::new(|_, _| review_stop("完成。")),
        Arc::new(|agent_id| format!("成员 {agent_id} 完成")),
    ));
    let (app, room_id, a_id, _) = prepare(behavior.clone()).await;
    behavior.delay(a_id, 900);

    post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "请安排甲执行长任务" }),
    )
    .await;
    let running = wait_batch(&app, room_id, |value| {
        value["assignments"][0]["status"] == "running"
    })
    .await;
    let batch_id = running["id"].as_i64().unwrap();

    let mut lock = app.state.db.pool().acquire().await.unwrap();
    sqlx::query("BEGIN IMMEDIATE")
        .execute(&mut *lock)
        .await
        .unwrap();
    let service = app.state.collaboration_service.clone();
    let room_label = room_id.to_string();
    let batch_label = batch_id.to_string();
    let first = tokio::spawn({
        let service = service.clone();
        let room = room_label.clone();
        let batch = batch_label.clone();
        async move { service.stop(&room, &batch).await }
    });
    let second = tokio::spawn({
        let service = service.clone();
        let room = room_label.clone();
        let batch = batch_label.clone();
        async move { service.stop(&room, &batch).await }
    });
    tokio::time::sleep(Duration::from_millis(250)).await;
    sqlx::query("COMMIT").execute(&mut *lock).await.unwrap();
    drop(lock);

    let first = first.await.unwrap().unwrap();
    let second = second.await.unwrap().unwrap();
    for batch in [&first, &second] {
        assert_eq!(batch.status.as_str(), "running");
        assert!(batch.stop_requested);
    }

    let messages = get(&app, &format!("/api/rooms/{room_id}/messages")).await;
    let request_messages = messages
        .body
        .as_array()
        .unwrap()
        .iter()
        .filter(|message| {
            message["senderType"] == "system"
                && message["content"]
                    .as_str()
                    .is_some_and(|content| content.contains("已请求停止委派"))
        })
        .count();
    assert_eq!(request_messages, 1);

    wait_batch(&app, room_id, |value| value["status"] == "stopped").await;
    let messages = crate::common::wait_for_system_message(&app, room_id, "主持人委派已停止。").await;
    assert_eq!(
        messages
            .iter()
            .filter(|message| {
                message["senderType"] == "system" && message["content"] == "主持人委派已停止。"
            })
            .count(),
        1
    );
}

#[tokio::test]
async fn continue_skip_rework_errors_are_conflicts() {
    let behavior = Arc::new(Behavior::new(
        Arc::new(|ids| delegation_text(ids, false)),
        Arc::new(|_, _| review_stop("完成。")),
        Arc::new(|agent_id| format!("成员 {agent_id} 完成")),
    ));
    let (app, room_id, a_id, _) = prepare(behavior.clone()).await;
    behavior.delay(a_id, 250);

    post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "请安排甲执行长任务" }),
    )
    .await;
    let running = wait_batch(&app, room_id, |value| {
        value["assignments"][0]["status"] == "running"
    })
    .await;
    let batch_id = running["id"].as_i64().unwrap();

    for path in ["continue", "skip", "rework"] {
        let response = post(
            &app,
            &format!("/api/rooms/{room_id}/collaborations/{batch_id}/{path}"),
            Value::Null,
        )
        .await;
        assert_eq!(
            response.status,
            StatusCode::CONFLICT,
            "运行中 {path} 应返回 409：{:?}",
            response.body
        );
    }

    wait_batch(&app, room_id, |value| {
        value["awaitingStep"] == true
            && value["pendingAssignmentId"].is_null()
            && value["assignments"][0]["status"] == "succeeded"
    })
    .await;
    let long_note = "返".repeat(501);
    let invalid = post(
        &app,
        &format!("/api/rooms/{room_id}/collaborations/{batch_id}/rework"),
        json!({ "note": long_note }),
    )
    .await;
    assert_eq!(invalid.status, StatusCode::BAD_REQUEST);

    post(
        &app,
        &format!("/api/rooms/{room_id}/collaborations/{batch_id}/stop"),
        Value::Null,
    )
    .await;
    wait_batch(&app, room_id, |value| value["status"] == "stopped").await;
    for path in ["continue", "skip", "rework"] {
        let response = post(
            &app,
            &format!("/api/rooms/{room_id}/collaborations/{batch_id}/{path}"),
            Value::Null,
        )
        .await;
        assert_eq!(
            response.status,
            StatusCode::CONFLICT,
            "结束后的 {path} 应返回 409：{:?}",
            response.body
        );
    }
    let missing = post(
        &app,
        &format!("/api/rooms/{room_id}/collaborations/999999/continue"),
        Value::Null,
    )
    .await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
}
