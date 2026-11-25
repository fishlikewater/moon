//! 发送幂等键：同一房间同一键只落一条消息、只启动一次运行。

mod common;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use axum::http::StatusCode;
use common::{create_agent, create_room, get, post, setup_with_adapter, wait_for_runs, TestApp};
use moon_server::adapters::{AdapterFactory, EventStream, HarnessAdapter};
use moon_server::domain::agent::{Agent, HarnessKind};
use moon_server::domain::run_event::{RunEvent, RunInput};
use serde_json::{json, Value};
use tokio::sync::Semaphore;
use tokio_stream::wrappers::ReceiverStream;

/// 立即返回最终文本并统计被启动的次数。
struct CountingAdapter {
    runs: Arc<AtomicUsize>,
}

impl HarnessAdapter for CountingAdapter {
    fn kind(&self) -> HarnessKind {
        HarnessKind::Fake
    }

    fn run(&self, _input: RunInput) -> EventStream {
        self.runs.fetch_add(1, Ordering::SeqCst);
        Box::pin(tokio_stream::iter(vec![Ok::<_, moon_server::error::AppError>(
            RunEvent::Final("完成".to_string()),
        )]))
    }
}

fn counting_factory() -> (AdapterFactory, Arc<AtomicUsize>) {
    let runs = Arc::new(AtomicUsize::new(0));
    let factory_runs = runs.clone();
    let factory: AdapterFactory = Arc::new(move |_agent: &Agent| {
        Ok(Arc::new(CountingAdapter {
            runs: factory_runs.clone(),
        }))
    });
    (factory, runs)
}

/// 首次运行阻塞到测试释放，用于证明重放没有追加队列任务。
struct GatedAdapter {
    started: Arc<Semaphore>,
    release: Arc<Semaphore>,
}

impl HarnessAdapter for GatedAdapter {
    fn kind(&self) -> HarnessKind {
        HarnessKind::Fake
    }

    fn run(&self, _input: RunInput) -> EventStream {
        let started = self.started.clone();
        let release = self.release.clone();
        let (sender, receiver) = tokio::sync::mpsc::channel(4);
        tokio::spawn(async move {
            started.add_permits(1);
            let _permit = release.acquire().await.unwrap();
            let _ = sender.send(Ok(RunEvent::Final("完成".to_string()))).await;
        });
        Box::pin(ReceiverStream::new(receiver))
    }
}

fn gated_factory() -> (AdapterFactory, Arc<Semaphore>, Arc<Semaphore>) {
    let started = Arc::new(Semaphore::new(0));
    let release = Arc::new(Semaphore::new(0));
    let factory_started = started.clone();
    let factory_release = release.clone();
    let factory: AdapterFactory = Arc::new(move |_agent: &Agent| {
        Ok(Arc::new(GatedAdapter {
            started: factory_started.clone(),
            release: factory_release.clone(),
        }))
    });
    (factory, started, release)
}

async fn room_with_agent(app: &TestApp, name: &str) -> (i64, i64) {
    let agent = create_agent(app, name).await;
    let agent_id = agent["id"].as_i64().unwrap();
    let room = create_room(app, &format!("{name}的房间"), &[agent_id]).await;
    (room["id"].as_i64().unwrap(), agent_id)
}

async fn user_messages(app: &TestApp, room_id: i64) -> Vec<Value> {
    let response = get(app, &format!("/api/rooms/{room_id}/messages")).await;
    assert_eq!(response.status, StatusCode::OK, "{:?}", response.body);
    response
        .body
        .as_array()
        .unwrap()
        .iter()
        .filter(|message| message["senderType"] == "user")
        .cloned()
        .collect()
}

async fn queue_len(app: &TestApp, room_id: i64) -> usize {
    let response = get(app, &format!("/api/rooms/{room_id}/queue")).await;
    assert_eq!(response.status, StatusCode::OK, "{:?}", response.body);
    response.body["jobs"].as_array().map(Vec::len).unwrap_or(0)
}

