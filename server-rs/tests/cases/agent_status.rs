//! 智能体状态（active/paused）与暂停拦截集成测试。
//!
//! 覆盖：状态更新与非法值、内置主持人不可暂停、直聊暂停 409、
//! 房间 @ 提及跳过暂停成员、讨论不能带暂停参与者开始。


use std::sync::{Arc, Mutex};

use axum::http::StatusCode;
use crate::common::{
    builtin_moderator_id, create_agent, create_room, get, patch, post, setup_with_adapter,
    wait_for_runs, wait_for_system_message,
};
use moon_server::adapters::{AdapterFactory, EventStream, HarnessAdapter};
use moon_server::domain::agent::{Agent, BuiltinAgentRole, HarnessKind};
use moon_server::domain::discussion::{
    DiscussionStatus, DiscussionStopReason, ModeratorDiscussionDraft,
};
use moon_server::domain::run_event::{RunEvent, RunInput};
use moon_server::error::ErrorCode;
use serde_json::json;

struct FixedAdapter {
    events: Vec<RunEvent>,
}

impl HarnessAdapter for FixedAdapter {
    fn kind(&self) -> HarnessKind {
        HarnessKind::Fake
    }

    fn run(&self, _input: RunInput) -> EventStream {
        Box::pin(tokio_stream::iter(
            self.events
                .clone()
                .into_iter()
                .map(Ok::<_, moon_server::error::AppError>),
        ))
    }
}

fn text_events(text: &str) -> Vec<RunEvent> {
    vec![
        RunEvent::TextDelta(text.to_string()),
        RunEvent::Final(text.to_string()),
    ]
}

fn flow_factory(events: Vec<RunEvent>) -> AdapterFactory {
    let captured = Arc::new(Mutex::new(events));
    Arc::new(move |_agent: &Agent| {
        let events = captured.lock().unwrap().clone();
        Ok(Arc::new(FixedAdapter { events }))
    })
}

async fn agent_status(app: &crate::common::TestApp, agent_id: i64) -> String {
    let agents = get(app, "/api/agents").await;
    assert_eq!(agents.status, StatusCode::OK);
    agents
        .body
        .as_array()
        .unwrap()
        .iter()
        .find(|agent| agent["id"].as_i64() == Some(agent_id))
        .and_then(|agent| agent["status"].as_str())
        .expect("智能体应返回 status")
        .to_string()
}

#[tokio::test]
async fn status_update_persists_and_rejects_invalid_values() {
    let app = crate::common::setup().await;
    let agent = create_agent(&app, "可暂停成员").await;
    let agent_id = agent["id"].as_i64().unwrap();
    assert_eq!(agent["status"], "active", "新智能体默认 active");

    let paused = patch(
        &app,
        &format!("/api/agents/{agent_id}"),
        json!({ "status": "paused" }),
    )
    .await;
    assert_eq!(paused.status, StatusCode::OK, "{:?}", paused.body);
    assert_eq!(paused.body["status"], "paused");
    assert_eq!(agent_status(&app, agent_id).await, "paused");

    // 只改其他字段时状态保持原值。
    let persona_only = patch(
        &app,
        &format!("/api/agents/{agent_id}"),
        json!({ "persona": "暂停期间的调整" }),
    )
    .await;
    assert_eq!(persona_only.status, StatusCode::OK);
    assert_eq!(persona_only.body["status"], "paused");

    let invalid = patch(
        &app,
        &format!("/api/agents/{agent_id}"),
        json!({ "status": "sleeping" }),
    )
    .await;
    assert_eq!(invalid.status, StatusCode::BAD_REQUEST);
    assert_eq!(
        invalid.body["error"]["message"],
        "status 必须是 active 或 paused"
    );
    assert_eq!(agent_status(&app, agent_id).await, "paused");

    let resumed = patch(
        &app,
        &format!("/api/agents/{agent_id}"),
        json!({ "status": "active" }),
    )
    .await;
    assert_eq!(resumed.status, StatusCode::OK);
    assert_eq!(resumed.body["status"], "active");
}

#[tokio::test]
async fn builtin_moderator_cannot_be_paused() {
    let app = crate::common::setup().await;
    let moderator_id = builtin_moderator_id(&app).await;

    let response = patch(
        &app,
        &format!("/api/agents/{moderator_id}"),
        json!({ "status": "paused" }),
    )
    .await;
    assert_eq!(response.status, StatusCode::CONFLICT, "{:?}", response.body);
    assert_eq!(response.body["error"]["code"], "CONSTRAINT_VIOLATION");
    assert_eq!(agent_status(&app, moderator_id).await, "active");
}

