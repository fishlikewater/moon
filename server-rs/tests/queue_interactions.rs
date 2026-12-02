//! 排队消息编辑与插队的集成测试。
//!
//! 覆盖消息/队列/持久化行的一致性、运行中与非可编辑类型的错误边界，
//! 以及插队后的实际启动顺序。

mod common;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::Body;
use axum::http::{header, Method, Request, StatusCode};
use common::{create_agent, create_room, get, post, put, setup_with_adapter, TestApp};
use http_body_util::BodyExt;
use moon_server::adapters::{AdapterFactory, EventStream, HarnessAdapter};
use moon_server::domain::agent::{Agent, HarnessKind};
use moon_server::domain::run_event::{RunEvent, RunInput};
use moon_server::queue::{QueueJobInfo, QueueJobKind};
use moon_server::store::queue::QueueStore;
use serde_json::{json, Value};
use tokio::sync::Semaphore;
use tokio_stream::wrappers::ReceiverStream;
use tower::ServiceExt;

const BOUNDARY: &str = "moon-queue-test-boundary";

/// 记录运行输入并阻塞到测试释放，用于制造「运行中 + 排队」状态。
struct GatedRecordingAdapter {
    inputs: Arc<Mutex<Vec<String>>>,
    started: Arc<Semaphore>,
    release: Arc<Semaphore>,
}

impl HarnessAdapter for GatedRecordingAdapter {
    fn kind(&self) -> HarnessKind {
        HarnessKind::Fake
    }

    fn run(&self, input: RunInput) -> EventStream {
        self.inputs.lock().unwrap().push(input.prompt);
        let started = self.started.clone();
        let release = self.release.clone();
        let (sender, receiver) = tokio::sync::mpsc::channel(4);
        tokio::spawn(async move {
            started.add_permits(1);
            let _permit = release.acquire().await.unwrap();
            let _ = sender
                .send(Ok(RunEvent::Final("完成".to_string())))
                .await;
        });
        Box::pin(ReceiverStream::new(receiver))
    }
}

fn gated_recording_factory() -> (
    AdapterFactory,
    Arc<Mutex<Vec<String>>>,
    Arc<Semaphore>,
    Arc<Semaphore>,
) {
    let inputs = Arc::new(Mutex::new(Vec::new()));
    let started = Arc::new(Semaphore::new(0));
    let release = Arc::new(Semaphore::new(0));
    let factory_inputs = inputs.clone();
    let factory_started = started.clone();
    let factory_release = release.clone();
    let factory: AdapterFactory = Arc::new(move |_agent: &Agent| {
        Ok(Arc::new(GatedRecordingAdapter {
            inputs: factory_inputs.clone(),
            started: factory_started.clone(),
            release: factory_release.clone(),
        }))
    });
    (factory, inputs, started, release)
}

fn store_of(app: &TestApp) -> QueueStore {
    QueueStore::new(app.state.db.clone())
}

async fn queue_body(app: &TestApp, room_id: i64) -> Value {
    let response = get(app, &format!("/api/rooms/{room_id}/queue")).await;
    assert_eq!(response.status, StatusCode::OK, "{:?}", response.body);
    response.body
}

