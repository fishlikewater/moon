//! 运行取消集成测试：终态、消息保留、系统消息、幂等与 404。

mod common;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::http::StatusCode;
use common::{create_agent, create_room, get, post, post_empty, setup_with_adapter, TestApp};
use moon_server::adapters::{AdapterFactory, EventStream, HarnessAdapter};
use moon_server::domain::agent::HarnessKind;
use moon_server::domain::interaction::InteractionBroker;
use moon_server::domain::run_event::{RunEvent, RunInput};
use serde_json::{json, Value};

/// 持续输出直到取消或 5 秒上限的适配器；用于观察运行中途停止。
struct SlowAdapter;

impl HarnessAdapter for SlowAdapter {
    fn kind(&self) -> HarnessKind {
        HarnessKind::Fake
    }

    fn run(&self, input: RunInput) -> EventStream {
        self.start(input, None)
    }

    fn run_with_interactions(
        &self,
        input: RunInput,
        _interactions: Option<Arc<dyn InteractionBroker>>,
        cancel: Option<Arc<AtomicBool>>,
    ) -> EventStream {
        self.start(input, cancel)
    }
}

impl SlowAdapter {
    fn start(&self, _input: RunInput, cancel: Option<Arc<AtomicBool>>) -> EventStream {
        let (sender, receiver) = tokio::sync::mpsc::channel(16);
        tokio::spawn(async move {
            let _ = sender
                .send(Ok(RunEvent::TextDelta("部分输出".to_string())))
                .await;
            let started = Instant::now();
            loop {
                if cancel
                    .as_ref()
                    .is_some_and(|flag| flag.load(Ordering::Relaxed))
                {
                    return;
                }
                if started.elapsed() > Duration::from_secs(5) {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        });
        Box::pin(tokio_stream::wrappers::ReceiverStream::new(receiver))
    }
}

fn slow_factory() -> AdapterFactory {
    Arc::new(|_agent| Ok(Arc::new(SlowAdapter) as Arc<dyn HarnessAdapter>))
}

async fn room_runs(app: &TestApp, room_id: i64) -> Vec<Value> {
    get(app, &format!("/api/rooms/{room_id}/runs"))
        .await
        .body
        .as_array()
        .cloned()
        .unwrap_or_default()
}

async fn wait_for_status(
    app: &TestApp,
    room_id: i64,
    run_id: i64,
    status: &str,
) -> Value {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(run) = room_runs(app, room_id)
            .await
            .into_iter()
            .find(|run| run["id"].as_i64() == Some(run_id) && run["status"] == status)
        {
            return run;
        }
        assert!(Instant::now() < deadline, "等待运行状态超时：{status}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test]
async fn cancel_running_run_marks_interrupted_and_keeps_output() {
    let app = setup_with_adapter(Some(slow_factory())).await;
    let agent = create_agent(&app, "慢速").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let room = create_room(&app, "取消房间", &[agent_id]).await;
    let room_id = room["id"].as_i64().unwrap();

    let sent = post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "@慢速 开始" }),
    )
    .await;
    assert_eq!(sent.status, StatusCode::ACCEPTED, "{:?}", sent.body);

    let deadline = Instant::now() + Duration::from_secs(5);
    let run_id = loop {
        if let Some(run) = room_runs(&app, room_id)
            .await
            .into_iter()
            .find(|run| run["status"] == "running")
        {
            break run["id"].as_i64().unwrap();
        }
        assert!(Instant::now() < deadline, "运行未进入 running");
        tokio::time::sleep(Duration::from_millis(20)).await;
    };

    let cancelled = post_empty(
        &app,
        &format!("/api/rooms/{room_id}/runs/{run_id}/cancel"),
    )
    .await;
    assert_eq!(cancelled.status, StatusCode::OK, "{:?}", cancelled.body);
    assert_eq!(cancelled.body["status"], "running", "取消请求先于终态返回");

    let interrupted = wait_for_status(&app, room_id, run_id, "interrupted").await;
    assert_eq!(interrupted["failureKind"], "interrupted");
    assert!(
        interrupted["error"]
            .as_str()
            .is_some_and(|error| error.contains("运行已停止")),
        "终态错误应说明停止：{:?}",
        interrupted["error"]
    );

    // 终态迁移先于停止系统消息落库，轮询等待两者都可见。
    let deadline = Instant::now() + Duration::from_secs(2);
    let messages = loop {
        let messages = get(&app, &format!("/api/rooms/{room_id}/messages"))
            .await
            .body
            .as_array()
            .cloned()
            .unwrap_or_default();
        if messages.iter().any(|message| {
            message["senderType"] == "system"
                && message["content"]
                    .as_str()
                    .is_some_and(|content| content.contains("已停止"))
        }) {
            break messages;
        }
        assert!(Instant::now() < deadline, "应写入停止系统消息");
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    let agent_message = messages
        .iter()
        .find(|message| message["runId"].as_i64() == Some(run_id) && message["senderType"] == "agent")
        .expect("应保留本次运行的智能体消息");
    assert_eq!(agent_message["status"], "final", "停止后消息落定为 final");
    assert!(
        agent_message["content"]
            .as_str()
            .is_some_and(|content| content.contains("部分输出")),
        "已生成内容应保留：{:?}",
        agent_message["content"]
    );

    let again = post_empty(
        &app,
        &format!("/api/rooms/{room_id}/runs/{run_id}/cancel"),
    )
    .await;
    assert_eq!(again.status, StatusCode::OK, "已结束运行取消应幂等");
    assert_eq!(again.body["status"], "interrupted");

    let other_room = create_room(&app, "另一个房间", &[agent_id]).await;
    let other_room_id = other_room["id"].as_i64().unwrap();
    let cross_room = post_empty(
        &app,
        &format!("/api/rooms/{other_room_id}/runs/{run_id}/cancel"),
    )
    .await;
    assert_eq!(cross_room.status, StatusCode::NOT_FOUND, "跨房间取消必须 404");

    let missing = post_empty(&app, &format!("/api/rooms/{room_id}/runs/999999/cancel")).await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND, "不存在运行必须 404");
}
