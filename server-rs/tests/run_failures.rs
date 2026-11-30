//! 运行失败分类：错误文本落库为稳定类别，并通过运行 API 返回。

mod common;

use std::sync::Arc;

use axum::http::StatusCode;
use common::{
    create_agent, create_room, get, post, setup_with_adapter, wait_for_runs,
    wait_for_system_message, TestApp,
};
use moon_server::adapters::{AdapterFactory, EventStream, HarnessAdapter};
use moon_server::domain::agent::{Agent, HarnessKind};
use moon_server::domain::run_event::{RunEvent, RunInput};
use moon_server::error::AppError;
use serde_json::json;

struct StreamErrorAdapter {
    error: AppError,
}

impl HarnessAdapter for StreamErrorAdapter {
    fn kind(&self) -> HarnessKind {
        HarnessKind::Fake
    }

    fn run(&self, _input: RunInput) -> EventStream {
        let error = AppError::new(self.error.code, self.error.message.clone());
        Box::pin(tokio_stream::iter(vec![Err(error)]))
    }
}

fn stream_error_factory(message: &'static str) -> AdapterFactory {
    Arc::new(move |_agent: &Agent| {
        Ok(Arc::new(StreamErrorAdapter {
            error: AppError::harness_run_failed(message),
        }))
    })
}

struct FinalAdapter {
    text: &'static str,
}

impl HarnessAdapter for FinalAdapter {
    fn kind(&self) -> HarnessKind {
        HarnessKind::Fake
    }

    fn run(&self, _input: RunInput) -> EventStream {
        Box::pin(tokio_stream::iter(vec![Ok(RunEvent::Final(
            self.text.to_string(),
        ))]))
    }
}

fn final_factory(text: &'static str) -> AdapterFactory {
    Arc::new(move |_agent: &Agent| Ok(Arc::new(FinalAdapter { text })))
}

async fn room_with_agent(app: &TestApp, name: &str) -> i64 {
    let agent = create_agent(app, name).await;
    let agent_id = agent["id"].as_i64().unwrap();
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

#[tokio::test]
async fn stream_error_persists_classified_failure() {
    let app = setup_with_adapter(Some(stream_error_factory(
        "HTTP 429 Too Many Requests",
    )))
    .await;
    let room_id = room_with_agent(&app, "限流").await;
    let run_id = trigger_run(&app, room_id, "限流").await;

    let runs = get(&app, &format!("/api/rooms/{room_id}/runs")).await;
    let run = &runs.body.as_array().unwrap()[0];
    assert_eq!(run["status"], "failed");
    assert_eq!(run["failureKind"], "rate_limit");
    assert!(run["error"].as_str().unwrap().contains("429"));

    let detail = get(&app, &format!("/api/rooms/{room_id}/runs/{run_id}")).await;
    assert_eq!(detail.status, StatusCode::OK);
    assert_eq!(detail.body["run"]["failureKind"], "rate_limit");

    // 房间内的失败提示保持原文，不被分类替换。
    // 运行状态先落 failed、系统消息随后写入：轮询到原文出现再断言，避免竞态。
    let messages = wait_for_system_message(&app, room_id, "HTTP 429 Too Many Requests").await;
    let system = messages
        .iter()
        .find(|message| message["senderType"] == "system")
        .expect("失败后应有系统消息");
    assert!(system["content"]
        .as_str()
        .unwrap()
        .contains("HTTP 429 Too Many Requests"));
}

#[tokio::test]
async fn factory_error_maps_to_config() {
    let factory: AdapterFactory = Arc::new(|_agent: &Agent| {
        Err(AppError::validation(
            "智能体未绑定自定义 ACP agent，请编辑智能体后重新选择",
        ))
    });
    let app = setup_with_adapter(Some(factory)).await;
    let room_id = room_with_agent(&app, "配置").await;
    trigger_run(&app, room_id, "配置").await;

    let runs = get(&app, &format!("/api/rooms/{room_id}/runs")).await;
    let run = &runs.body.as_array().unwrap()[0];
    assert_eq!(run["status"], "failed");
    assert_eq!(run["failureKind"], "config");
}

#[tokio::test]
async fn empty_output_is_classified_as_output() {
    let app = setup_with_adapter(Some(final_factory("   "))).await;
    let room_id = room_with_agent(&app, "空回复").await;
    trigger_run(&app, room_id, "空回复").await;

    let runs = get(&app, &format!("/api/rooms/{room_id}/runs")).await;
    let run = &runs.body.as_array().unwrap()[0];
    assert_eq!(run["status"], "failed");
    assert_eq!(run["failureKind"], "output");
}

#[tokio::test]
async fn successful_run_has_no_failure_kind() {
    let app = setup_with_adapter(Some(final_factory("完成"))).await;
    let room_id = room_with_agent(&app, "成功").await;
    trigger_run(&app, room_id, "成功").await;

    let runs = get(&app, &format!("/api/rooms/{room_id}/runs")).await;
    let run = &runs.body.as_array().unwrap()[0];
    assert_eq!(run["status"], "succeeded");
    assert!(run["failureKind"].is_null());
}