#[tokio::test]
async fn repeated_key_returns_same_message_and_single_run() {
    let (factory, run_count) = counting_factory();
    let app = setup_with_adapter(Some(factory)).await;
    let (room_id, _) = room_with_agent(&app, "幂等").await;
    let uri = format!("/api/rooms/{room_id}/messages");
    let body = json!({ "content": "@幂等 你好", "idempotencyKey": "key-1" });

    let first = post(&app, &uri, body.clone()).await;
    assert_eq!(first.status, StatusCode::ACCEPTED, "{:?}", first.body);
    assert_eq!(first.body["idempotentReplay"], false);
    let first_id = first.body["userMessage"]["id"].as_i64().unwrap();
    assert_eq!(first.body["userMessage"]["content"], "@幂等 你好");

    let runs = wait_for_runs(&app, room_id, 1).await;
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0]["status"], "succeeded");
    assert_eq!(run_count.load(Ordering::SeqCst), 1);

    let replay = post(&app, &uri, body).await;
    assert_eq!(replay.status, StatusCode::OK, "{:?}", replay.body);
    assert_eq!(replay.body["idempotentReplay"], true);
    assert_eq!(replay.body["userMessage"]["id"], first_id);

    let messages = user_messages(&app, room_id).await;
    assert_eq!(messages.len(), 1, "重放不能新增用户消息：{messages:?}");
    // 重放不重新入队：等待窗口结束后仍然只有一次运行。
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(run_count.load(Ordering::SeqCst), 1);
    assert_eq!(wait_for_runs(&app, room_id, 1).await.len(), 1);
}

