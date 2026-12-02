mod common;

use std::sync::Arc;
use std::time::Duration;

use axum::http::StatusCode;
use common::{
    create_agent, get, post, post_empty, put, setup_with_adapter, wait_for_runs, TestApp,
};
use moon_server::adapters::{AdapterFactory, EventStream, HarnessAdapter};
use moon_server::domain::agent::{Agent, HarnessKind};
use moon_server::domain::run_event::{RunEvent, RunInput};
use moon_server::queue::{QueueJobInfo, QueueJobKind};
use serde_json::{json, Value};
use tokio::sync::Semaphore;
use tokio_stream::wrappers::ReceiverStream;

struct ImmediateAdapter {
    events: Vec<RunEvent>,
}

impl HarnessAdapter for ImmediateAdapter {
    fn kind(&self) -> HarnessKind {
        HarnessKind::Fake
    }

    fn run(&self, _input: RunInput) -> EventStream {
        let events = self.events.clone();
        Box::pin(tokio_stream::iter(
            events
                .into_iter()
                .map(Ok::<_, moon_server::error::AppError>),
        ))
    }
}

fn immediate_factory() -> AdapterFactory {
    Arc::new(|_agent: &Agent| {
        Ok(Arc::new(ImmediateAdapter {
            events: vec![
                RunEvent::TextDelta("收到".to_string()),
                RunEvent::Final("收到".to_string()),
            ],
        }))
    })
}

/// 首次运行阻塞到测试释放，用于制造「运行中 + 等待」状态。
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

async fn queue_body(app: &TestApp, room_id: i64) -> Value {
    let response = get(app, &format!("/api/rooms/{room_id}/queue")).await;
    assert_eq!(response.status, StatusCode::OK, "{:?}", response.body);
    response.body
}

fn count_state(body: &Value, state: &str) -> usize {
    body["jobs"]
        .as_array()
        .map(|jobs| jobs.iter().filter(|job| job["state"] == state).count())
        .unwrap_or(0)
}

fn waiting_labels(body: &Value) -> Vec<String> {
    body["jobs"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|job| job["state"] == "waiting")
        .map(|job| job["label"].as_str().unwrap().to_string())
        .collect()
}

async fn wait_for_queue<F>(app: &TestApp, room_id: i64, predicate: F) -> Value
where
    F: Fn(&Value) -> bool,
{
    for _ in 0..500 {
        let body = queue_body(app, room_id).await;
        if predicate(&body) {
            return body;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("队列状态未达到预期：{:?}", queue_body(app, room_id).await);
}

/// 全广播模式房间：不点名也会触发全部成员发言。
async fn create_all_room(app: &TestApp, name: &str, member_ids: &[i64]) -> i64 {
    let response = post(
        app,
        "/api/rooms",
        json!({
            "name": name,
            "workspaceDir": app.dir.path().to_string_lossy(),
            "memberIds": member_ids,
            "noMentionMode": "all",
            "permissionMode": "auto",
        }),
    )
    .await;
    assert_eq!(response.status, StatusCode::CREATED, "{:?}", response.body);
    response.body["id"].as_i64().unwrap()
}

#[tokio::test]
async fn chat_terminals_retained_and_cleaned_by_next_batch() {
    let app = setup_with_adapter(Some(immediate_factory())).await;
    let first = create_agent(&app, "甲").await["id"].as_i64().unwrap();
    let second = create_agent(&app, "乙").await["id"].as_i64().unwrap();
    let room_id = create_all_room(&app, "终态房", &[first, second]).await;

    let sent = post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "第一轮" }),
    )
    .await;
    assert_eq!(sent.status, StatusCode::ACCEPTED, "{:?}", sent.body);

    let body = wait_for_queue(&app, room_id, |body| {
        count_state(body, "done") == 2 && body["busy"] == false
    })
    .await;
    let jobs = body["jobs"].as_array().unwrap();
    assert_eq!(jobs.len(), 2, "终态任务应保留在快照：{body:?}");
    for job in jobs {
        assert_eq!(job["state"], "done", "{body:?}");
        assert_eq!(job["position"], 0, "终态不占等待位次");
        assert!(job["finishedAt"].as_i64().is_some(), "终态记录结束时间");
        assert!(job["batchIndex"].as_u64().is_some());
        assert!(job["batchTotal"].as_u64().is_some());
        assert!(job["error"].is_null());
    }
    let first_batch = jobs[0]["batchId"].as_i64().unwrap();
    let first_ids: Vec<i64> = jobs.iter().map(|job| job["id"].as_i64().unwrap()).collect();

    let sent = post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "第二轮" }),
    )
    .await;
    assert_eq!(sent.status, StatusCode::ACCEPTED, "{:?}", sent.body);
    wait_for_runs(&app, room_id, 4).await;

    let body = wait_for_queue(&app, room_id, |body| {
        body["jobs"].as_array().is_some_and(|jobs| {
            jobs.len() == 2 && jobs.iter().all(|job| job["state"] == "done")
        })
    })
    .await;
    let jobs = body["jobs"].as_array().unwrap();
    let second_batch = jobs[0]["batchId"].as_i64().unwrap();
    assert_ne!(
        second_batch, first_batch,
        "新批次入队应清理上一批终态：{body:?}"
    );
    let second_ids: Vec<i64> = jobs.iter().map(|job| job["id"].as_i64().unwrap()).collect();
    assert!(
        second_ids.iter().all(|id| !first_ids.contains(id)),
        "上一批终态条目应被移除：{body:?}"
    );
}