async fn wait_for_queue_len(app: &TestApp, room_id: i64, len: usize) -> Value {
    for _ in 0..200 {
        let body = queue_body(app, room_id).await;
        let active = body["jobs"].as_array().map(|jobs| {
            jobs.iter()
                .filter(|job| matches!(job["state"].as_str(), Some("waiting" | "running")))
                .count()
        });
        if active == Some(len) {
            return body;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("队列未达到 {len} 个活动任务");
}

fn queued_job(body: &Value) -> Value {
    body["jobs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|job| job["state"] == "waiting")
        .expect("应有排队任务")
        .clone()
}

async fn send_message(app: &TestApp, room_id: i64, payload: Value) -> Value {
    let response = post(
        app,
        &format!("/api/rooms/{room_id}/messages"),
        payload.clone(),
    )
    .await;
    assert_eq!(response.status, StatusCode::ACCEPTED, "{:?}", response.body);
    response.body
}

async fn send_raw(app: &TestApp, request: Request<Body>) -> (StatusCode, Value) {
    let response = app.router.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let body = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap()
    };
    (status, body)
}

async fn patch(app: &TestApp, uri: &str, body: Value) -> (StatusCode, Value) {
    let request = Request::builder()
        .method(Method::PATCH)
        .uri(uri)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(serde_json::to_vec(&body).unwrap()))
        .unwrap();
    send_raw(app, request).await
}

async fn upload_text(app: &TestApp, room_id: i64, file_name: &str) -> i64 {
    let mut body = Vec::new();
    body.extend_from_slice(format!("--{BOUNDARY}\r\n").as_bytes());
    body.extend_from_slice(
        format!("Content-Disposition: form-data; name=\"file\"; filename=\"{file_name}\"\r\n")
            .as_bytes(),
    );
    body.extend_from_slice(b"Content-Type: text/plain\r\n\r\n");
    body.extend_from_slice(b"attachment-body");
    body.extend_from_slice(format!("\r\n--{BOUNDARY}--\r\n").as_bytes());
    let request = Request::builder()
        .method(Method::POST)
        .uri(format!("/api/rooms/{room_id}/attachments"))
        .header(
            header::CONTENT_TYPE,
            format!("multipart/form-data; boundary={BOUNDARY}"),
        )
        .body(Body::from(body))
        .unwrap();
    let (status, body) = send_raw(app, request).await;
    assert_eq!(status, StatusCode::CREATED, "{body:?}");
    body["id"].as_i64().unwrap()
}

#[tokio::test]
async fn edit_queued_message_updates_message_queue_row_and_next_run() {
    let (factory, inputs, started, release) = gated_recording_factory();
    let app = setup_with_adapter(Some(factory)).await;
    let agent = create_agent(&app, "闸门").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let room = create_room(&app, "编辑房", &[agent_id]).await;
    let room_id = room["id"].as_i64().unwrap();

    send_message(&app, room_id, json!({ "content": "@闸门 第一条" })).await;
    let _started = started.acquire().await.unwrap();

    let second = send_message(&app, room_id, json!({ "content": "@闸门 原文本" })).await;
    let second_message_id = second["userMessage"]["id"].as_i64().unwrap();
    let body = wait_for_queue_len(&app, room_id, 2).await;
    let queued = queued_job(&body);
    assert_eq!(queued["messageId"].as_i64(), Some(second_message_id));

    let (status, edited) = patch(
        &app,
        &format!("/api/rooms/{room_id}/queue/{}", queued["id"]),
        json!({ "content": "@闸门 改后的内容" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{edited:?}");
    assert_eq!(edited["id"], queued["id"]);
    assert_eq!(edited["messageId"].as_i64(), Some(second_message_id));
    assert_eq!(edited["state"], "waiting");

    let messages = get(&app, &format!("/api/rooms/{room_id}/messages")).await;
    let target = messages
        .body
        .as_array()
        .unwrap()
        .iter()
        .find(|message| message["id"] == second_message_id)
        .expect("编辑后的消息应仍在列表");
    assert_eq!(target["content"], "@闸门 改后的内容");

    let rows = store_of(&app).list_pending().await.unwrap();
    assert_eq!(rows.len(), 1, "只剩排队中的第二条待执行行");
    assert_eq!(rows[0].instruction, "@闸门 改后的内容");
    assert_eq!(rows[0].message_id, Some(second_message_id));

    // 释放第一条；第二条启动时使用编辑后的指令。
    release.add_permits(1);
    let _second_started = started.acquire().await.unwrap();
    let prompts = inputs.lock().unwrap().clone();
    assert_eq!(prompts.len(), 2, "{prompts:?}");
    assert!(
        prompts[1].contains("改后的内容"),
        "运行应使用编辑后的指令：{prompts:?}"
    );
    release.add_permits(1);
    wait_for_queue_len(&app, room_id, 0).await;
}

#[tokio::test]
async fn edit_running_and_unknown_jobs_are_rejected() {
    let (factory, _inputs, started, release) = gated_recording_factory();
    let app = setup_with_adapter(Some(factory)).await;
    let agent = create_agent(&app, "运行中").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let room = create_room(&app, "运行编辑房", &[agent_id]).await;
    let room_id = room["id"].as_i64().unwrap();

    send_message(&app, room_id, json!({ "content": "@运行中 第一条" })).await;
    let _started = started.acquire().await.unwrap();
    let running = queue_body(&app, room_id).await;
    let running_job = &running["jobs"][0];

    let (status, body) = patch(
        &app,
        &format!("/api/rooms/{room_id}/queue/{}", running_job["id"]),
        json!({ "content": "改运行中" }),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body:?}");
    assert_eq!(body["error"]["code"], "CONSTRAINT_VIOLATION");

    let other = create_room(&app, "别处", &[]).await;
    let other_id = other["id"].as_i64().unwrap();
    let (status, body) = patch(
        &app,
        &format!("/api/rooms/{other_id}/queue/{}", running_job["id"]),
        json!({ "content": "跨房间" }),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body:?}");

    let (status, body) = patch(
        &app,
        &format!("/api/rooms/{room_id}/queue/9999"),
        json!({ "content": "不存在" }),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body:?}");

    release.add_permits(1);
    wait_for_queue_len(&app, room_id, 0).await;
}

#[tokio::test]
async fn edit_rejects_attachments_replies_blank_and_non_chat_jobs() {
    let (factory, _inputs, started, release) = gated_recording_factory();
    let app = setup_with_adapter(Some(factory)).await;
    let agent = create_agent(&app, "边界").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let room = create_room(&app, "边界房", &[agent_id]).await;
    let room_id = room["id"].as_i64().unwrap();

    let first = send_message(&app, room_id, json!({ "content": "@边界 第一条" })).await;
    let first_message_id = first["userMessage"]["id"].as_i64().unwrap();
    let _started = started.acquire().await.unwrap();

    let attachment_id = upload_text(&app, room_id, "note.txt").await;
    send_message(
        &app,
        room_id,
        json!({
            "content": "@边界 带附件",
            "attachmentIds": [attachment_id],
        }),
    )
    .await;
    send_message(
        &app,
        room_id,
        json!({
            "content": "@边界 回复引用",
            "replyToId": first_message_id,
        }),
    )
    .await;
    let body = wait_for_queue_len(&app, room_id, 3).await;
    let jobs = body["jobs"].as_array().unwrap();
    assert_eq!(jobs.len(), 3, "{body:?}");
    let attachment_job = jobs
        .iter()
        .find(|job| job["state"] == "waiting" && job["messageId"].as_i64() != Some(first_message_id))
        .expect("应有附件或回复任务");
    let queued_jobs: Vec<&Value> = jobs.iter().filter(|job| job["state"] == "waiting").collect();
    assert_eq!(queued_jobs.len(), 2);

    // 空白正文先于任务类型校验。
    let (status, body) = patch(
        &app,
        &format!("/api/rooms/{room_id}/queue/{}", attachment_job["id"]),
        json!({ "content": "   " }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body:?}");

    // 两条排队任务分别带附件/回复引用，都不能编辑。
    for job in queued_jobs {
        let (status, body) = patch(
            &app,
            &format!("/api/rooms/{room_id}/queue/{}", job["id"]),
            json!({ "content": "改不了" }),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body:?}");
        assert!(
            body["error"]["message"]
                .as_str()
                .unwrap()
                .contains("不支持编辑"),
            "{body:?}"
        );
    }

    // 非聊天/主持人任务：注册一个编排任务到同一房间。
    let queue = app.state.queue.clone();
    let (task_done, task_wait) = tokio::sync::oneshot::channel::<()>();
    let task_wait = Arc::new(tokio::sync::Mutex::new(Some(task_wait)));
    let task = {
        let queue = queue.clone();
        let task_wait = task_wait.clone();
        tokio::spawn(async move {
            queue
                .enqueue_managed(
                    room_id,
                    QueueJobInfo {
                        agent_id: Some(agent_id),
                        label: "编排".to_string(),
                        kind: QueueJobKind::Task,
                        cancelable: false,
                        message_id: None,
                        instruction: None,
                        ticket: None,
                        batch: None,
                        outcome: None,
                    },
                    || async move {
                        let wait = task_wait.lock().await.take().unwrap();
                        let _ = wait.await;
                    },
                )
                .await
        })
    };
    let body = wait_for_queue_len(&app, room_id, 4).await;
    let task_job = body["jobs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|job| job["kind"] == "task")
        .expect("应有编排任务")
        .clone();
    assert!(task_job["messageId"].is_null(), "非聊天任务不携带 messageId");
    let (status, body) = patch(
        &app,
        &format!("/api/rooms/{room_id}/queue/{}", task_job["id"]),
        json!({ "content": "编排不能编辑" }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body:?}");

    release.add_permits(1);
    let _attachment_started = started.acquire().await.unwrap();
    release.add_permits(1);
    let _reply_started = started.acquire().await.unwrap();
    release.add_permits(1);
    // 编排任务不经过 adapter；丢弃 sender 让它立即结束。
    drop(task_done);
    task.await.unwrap();
    wait_for_queue_len(&app, room_id, 0).await;
}

#[tokio::test]
async fn promote_reorders_queue_and_changes_next_run() {
    let (factory, inputs, started, release) = gated_recording_factory();
    let app = setup_with_adapter(Some(factory)).await;
    let agent = create_agent(&app, "插队").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let room = create_room(&app, "插队房", &[agent_id]).await;
    let room_id = room["id"].as_i64().unwrap();

    send_message(&app, room_id, json!({ "content": "@插队 第一条" })).await;
    let _started = started.acquire().await.unwrap();
    let second = send_message(&app, room_id, json!({ "content": "@插队 第二条" })).await;
    let third = send_message(&app, room_id, json!({ "content": "@插队 第三条" })).await;
    let second_message_id = second["userMessage"]["id"].as_i64().unwrap();
    let third_message_id = third["userMessage"]["id"].as_i64().unwrap();

    let body = wait_for_queue_len(&app, room_id, 3).await;
    let queued = queued_job(&body);
    let queued_jobs: Vec<&Value> = body["jobs"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|job| job["state"] == "waiting")
        .collect();
    assert_eq!(queued_jobs.len(), 2);
    assert_eq!(queued_jobs[0]["messageId"].as_i64(), Some(second_message_id));
    assert_eq!(queued_jobs[1]["position"], 2);

    // 把最后一条插到队首。
    let third_job = queued_jobs
        .iter()
        .find(|job| job["messageId"].as_i64() == Some(third_message_id))
        .unwrap();
    let response = post(
        &app,
        &format!("/api/rooms/{room_id}/queue/{}/promote", third_job["id"]),
        Value::Null,
    )
    .await;
    assert_eq!(response.status, StatusCode::OK, "{:?}", response.body);
    let promoted: Vec<&Value> = response.body["jobs"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|job| job["state"] == "waiting")
        .collect();
    assert_eq!(promoted[0]["messageId"].as_i64(), Some(third_message_id));
    assert_eq!(promoted[0]["position"], 1);
    assert_eq!(promoted[1]["messageId"].as_i64(), Some(second_message_id));
    assert!(queued["id"].as_u64() != third_job["id"].as_u64());

    // 已是队首：幂等成功。
    let again = post(
        &app,
        &format!("/api/rooms/{room_id}/queue/{}/promote", third_job["id"]),
        Value::Null,
    )
    .await;
    assert_eq!(again.status, StatusCode::OK, "{:?}", again.body);
    assert_eq!(again.body["jobs"][1]["messageId"].as_i64(), Some(third_message_id));

    release.add_permits(1);
    let _third_started = started.acquire().await.unwrap();
    let prompts = inputs.lock().unwrap().clone();
    assert!(
        prompts[1].contains("第三条"),
        "插队任务应下一条启动：{prompts:?}"
    );
    release.add_permits(1);
    let _second_started = started.acquire().await.unwrap();
    release.add_permits(1);
    wait_for_queue_len(&app, room_id, 0).await;
}

#[tokio::test]
async fn promote_during_pause_decides_next_run_after_resume() {
    let (factory, inputs, started, release) = gated_recording_factory();
    let app = setup_with_adapter(Some(factory)).await;
    let agent = create_agent(&app, "暂停插队").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let room = create_room(&app, "暂停插队房", &[agent_id]).await;
    let room_id = room["id"].as_i64().unwrap();

    let paused = put(
        &app,
        &format!("/api/rooms/{room_id}/queue/pause"),
        json!({ "paused": true }),
    )
    .await;
    assert_eq!(paused.status, StatusCode::OK, "{:?}", paused.body);

    let first = send_message(&app, room_id, json!({ "content": "@暂停插队 第一条" })).await;
    let first_message_id = first["userMessage"]["id"].as_i64().unwrap();
    let second = send_message(&app, room_id, json!({ "content": "@暂停插队 第二条" })).await;
    let second_message_id = second["userMessage"]["id"].as_i64().unwrap();

    let body = wait_for_queue_len(&app, room_id, 2).await;
    assert_eq!(body["paused"], true, "{body:?}");
    let jobs = body["jobs"].as_array().unwrap();
    assert_eq!(jobs[0]["messageId"].as_i64(), Some(first_message_id));
    assert_eq!(jobs[0]["position"], 1);
    assert_eq!(jobs[1]["position"], 2);

    // 暂停期间队首已持有房间锁却停在闸门前；插队必须改变恢复后的启动顺序，
    // 而不是只改快照编号。
    let promoted = post(
        &app,
        &format!("/api/rooms/{room_id}/queue/{}/promote", jobs[1]["id"]),
        Value::Null,
    )
    .await;
    assert_eq!(promoted.status, StatusCode::OK, "{:?}", promoted.body);
    let promoted_jobs = promoted.body["jobs"].as_array().unwrap();
    assert_eq!(
        promoted_jobs[0]["messageId"].as_i64(),
        Some(second_message_id)
    );
    assert_eq!(promoted_jobs[0]["position"], 1);
    assert_eq!(promoted_jobs[1]["messageId"].as_i64(), Some(first_message_id));
    assert_eq!(promoted_jobs[1]["position"], 2);

    let resumed = put(
        &app,
        &format!("/api/rooms/{room_id}/queue/pause"),
        json!({ "paused": false }),
    )
    .await;
    assert_eq!(resumed.status, StatusCode::OK, "{:?}", resumed.body);

    let _first_started = started.acquire().await.unwrap();
    let prompts = inputs.lock().unwrap().clone();
    assert!(
        prompts[0].contains("第二条"),
        "恢复后应先运行插队任务：{prompts:?}"
    );
    release.add_permits(1);

    let _second_started = started.acquire().await.unwrap();
    let prompts = inputs.lock().unwrap().clone();
    assert!(
        prompts[1].contains("第一条"),
        "原队首随后运行：{prompts:?}"
    );
    release.add_permits(1);
    wait_for_queue_len(&app, room_id, 0).await;
}

#[tokio::test]
async fn promote_error_cases_keep_queue_unchanged() {
    let (factory, _inputs, started, release) = gated_recording_factory();
    let app = setup_with_adapter(Some(factory)).await;
    let agent = create_agent(&app, "插队边界").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let room = create_room(&app, "插队边界房", &[agent_id]).await;
    let room_id = room["id"].as_i64().unwrap();

    send_message(&app, room_id, json!({ "content": "@插队边界 第一条" })).await;
    let _started = started.acquire().await.unwrap();
    send_message(&app, room_id, json!({ "content": "@插队边界 第二条" })).await;
    let body = wait_for_queue_len(&app, room_id, 2).await;
    let running_job = body["jobs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|job| job["state"] == "running")
        .expect("应有运行中任务")
        .clone();
    let queued = queued_job(&body);

    let running = post(
        &app,
        &format!("/api/rooms/{room_id}/queue/{}/promote", running_job["id"]),
        Value::Null,
    )
    .await;
    assert_eq!(running.status, StatusCode::CONFLICT, "{:?}", running.body);

    let missing = post(
        &app,
        &format!("/api/rooms/{room_id}/queue/9999/promote"),
        Value::Null,
    )
    .await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND, "{:?}", missing.body);

    // 不可插队类型：讨论任务。
    let queue = app.state.queue.clone();
    let discussion = {
        let queue = queue.clone();
        tokio::spawn(async move {
            queue
                .enqueue_managed(
                    room_id,
                    QueueJobInfo {
                        agent_id: Some(agent_id),
                        label: "讨论".to_string(),
                        kind: QueueJobKind::Discussion,
                        cancelable: false,
                        message_id: None,
                        instruction: None,
                        ticket: None,
                        batch: None,
                        outcome: None,
                    },
                    || async {},
                )
                .await
        })
    };
    let body = wait_for_queue_len(&app, room_id, 3).await;
    let discussion_job = body["jobs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|job| job["kind"] == "discussion")
        .expect("应有讨论任务")
        .clone();
    let rejected = post(
        &app,
        &format!(
            "/api/rooms/{room_id}/queue/{}/promote",
            discussion_job["id"]
        ),
        Value::Null,
    )
    .await;
    assert_eq!(rejected.status, StatusCode::BAD_REQUEST, "{:?}", rejected.body);

    // 队列顺序未被错误请求改变。
    let snapshot = queue_body(&app, room_id).await;
    let queued_after: Vec<&Value> = snapshot["jobs"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|job| job["state"] == "waiting")
        .collect();
    assert_eq!(queued_after[0]["messageId"], queued["messageId"]);

    release.add_permits(1);
    let _second_started = started.acquire().await.unwrap();
    release.add_permits(1);
    // 讨论任务不经过 adapter，直接完成。
    discussion.await.unwrap().unwrap();
    wait_for_queue_len(&app, room_id, 0).await;
}