#[tokio::test]
async fn concurrent_same_key_creates_one_message_and_one_run() {
    let (factory, run_count) = counting_factory();
    let app = setup_with_adapter(Some(factory)).await;
    let (room_id, _) = room_with_agent(&app, "并发").await;
    let uri = format!("/api/rooms/{room_id}/messages");
    let body = json!({ "content": "@并发 同键并发", "idempotencyKey": "race-key" });

    let (first, second) = tokio::join!(
        post(&app, &uri, body.clone()),
        post(&app, &uri, body.clone())
    );
    let mut statuses = vec![first.status.as_u16(), second.status.as_u16()];
    statuses.sort_unstable();
    assert_eq!(statuses, vec![200, 202], "{:?} / {:?}", first.body, second.body);
    assert_eq!(
        first.body["userMessage"]["id"],
        second.body["userMessage"]["id"],
        "两个请求必须返回同一条消息"
    );

    let messages = user_messages(&app, room_id).await;
    assert_eq!(messages.len(), 1, "并发同键只能有一条用户消息：{messages:?}");
    assert_eq!(wait_for_runs(&app, room_id, 1).await.len(), 1);
    assert_eq!(run_count.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn replay_while_run_pending_does_not_enqueue() {
    let (factory, started, release) = gated_factory();
    let app = setup_with_adapter(Some(factory)).await;
    let (room_id, _) = room_with_agent(&app, "闸门").await;
    let uri = format!("/api/rooms/{room_id}/messages");
    let body = json!({ "content": "@闸门 第一条", "idempotencyKey": "pending-key" });

    let first = post(&app, &uri, body.clone()).await;
    assert_eq!(first.status, StatusCode::ACCEPTED, "{:?}", first.body);
    let _started = started.acquire().await.unwrap();
    assert_eq!(queue_len(&app, room_id).await, 1);

    let replay = post(&app, &uri, body).await;
    assert_eq!(replay.status, StatusCode::OK, "{:?}", replay.body);
    assert_eq!(replay.body["idempotentReplay"], true);
    assert_eq!(
        queue_len(&app, room_id).await,
        1,
        "重放不能追加队列任务"
    );

    release.add_permits(1);
    let runs = wait_for_runs(&app, room_id, 1).await;
    assert_eq!(runs.len(), 1);
}

#[tokio::test]
async fn same_key_with_changed_payload_conflicts() {
    let (factory, _) = counting_factory();
    let app = setup_with_adapter(Some(factory)).await;
    let (room_id, _) = room_with_agent(&app, "冲突").await;
    let uri = format!("/api/rooms/{room_id}/messages");
    let first = post(
        &app,
        &uri,
        json!({ "content": "@冲突 第一条", "idempotencyKey": "conflict-key" }),
    )
    .await;
    assert_eq!(first.status, StatusCode::ACCEPTED, "{:?}", first.body);
    let first_id = first.body["userMessage"]["id"].as_i64().unwrap();

    let changed_content = post(
        &app,
        &uri,
        json!({ "content": "@冲突 第二条", "idempotencyKey": "conflict-key" }),
    )
    .await;
    assert_eq!(
        changed_content.status,
        StatusCode::CONFLICT,
        "{:?}",
        changed_content.body
    );
    assert_eq!(
        changed_content.body["error"]["code"],
        "CONSTRAINT_VIOLATION"
    );

    let changed_reply = post(
        &app,
        &uri,
        json!({
            "content": "@冲突 第一条",
            "idempotencyKey": "conflict-key",
            "replyToId": first_id,
        }),
    )
    .await;
    assert_eq!(
        changed_reply.status,
        StatusCode::CONFLICT,
        "{:?}",
        changed_reply.body
    );

    let messages = user_messages(&app, room_id).await;
    assert_eq!(messages.len(), 1);
}

#[tokio::test]
async fn invalid_keys_are_rejected() {
    let (factory, _) = counting_factory();
    let app = setup_with_adapter(Some(factory)).await;
    let (room_id, _) = room_with_agent(&app, "校验").await;
    let uri = format!("/api/rooms/{room_id}/messages");

    for key in [json!(""), json!("   "), json!(12)] {
        let response = post(
            &app,
            &uri,
            json!({ "content": "@校验 你好", "idempotencyKey": key }),
        )
        .await;
        assert_eq!(
            response.status,
            StatusCode::BAD_REQUEST,
            "key={key:?} -> {:?}",
            response.body
        );
        assert_eq!(response.body["error"]["code"], "VALIDATION_FAILED");
    }

    let too_long = post(
        &app,
        &uri,
        json!({ "content": "@校验 你好", "idempotencyKey": "k".repeat(129) }),
    )
    .await;
    assert_eq!(too_long.status, StatusCode::BAD_REQUEST, "{:?}", too_long.body);

    // 边界长度可用，且首尾空白会被裁剪。
    let max_len = post(
        &app,
        &uri,
        json!({ "content": "@校验 你好", "idempotencyKey": format!(" {} ", "k".repeat(128)) }),
    )
    .await;
    assert_eq!(max_len.status, StatusCode::ACCEPTED, "{:?}", max_len.body);
}

#[tokio::test]
async fn replay_does_not_revalidate_attachments() {
    let (factory, _) = counting_factory();
    let app = setup_with_adapter(Some(factory)).await;
    let (room_id, _) = room_with_agent(&app, "重放附件").await;
    let uri = format!("/api/rooms/{room_id}/messages");
    let first = post(
        &app,
        &uri,
        json!({ "content": "@重放附件 你好", "idempotencyKey": "attach-key" }),
    )
    .await;
    assert_eq!(first.status, StatusCode::ACCEPTED, "{:?}", first.body);

    // 重试时重新上传失败/附件已被清理也不影响重放：键命中即返回原消息。
    let replay = post(
        &app,
        &uri,
        json!({
            "content": "@重放附件 你好",
            "idempotencyKey": "attach-key",
            "attachmentIds": [999_999],
        }),
    )
    .await;
    assert_eq!(replay.status, StatusCode::OK, "{:?}", replay.body);
    assert_eq!(replay.body["idempotentReplay"], true);
    assert_eq!(user_messages(&app, room_id).await.len(), 1);
}

#[tokio::test]
async fn keys_are_scoped_per_room() {
    let (factory, _) = counting_factory();
    let app = setup_with_adapter(Some(factory)).await;
    let agent = create_agent(&app, "跨房").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let room_a = create_room(&app, "房间 A", &[agent_id]).await;
    let room_b = create_room(&app, "房间 B", &[agent_id]).await;
    let room_a_id = room_a["id"].as_i64().unwrap();
    let room_b_id = room_b["id"].as_i64().unwrap();

    let body = json!({ "content": "@跨房 同键", "idempotencyKey": "shared-key" });
    let first = post(&app, &format!("/api/rooms/{room_a_id}/messages"), body.clone()).await;
    let second = post(&app, &format!("/api/rooms/{room_b_id}/messages"), body).await;
    assert_eq!(first.status, StatusCode::ACCEPTED, "{:?}", first.body);
    assert_eq!(second.status, StatusCode::ACCEPTED, "{:?}", second.body);
    assert_ne!(
        first.body["userMessage"]["id"],
        second.body["userMessage"]["id"]
    );

    assert_eq!(user_messages(&app, room_a_id).await.len(), 1);
    assert_eq!(user_messages(&app, room_b_id).await.len(), 1);
}