#[tokio::test]
async fn step_releases_one_waiting_job_and_stays_paused() {
    let app = setup_with_adapter(Some(immediate_factory())).await;
    let mut members = Vec::new();
    for name in ["一", "二", "三", "四", "五", "六", "七"] {
        members.push(create_agent(&app, name).await["id"].as_i64().unwrap());
    }
    let room_id = create_all_room(&app, "逐条房", &members).await;

    let sent = post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "大家好" }),
    )
    .await;
    assert_eq!(sent.status, StatusCode::ACCEPTED, "{:?}", sent.body);

    let body = wait_for_queue(&app, room_id, |body| {
        count_state(body, "done") == 5 && count_state(body, "waiting") == 2
    })
    .await;
    assert_eq!(body["paused"], true, "第 6 条前应自动暂停：{body:?}");
    assert_eq!(body["busy"], true, "仍有等待任务时 busy：{body:?}");

    let stepped = post_empty(&app, &format!("/api/rooms/{room_id}/queue/step")).await;
    assert_eq!(stepped.status, StatusCode::OK, "{:?}", stepped.body);
    let body = wait_for_queue(&app, room_id, |body| {
        count_state(body, "done") == 6 && count_state(body, "waiting") == 1
    })
    .await;
    assert_eq!(body["paused"], true, "逐条放行后保持暂停：{body:?}");

    tokio::time::sleep(Duration::from_millis(200)).await;
    let body = queue_body(&app, room_id).await;
    assert_eq!(
        count_state(&body, "waiting"),
        1,
        "一次 step 不能自动跑下一条：{body:?}"
    );

    let stepped = post_empty(&app, &format!("/api/rooms/{room_id}/queue/step")).await;
    assert_eq!(stepped.status, StatusCode::OK, "{:?}", stepped.body);
    let body = wait_for_queue(&app, room_id, |body| {
        count_state(body, "done") == 7 && count_state(body, "waiting") == 0
    })
    .await;
    assert_eq!(body["paused"], true, "逐条放行结束仍是暂停态：{body:?}");
    assert_eq!(body["busy"], false, "全部完成后空闲：{body:?}");
}