#[tokio::test]
async fn paused_direct_chat_rejects_message_until_resumed() {
    let app = setup_with_adapter(Some(flow_factory(text_events("收到")))).await;
    let agent = create_agent(&app, "直聊伙伴").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let direct = post(
        &app,
        &format!("/api/agents/{agent_id}/direct-chat"),
        json!({}),
    )
    .await;
    assert_eq!(direct.status, StatusCode::CREATED, "{:?}", direct.body);
    let room_id = direct.body["id"].as_i64().unwrap();

    let paused = patch(
        &app,
        &format!("/api/agents/{agent_id}"),
        json!({ "status": "paused" }),
    )
    .await;
    assert_eq!(paused.status, StatusCode::OK);

    let rejected = post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "你好" }),
    )
    .await;
    assert_eq!(rejected.status, StatusCode::CONFLICT, "{:?}", rejected.body);
    assert_eq!(
        rejected.body["error"]["message"],
        "智能体已暂停，恢复后再发送消息"
    );
    assert_eq!(rejected.body["error"]["code"], "CONSTRAINT_VIOLATION");
    let messages = get(&app, &format!("/api/rooms/{room_id}/messages")).await;
    assert!(
        messages.body.as_array().unwrap().is_empty(),
        "暂停时不应落库用户消息：{:?}",
        messages.body
    );
    let runs = get(&app, &format!("/api/rooms/{room_id}/runs")).await;
    assert!(
        runs.body.as_array().unwrap().is_empty(),
        "暂停时不应产生运行：{:?}",
        runs.body
    );

    let resumed = patch(
        &app,
        &format!("/api/agents/{agent_id}"),
        json!({ "status": "active" }),
    )
    .await;
    assert_eq!(resumed.status, StatusCode::OK);

    let accepted = post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "你好" }),
    )
    .await;
    assert_eq!(accepted.status, StatusCode::ACCEPTED, "{:?}", accepted.body);
    let runs = wait_for_runs(&app, room_id, 1).await;
    assert_eq!(runs[0]["status"], "succeeded");
    assert_eq!(runs[0]["result"], "收到");
}

#[tokio::test]
async fn paused_member_is_skipped_in_room_mentions() {
    let app = setup_with_adapter(Some(flow_factory(text_events("我在")))).await;
    let paused_agent = create_agent(&app, "休息成员").await;
    let active_agent = create_agent(&app, "在岗成员").await;
    let paused_id = paused_agent["id"].as_i64().unwrap();
    let active_id = active_agent["id"].as_i64().unwrap();
    let room = create_room(&app, "协作房", &[paused_id, active_id]).await;
    let room_id = room["id"].as_i64().unwrap();

    let paused = patch(
        &app,
        &format!("/api/agents/{paused_id}"),
        json!({ "status": "paused" }),
    )
    .await;
    assert_eq!(paused.status, StatusCode::OK);

    let response = post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "@休息成员 @在岗成员 请回答" }),
    )
    .await;
    assert_eq!(response.status, StatusCode::ACCEPTED, "{:?}", response.body);

    let runs = wait_for_runs(&app, room_id, 1).await;
    assert_eq!(runs.len(), 1, "只有在岗成员应产生运行：{runs:?}");
    assert_eq!(runs[0]["agentId"], active_id);

    let messages = wait_for_system_message(&app, room_id, "已暂停").await;
    let notice = messages
        .iter()
        .find(|message| message["senderType"] == "system")
        .expect("应出现暂停系统提示");
    let content = notice["content"].as_str().unwrap();
    assert!(content.contains("休息成员"), "提示应列出被跳过成员：{content}");
    assert!(
        messages
            .iter()
            .any(|message| message["senderAgentId"] == json!(active_id)),
        "在岗成员应正常回复：{messages:?}"
    );
}

#[tokio::test]
async fn run_funnel_rejects_paused_agent_directly() {
    let app = setup_with_adapter(Some(flow_factory(text_events("不应执行")))).await;
    let agent = create_agent(&app, "绕过入口的成员").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let room = create_room(&app, "直接运行房", &[agent_id]).await;
    let room_id = room["id"].as_i64().unwrap();

    let paused = patch(
        &app,
        &format!("/api/agents/{agent_id}"),
        json!({ "status": "paused" }),
    )
    .await;
    assert_eq!(paused.status, StatusCode::OK);

    // 入队时的快照仍是 active：运行漏斗必须按库内最新状态判定。
    let stale_agent = app
        .state
        .agent_service
        .list()
        .await
        .unwrap()
        .into_iter()
        .find(|member| member.id == agent_id)
        .expect("成员");
    assert_eq!(stale_agent.status, moon_server::domain::agent::AgentStatus::Paused);
    let mut stale_agent = stale_agent;
    stale_agent.status = moon_server::domain::agent::AgentStatus::Active;
    let error = app
        .state
        .chat
        .run_agent(
            room_id,
            &stale_agent,
            "直接运行",
            None,
            &Default::default(),
        )
        .await
        .expect_err("暂停成员不应通过运行漏斗");
    assert_eq!(error.code, ErrorCode::ConstraintViolation);
    assert_eq!(error.message, "智能体已暂停，暂不接受新运行");

    let runs = get(&app, &format!("/api/rooms/{room_id}/runs")).await;
    assert!(
        runs.body.as_array().unwrap().is_empty(),
        "漏斗拒绝不应创建运行：{:?}",
        runs.body
    );
}