#[tokio::test]
async fn stop_all_cancels_waiting_and_keeps_finished() {
    let (factory, started, release) = gated_factory();
    let app = setup_with_adapter(Some(factory)).await;
    let first = create_agent(&app, "甲").await["id"].as_i64().unwrap();
    let second = create_agent(&app, "乙").await["id"].as_i64().unwrap();
    let room_id = create_all_room(&app, "停止全部房", &[first, second]).await;

    // 暂停后发消息：两条都停在等待。
    let paused = put(
        &app,
        &format!("/api/rooms/{room_id}/queue/pause"),
        json!({ "paused": true }),
    )
    .await;
    assert_eq!(paused.status, StatusCode::OK, "{:?}", paused.body);
    let sent = post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "大家好" }),
    )
    .await;
    assert_eq!(sent.status, StatusCode::ACCEPTED, "{:?}", sent.body);
    wait_for_queue(&app, room_id, |body| {
        count_state(body, "waiting") == 2 && body["paused"] == true
    })
    .await;

    // 逐条放行第一条并卡在闸门上，第二条继续等待。
    let stepped = post_empty(&app, &format!("/api/rooms/{room_id}/queue/step")).await;
    assert_eq!(stepped.status, StatusCode::OK, "{:?}", stepped.body);
    let _started = started.acquire().await.unwrap();
    wait_for_queue(&app, room_id, |body| {
        count_state(body, "running") == 1 && count_state(body, "waiting") == 1
    })
    .await;

    let stopped = post_empty(&app, &format!("/api/rooms/{room_id}/queue/stop-all")).await;
    assert_eq!(stopped.status, StatusCode::OK, "{:?}", stopped.body);
    assert_eq!(stopped.body["paused"], false, "停止全部后取消暂停");
    assert_eq!(count_state(&stopped.body, "waiting"), 0, "等待任务全部取消");
    assert_eq!(count_state(&stopped.body, "cancelled"), 1);

    // 放行被卡住的运行；取消标志使其以 cancelled 终态收尾。
    release.add_permits(1);
    let body = wait_for_queue(&app, room_id, |body| {
        body["busy"] == false && count_state(body, "cancelled") == 2
    })
    .await;
    for job in body["jobs"].as_array().unwrap() {
        assert_eq!(job["state"], "cancelled", "运行中与等待任务都应取消：{body:?}");
    }
}