#[tokio::test]
async fn unknown_status_value_is_internal_error() {
    let app = crate::common::setup().await;
    sqlx::query(
        "INSERT INTO agents (name, persona, harness, status, created_at)
         VALUES ('坏状态', '人设', 'fake', 'sleeping', 1)",
    )
    .execute(app.state.db.pool())
    .await
    .unwrap();

    let error = app
        .state
        .agent_service
        .list()
        .await
        .expect_err("非法状态应拒绝解码");
    assert_eq!(error.code, ErrorCode::InternalError);
    assert_eq!(error.message, "agents.status 非法：sleeping");
}

#[tokio::test]
async fn discussion_start_rejects_paused_participant() {
    let app = crate::common::setup().await;
    let first = create_agent(&app, "成员甲").await;
    let second = create_agent(&app, "成员乙").await;
    let first_id = first["id"].as_i64().unwrap();
    let second_id = second["id"].as_i64().unwrap();
    let room = create_room(&app, "讨论房", &[first_id, second_id]).await;
    let room_id = room["id"].as_i64().unwrap();

    let paused = patch(
        &app,
        &format!("/api/agents/{first_id}"),
        json!({ "status": "paused" }),
    )
    .await;
    assert_eq!(paused.status, StatusCode::OK);

    let room = app
        .state
        .room_store
        .get_by_id(room_id)
        .await
        .unwrap()
        .expect("房间");
    let members = app.state.room_store.list_members(room_id).await.unwrap();
    let moderator = members
        .iter()
        .find(|member| member.builtin_role == Some(BuiltinAgentRole::Moderator))
        .expect("内置主持人")
        .clone();
    let error = app
        .state
        .discussion_service
        .start(
            &room,
            &moderator,
            ModeratorDiscussionDraft {
                topic: "是否采用方案 A".to_string(),
                participant_ids: vec![first_id, second_id],
                max_rounds: None,
            },
        )
        .await
        .expect_err("暂停成员不能开始讨论");
    assert_eq!(error.code, ErrorCode::ValidationFailed);
    assert_eq!(
        error.message, "讨论参与者已暂停：成员甲",
        "应指出暂停参与者：{}",
        error.message
    );
    assert!(
        app.state
            .discussion_service
            .get_latest(&room_id.to_string())
            .await
            .unwrap()
            .is_none(),
        "拒绝时不应创建讨论记录"
    );
}

#[tokio::test]
async fn discussion_stops_when_participant_pauses_midflight() {
    let app = crate::common::setup().await;
    let first = create_agent(&app, "成员甲").await;
    let second = create_agent(&app, "成员乙").await;
    let first_id = first["id"].as_i64().unwrap();
    let second_id = second["id"].as_i64().unwrap();
    let room = create_room(&app, "进行中讨论房", &[first_id, second_id]).await;
    let room_id = room["id"].as_i64().unwrap();

    let room = app
        .state
        .room_store
        .get_by_id(room_id)
        .await
        .unwrap()
        .expect("房间");
    let members = app.state.room_store.list_members(room_id).await.unwrap();
    let moderator = members
        .iter()
        .find(|member| member.builtin_role == Some(BuiltinAgentRole::Moderator))
        .expect("内置主持人")
        .clone();
    let discussion = app
        .state
        .discussion_service
        .start(
            &room,
            &moderator,
            ModeratorDiscussionDraft {
                topic: "是否采用方案 A".to_string(),
                participant_ids: vec![first_id, second_id],
                max_rounds: Some(1),
            },
        )
        .await
        .expect("讨论应能开始");
    assert_eq!(discussion.status, DiscussionStatus::Running);

    // 循环开始前暂停第一位参与者：首轮不应产生任何新运行。
    let paused = patch(
        &app,
        &format!("/api/agents/{first_id}"),
        json!({ "status": "paused" }),
    )
    .await;
    assert_eq!(paused.status, StatusCode::OK);

    app.state.discussion_service.start_loop(discussion.id);

    let mut latest = None;
    for _ in 0..200 {
        latest = app
            .state
            .discussion_service
            .get_latest(&room_id.to_string())
            .await
            .unwrap();
        if latest
            .as_ref()
            .is_some_and(|current| current.status != DiscussionStatus::Running)
        {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    let latest = latest.expect("讨论记录");
    assert_eq!(latest.status, DiscussionStatus::Failed);
    assert_eq!(
        latest.stop_reason,
        Some(DiscussionStopReason::ParticipantFailed)
    );
    wait_for_system_message(&app, room_id, "已暂停").await;

    let runs = get(&app, &format!("/api/rooms/{room_id}/runs")).await;
    assert!(
        runs.body.as_array().unwrap().is_empty(),
        "暂停参与者不应产生运行：{:?}",
        runs.body
    );
}