#[tokio::test]
async fn move_reorders_waiting_jobs_and_rejects_invalid() {
    let app = setup_with_adapter(Some(immediate_factory())).await;
    let mut members = Vec::new();
    for name in ["一", "二", "三"] {
        members.push(create_agent(&app, name).await["id"].as_i64().unwrap());
    }
    let room_id = create_all_room(&app, "排序房", &members).await;

    let paused = put(
        &app,
        &format!("/api/rooms/{room_id}/queue/pause"),
        json!({ "paused": true }),
    )
    .await;
    assert_eq!(paused.status, StatusCode::OK, "{:?}", paused.body);
    let sent = post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "大家好" }),
    )
    .await;
    assert_eq!(sent.status, StatusCode::ACCEPTED, "{:?}", sent.body);
    let body = wait_for_queue(&app, room_id, |body| count_state(body, "waiting") == 3).await;
    assert_eq!(waiting_labels(&body), ["一", "二", "三"]);
    let third_id = body["jobs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|job| job["label"] == "三")
        .and_then(|job| job["id"].as_i64())
        .unwrap();
    let first_id = body["jobs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|job| job["label"] == "一")
        .and_then(|job| job["id"].as_i64())
        .unwrap();

    // 上移一位后顺序变化。
    let moved = post(
        &app,
        &format!("/api/rooms/{room_id}/queue/{third_id}/move"),
        json!({ "direction": "up" }),
    )
    .await;
    assert_eq!(moved.status, StatusCode::OK, "{:?}", moved.body);
    assert_eq!(waiting_labels(&moved.body), ["一", "三", "二"]);

    // 下移还原。
    let moved = post(
        &app,
        &format!("/api/rooms/{room_id}/queue/{third_id}/move"),
        json!({ "direction": "down" }),
    )
    .await;
    assert_eq!(moved.status, StatusCode::OK, "{:?}", moved.body);
    assert_eq!(waiting_labels(&moved.body), ["一", "二", "三"]);

    // 队首上移幂等。
    let moved = post(
        &app,
        &format!("/api/rooms/{room_id}/queue/{first_id}/move"),
        json!({ "direction": "up" }),
    )
    .await;
    assert_eq!(moved.status, StatusCode::OK, "{:?}", moved.body);
    assert_eq!(waiting_labels(&moved.body), ["一", "二", "三"]);

    // 非法方向。
    let invalid = post(
        &app,
        &format!("/api/rooms/{room_id}/queue/{first_id}/move"),
        json!({ "direction": "left" }),
    )
    .await;
    assert_eq!(invalid.status, StatusCode::BAD_REQUEST, "{:?}", invalid.body);

    // 非聊天任务不允许调整顺序。
    let queue = app.state.queue.clone();
    let discussion = {
        let queue = queue.clone();
        tokio::spawn(async move {
            queue
                .enqueue_managed(
                    room_id,
                    QueueJobInfo {
                        agent_id: None,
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
    let body = wait_for_queue(&app, room_id, |body| {
        body["jobs"]
            .as_array()
            .is_some_and(|jobs| jobs.iter().any(|job| job["kind"] == "discussion"))
    })
    .await;
    let discussion_id = body["jobs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|job| job["kind"] == "discussion")
        .and_then(|job| job["id"].as_i64())
        .unwrap();
    let rejected = post(
        &app,
        &format!("/api/rooms/{room_id}/queue/{discussion_id}/move"),
        json!({ "direction": "up" }),
    )
    .await;
    assert_eq!(
        rejected.status,
        StatusCode::BAD_REQUEST,
        "{:?}",
        rejected.body
    );
    assert!(rejected.body["error"]["message"]
        .as_str()
        .unwrap()
        .contains("只有聊天/主持人任务"));

    // 清理：恢复队列并等待讨论任务执行完。
    put(
        &app,
        &format!("/api/rooms/{room_id}/queue/pause"),
        json!({ "paused": false }),
    )
    .await;
    discussion.await.unwrap();
}

#[tokio::test]
async fn canceling_run_pauses_queue_until_step() {
    let (factory, started, release) = gated_factory();
    let app = setup_with_adapter(Some(factory)).await;
    let first = create_agent(&app, "甲").await["id"].as_i64().unwrap();
    let second = create_agent(&app, "乙").await["id"].as_i64().unwrap();
    let room_id = create_all_room(&app, "取消暂停房", &[first, second]).await;

    let sent = post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "大家好" }),
    )
    .await;
    assert_eq!(sent.status, StatusCode::ACCEPTED, "{:?}", sent.body);
    let _started = started.acquire().await.unwrap();
    wait_for_queue(&app, room_id, |body| {
        count_state(body, "running") == 1 && count_state(body, "waiting") == 1
    })
    .await;

    let runs = get(&app, &format!("/api/rooms/{room_id}/runs")).await;
    assert_eq!(runs.status, StatusCode::OK);
    let run_id = runs
        .body
        .as_array()
        .unwrap()
        .iter()
        .find(|run| run["status"] == "running")
        .and_then(|run| run["id"].as_i64())
        .unwrap();
    let cancelled = post_empty(&app, &format!("/api/rooms/{room_id}/runs/{run_id}/cancel")).await;
    assert_eq!(cancelled.status, StatusCode::OK, "{:?}", cancelled.body);

    // 停止运行后队列自动暂停，不自动跑下一位。
    let body = wait_for_queue(&app, room_id, |body| body["paused"] == true).await;
    assert_eq!(body["paused"], true, "停止运行后应暂停：{body:?}");

    // 放行被取消的运行；第二条仍等待且队列保持暂停。
    release.add_permits(1);
    let body = wait_for_queue(&app, room_id, |body| {
        count_state(body, "cancelled") == 1 && count_state(body, "running") == 0
    })
    .await;
    assert_eq!(body["paused"], true, "取消后不自动继续：{body:?}");
    assert_eq!(count_state(&body, "waiting"), 1);

    // 继续下一位只放行第二条。
    let stepped = post_empty(&app, &format!("/api/rooms/{room_id}/queue/step")).await;
    assert_eq!(stepped.status, StatusCode::OK, "{:?}", stepped.body);
    let _started = started.acquire().await.unwrap();
    release.add_permits(1);
    let body = wait_for_queue(&app, room_id, |body| {
        count_state(body, "done") == 1 && body["busy"] == false
    })
    .await;
    assert_eq!(body["paused"], true, "逐条放行后仍暂停：{body:?}");
    assert_eq!(count_state(&body, "cancelled"), 1);
}

#[tokio::test]
async fn failed_run_keeps_error_terminal_state() {
    let factory: AdapterFactory = Arc::new(|_agent: &Agent| {
        Ok(Arc::new(ImmediateAdapter {
            events: vec![RunEvent::Error("模型不可用".to_string())],
        }))
    });
    let app = setup_with_adapter(Some(factory)).await;
    let member = create_agent(&app, "甲").await["id"].as_i64().unwrap();
    let room_id = create_all_room(&app, "失败房", &[member]).await;

    let sent = post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "你好" }),
    )
    .await;
    assert_eq!(sent.status, StatusCode::ACCEPTED, "{:?}", sent.body);

    let body = wait_for_queue(&app, room_id, |body| count_state(body, "failed") == 1).await;
    let job = &body["jobs"][0];
    assert_eq!(job["state"], "failed", "{body:?}");
    assert!(job["finishedAt"].as_i64().is_some());
    assert!(
        job["error"].as_str().unwrap_or("").contains("模型不可用"),
        "失败终态带摘要：{body:?}"
    );
    assert_eq!(body["busy"], false);
}
