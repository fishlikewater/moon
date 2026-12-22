
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::http::StatusCode;
use futures_util::StreamExt;
use crate::common::{
    builtin_moderator_id, create_agent, create_room, delete, enable_reuse, get, patch, post, put,
    setup_with_adapter, wait_for_runs, wait_for_system_message,
};
use moon_server::adapters::{AdapterFactory, EventStream, HarnessAdapter};
use moon_server::domain::agent::{Agent, HarnessKind};
use moon_server::domain::room::RoomPermissionMode;
use moon_server::domain::run_event::{RunEvent, RunInput};
use moon_server::services::chat::RunAgentOptions;
use serde_json::{json, Value};

struct RecordingAdapter {
    events: Vec<RunEvent>,
    inputs: Arc<Mutex<Vec<RunInput>>>,
}

impl HarnessAdapter for RecordingAdapter {
    fn kind(&self) -> HarnessKind {
        HarnessKind::Fake
    }

    fn run(&self, input: RunInput) -> EventStream {
        self.inputs.lock().unwrap().push(input);
        Box::pin(tokio_stream::iter(
            self.events
                .clone()
                .into_iter()
                .map(Ok::<_, moon_server::error::AppError>),
        ))
    }
}

fn flow_factory(events: Vec<RunEvent>) -> (AdapterFactory, Arc<Mutex<Vec<RunInput>>>) {
    let inputs = Arc::new(Mutex::new(Vec::new()));
    let captured = inputs.clone();
    let factory: AdapterFactory = Arc::new(move |_agent: &Agent| {
        Ok(Arc::new(RecordingAdapter {
            events: events.clone(),
            inputs: captured.clone(),
        }))
    });
    (factory, inputs)
}

struct DelayedAdapter {
    steps: Vec<(u64, RunEvent)>,
    inputs: Arc<Mutex<Vec<RunInput>>>,
}

impl HarnessAdapter for DelayedAdapter {
    fn kind(&self) -> HarnessKind {
        HarnessKind::Fake
    }

    fn run(&self, input: RunInput) -> EventStream {
        self.inputs.lock().unwrap().push(input);
        Box::pin(
            futures_util::stream::iter(self.steps.clone()).then(|(delay_ms, event)| async move {
                if delay_ms > 0 {
                    tokio::time::sleep(Duration::from_millis(delay_ms)).await;
                }
                Ok::<_, moon_server::error::AppError>(event)
            }),
        )
    }
}

fn delayed_factory(
    steps: Vec<(u64, RunEvent)>,
) -> (AdapterFactory, Arc<Mutex<Vec<RunInput>>>) {
    let inputs = Arc::new(Mutex::new(Vec::new()));
    let captured = inputs.clone();
    let factory: AdapterFactory = Arc::new(move |_agent: &Agent| {
        Ok(Arc::new(DelayedAdapter {
            steps: steps.clone(),
            inputs: captured.clone(),
        }))
    });
    (factory, inputs)
}

fn text_events(text: &str) -> Vec<RunEvent> {
    vec![
        RunEvent::TextDelta(text.to_string()),
        RunEvent::Final(text.to_string()),
    ]
}

#[tokio::test]
async fn mention_runs_member_and_persists_messages() {
    let (factory, inputs) = flow_factory(text_events("你好"));
    let app = setup_with_adapter(Some(factory)).await;
    let agent = create_agent(&app, "研究员").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let room = create_room(&app, "聊天房", &[agent_id]).await;
    let room_id = room["id"].as_i64().unwrap();
    let disabled = put(
        &app,
        &format!("/api/rooms/{room_id}/members/{agent_id}/session-settings"),
        json!({ "reuseSession": false }),
    )
    .await;
    assert_eq!(disabled.status, StatusCode::OK, "{:?}", disabled.body);

    let response = post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "@研究员 你好" }),
    )
    .await;
    assert_eq!(response.status, StatusCode::ACCEPTED, "{:?}", response.body);
    assert_eq!(response.body["userMessage"]["content"], "@研究员 你好");

    let runs = wait_for_runs(&app, room_id, 1).await;
    assert_eq!(runs[0]["status"], "succeeded");
    assert_eq!(runs[0]["result"], "你好");

    let messages = get(&app, &format!("/api/rooms/{room_id}/messages"))
        .await
        .body
        .as_array()
        .unwrap()
        .clone();
    assert_eq!(messages.len(), 2);
    assert_eq!(messages[0]["senderType"], "user");
    assert_eq!(messages[1]["senderType"], "agent");
    assert_eq!(messages[1]["content"], "你好");
    assert_eq!(messages[1]["status"], "final");
    assert_eq!(messages[1]["senderAgentId"], agent_id);
    assert_eq!(messages[1]["runId"], runs[0]["id"]);
    assert_eq!(messages[1]["runStartedAt"], runs[0]["createdAt"]);

    let captured = inputs.lock().unwrap();
    assert_eq!(captured.len(), 1);
    assert_eq!(captured[0].permission_mode, Some(RoomPermissionMode::Auto));
    assert!(captured[0].session.is_none(), "未开启复用时没有会话上下文");

    let detail = get(
        &app,
        &format!("/api/rooms/{room_id}/runs/{}", runs[0]["id"]),
    )
    .await;
    assert_eq!(detail.status, StatusCode::OK);
    assert_eq!(detail.body["run"]["status"], "succeeded");
    assert_eq!(detail.body["messages"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn messages_without_mention_or_moderator_do_not_run() {
    let (factory, inputs) = flow_factory(text_events("不应出现"));
    let app = setup_with_adapter(Some(factory)).await;
    let room = create_room(&app, "安静房间", &[]).await;
    let room_id = room["id"].as_i64().unwrap();

    let response = post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "只是普通消息" }),
    )
    .await;
    assert_eq!(response.status, StatusCode::ACCEPTED);

    let messages = wait_for_system_message(&app, room_id, "未点名成员").await;
    assert_eq!(messages.len(), 2, "用户消息与未点名提示各一条：{messages:?}");
    assert_eq!(messages[0]["senderType"], "user");
    assert_eq!(messages[1]["senderType"], "system");
    let runs = get(&app, &format!("/api/rooms/{room_id}/runs")).await;
    assert_eq!(runs.body.as_array().unwrap().len(), 0);
    assert!(inputs.lock().unwrap().is_empty());
}

#[tokio::test]
async fn all_no_mention_mode_runs_partners_in_id_order() {
    let (factory, inputs) = flow_factory(text_events("收到"));
    let app = setup_with_adapter(Some(factory)).await;
    let first = create_agent(&app, "甲").await;
    let second = create_agent(&app, "乙").await;
    let first_id = first["id"].as_i64().unwrap();
    let second_id = second["id"].as_i64().unwrap();
    let moderator_id = builtin_moderator_id(&app).await;
    let room = post(
        &app,
        "/api/rooms",
        json!({
            "name": "全员响应房",
            "workspaceDir": app.dir.path().to_string_lossy(),
            "memberIds": [second_id, first_id],
            "noMentionMode": "all",
            "permissionMode": "auto",
        }),
    )
    .await;
    assert_eq!(room.status, StatusCode::CREATED, "{:?}", room.body);
    let room_id = room.body["id"].as_i64().unwrap();

    let response = post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "大家好" }),
    )
    .await;
    assert_eq!(response.status, StatusCode::ACCEPTED, "{:?}", response.body);

    let runs = wait_for_runs(&app, room_id, 2).await;
    // /runs 按创建时间倒序返回，不能证明入队顺序；用 adapter 实际执行顺序断言。
    let mut agent_ids: Vec<i64> = runs
        .iter()
        .map(|run| run["agentId"].as_i64().unwrap())
        .collect();
    agent_ids.sort_unstable();
    assert_eq!(agent_ids, vec![first_id, second_id]);
    assert!(
        !agent_ids.contains(&moderator_id),
        "无 @ all 不应唤醒主持人"
    );

    let captured = inputs.lock().unwrap();
    assert_eq!(captured.len(), 2);
    let prompts: Vec<String> = captured
        .iter()
        .map(|input| input.system_prompt.clone().unwrap_or_default())
        .collect();
    assert!(
        prompts[0].contains("「甲」"),
        "无 @ all 应先执行 id 较小的甲：{prompts:?}"
    );
    assert!(
        prompts[1].contains("「乙」"),
        "无 @ all 后执行 id 较大的乙：{prompts:?}"
    );
    let messages = get(&app, &format!("/api/rooms/{room_id}/messages")).await;
    assert!(
        messages.body.as_array().unwrap().iter().all(|message| !message["content"]
            .as_str()
            .is_some_and(|content| content.contains("未点名"))),
        "all 广播不应出现未点名提示：{:?}",
        messages.body
    );
}

#[tokio::test]
async fn mention_all_token_runs_moderator_and_partners() {
    let (factory, inputs) = flow_factory(text_events("收到"));
    let app = setup_with_adapter(Some(factory)).await;
    let partner = create_agent(&app, "甲").await;
    let partner_id = partner["id"].as_i64().unwrap();
    let moderator_id = builtin_moderator_id(&app).await;
    let room = create_room(&app, "全员 E 房", &[partner_id]).await;
    let room_id = room["id"].as_i64().unwrap();

    let response = post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "@所有人 请报到" }),
    )
    .await;
    assert_eq!(response.status, StatusCode::ACCEPTED, "{:?}", response.body);

    let runs = wait_for_runs(&app, room_id, 2).await;
    let mut agent_ids: Vec<i64> = runs
        .iter()
        .map(|run| run["agentId"].as_i64().unwrap())
        .collect();
    agent_ids.sort_unstable();
    let mut expected = vec![partner_id, moderator_id];
    expected.sort_unstable();
    assert_eq!(agent_ids, expected);
    assert_eq!(inputs.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn mention_partners_token_excludes_moderator() {
    let (factory, inputs) = flow_factory(text_events("收到"));
    let app = setup_with_adapter(Some(factory)).await;
    let first = create_agent(&app, "甲").await;
    let second = create_agent(&app, "乙").await;
    let first_id = first["id"].as_i64().unwrap();
    let second_id = second["id"].as_i64().unwrap();
    let moderator_id = builtin_moderator_id(&app).await;
    let room = create_room(&app, "伙伴 E 房", &[first_id, second_id]).await;
    let room_id = room["id"].as_i64().unwrap();

    let response = post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "@所有伙伴 请报到" }),
    )
    .await;
    assert_eq!(response.status, StatusCode::ACCEPTED, "{:?}", response.body);

    let runs = wait_for_runs(&app, room_id, 2).await;
    let mut agent_ids: Vec<i64> = runs
        .iter()
        .map(|run| run["agentId"].as_i64().unwrap())
        .collect();
    agent_ids.sort_unstable();
    let mut expected = vec![first_id, second_id];
    expected.sort_unstable();
    assert_eq!(agent_ids, expected);
    assert!(
        !agent_ids.contains(&moderator_id),
        "@所有伙伴 不应唤醒主持人"
    );
    assert_eq!(inputs.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn all_no_mention_mode_skips_paused_partners_with_broadcast_label() {
    let (factory, inputs) = flow_factory(text_events("收到"));
    let app = setup_with_adapter(Some(factory)).await;
    let active = create_agent(&app, "甲").await;
    let paused = create_agent(&app, "乙").await;
    let active_id = active["id"].as_i64().unwrap();
    let paused_id = paused["id"].as_i64().unwrap();
    let paused_response = patch(
        &app,
        &format!("/api/agents/{paused_id}"),
        json!({ "status": "paused" }),
    )
    .await;
    assert_eq!(
        paused_response.status,
        StatusCode::OK,
        "{:?}",
        paused_response.body
    );
    let room = post(
        &app,
        "/api/rooms",
        json!({
            "name": "广播暂停房",
            "workspaceDir": app.dir.path().to_string_lossy(),
            "memberIds": [active_id, paused_id],
            "noMentionMode": "all",
            "permissionMode": "auto",
        }),
    )
    .await;
    assert_eq!(room.status, StatusCode::CREATED, "{:?}", room.body);
    let room_id = room.body["id"].as_i64().unwrap();

    post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "大家好" }),
    )
    .await;

    let runs = wait_for_runs(&app, room_id, 1).await;
    assert_eq!(runs[0]["agentId"], active_id);
    let messages = wait_for_system_message(&app, room_id, "本次广播").await;
    let notice = messages
        .iter()
        .find(|message| message["content"].as_str().unwrap_or("").contains("本次广播"))
        .expect("广播暂停提示");
    let content = notice["content"].as_str().unwrap();
    assert!(content.contains("乙"), "提示应包含暂停成员：{content}");
    assert_eq!(inputs.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn moderator_no_mention_mode_takes_over_unmentioned_messages() {
    let (factory, inputs) = flow_factory(text_events("主持人回复"));
    let app = setup_with_adapter(Some(factory)).await;
    let room = create_room(&app, "主持人房间", &[]).await;
    let room_id = room["id"].as_i64().unwrap();
    let builtin_id = builtin_moderator_id(&app).await;

    let patched = patch(
        &app,
        &format!("/api/rooms/{room_id}"),
        json!({ "noMentionMode": "moderator" }),
    )
    .await;
    assert_eq!(patched.status, StatusCode::OK);

    post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "请接管这条消息" }),
    )
    .await;

    wait_for_runs(&app, room_id, 1).await;
    let messages = get(&app, &format!("/api/rooms/{room_id}/messages"))
        .await
        .body
        .as_array()
        .unwrap()
        .clone();
    let reply = messages
        .iter()
        .find(|message| message["senderType"] == "agent")
        .expect("moderator reply");
    assert_eq!(reply["senderAgentId"], builtin_id);
    assert_eq!(reply["content"], "主持人回复");
    assert_eq!(inputs.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn failed_run_keeps_session_and_posts_visible_error() {
    let (factory, inputs) = flow_factory(vec![
        RunEvent::Session("sess-1".to_string()),
        RunEvent::Error("boom".to_string()),
    ]);
    let app = setup_with_adapter(Some(factory)).await;
    let agent = create_agent(&app, "失败成员").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let room = create_room(&app, "失败房间", &[agent_id]).await;
    let room_id = room["id"].as_i64().unwrap();
    enable_reuse(&app, room_id, agent_id).await;

    post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "@失败成员 执行" }),
    )
    .await;

    let runs = wait_for_runs(&app, room_id, 1).await;
    assert_eq!(runs[0]["status"], "failed");
    assert_eq!(runs[0]["error"], "boom");

    let messages = wait_for_system_message(&app, room_id, "运行失败").await;
    let failed = messages
        .iter()
        .find(|message| message["senderType"] == "agent")
        .expect("failed reply");
    assert_eq!(failed["status"], "failed");

    let sessions = get(&app, &format!("/api/rooms/{room_id}/sessions")).await;
    let session = &sessions.body["sessions"].as_array().unwrap()[0];
    assert_eq!(session["harnessSessionId"], "sess-1");
    assert_eq!(session["lastRunId"], runs[0]["id"]);

    let captured = inputs.lock().unwrap();
    assert_eq!(captured.len(), 1);
    assert!(captured[0].session.is_some());
}

#[tokio::test]
async fn tool_boundaries_split_progress_from_final_reply() {
    let stage = "这是第一阶段的总结，包含足够多的字符用于触发阶段拆分。";
    let (factory, _inputs) = flow_factory(vec![
        RunEvent::TextDelta(format!("\n{stage}\n\n\n\n")),
        RunEvent::ToolStart {
            tool_call_id: "t1".to_string(),
            name: "shell".to_string(),
            input: json!({ "command": "cargo test" }),
        },
        RunEvent::ToolEnd {
            tool_call_id: Some("t1".to_string()),
            name: Some("shell".to_string()),
            ok: true,
            detail: "ok".to_string(),
        },
        RunEvent::TextDelta("最终结论是完成。".to_string()),
        RunEvent::Final("最终结论是完成。".to_string()),
    ]);
    let app = setup_with_adapter(Some(factory)).await;
    let agent = create_agent(&app, "阶段成员").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let room = create_room(&app, "阶段房间", &[agent_id]).await;
    let room_id = room["id"].as_i64().unwrap();

    post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "@阶段成员 开始" }),
    )
    .await;

    let runs = wait_for_runs(&app, room_id, 1).await;
    assert_eq!(runs[0]["result"], "最终结论是完成。");

    let messages = get(&app, &format!("/api/rooms/{room_id}/messages"))
        .await
        .body
        .as_array()
        .unwrap()
        .clone();
    let agent_messages: Vec<_> = messages
        .iter()
        .filter(|message| message["senderType"] == "agent")
        .collect();
    assert_eq!(agent_messages.len(), 2);
    assert_eq!(agent_messages[0]["kind"], "progress");
    assert_eq!(
        agent_messages[0]["content"], stage,
        "进度消息应裁剪模型输出首尾空白，避免渲染出大片空白"
    );
    assert_eq!(agent_messages[1]["kind"], "reply");
    assert_eq!(agent_messages[1]["content"], "最终结论是完成。");

    let detail = get(
        &app,
        &format!("/api/rooms/{room_id}/runs/{}", runs[0]["id"]),
    )
    .await;
    let activities = detail.body["activities"].as_array().unwrap();
    assert!(activities.iter().any(|activity| activity["kind"] == "tool"));
    assert_eq!(detail.body["messages"].as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn final_reply_timestamp_is_anchored_after_last_tool_activity() {
    let stage = "这是第一阶段的总结，包含足够多的字符用于触发阶段拆分。";
    let (factory, _inputs) = delayed_factory(vec![
        (0, RunEvent::TextDelta(stage.to_string())),
        (
            30,
            RunEvent::ToolStart {
                tool_call_id: "t1".to_string(),
                name: "shell".to_string(),
                input: json!({ "command": "cargo test" }),
            },
        ),
        (
            30,
            RunEvent::ToolEnd {
                tool_call_id: Some("t1".to_string()),
                name: Some("shell".to_string()),
                ok: true,
                detail: "ok".to_string(),
            },
        ),
        (30, RunEvent::TextDelta("最终结论是完成。".to_string())),
        (0, RunEvent::Final("最终结论是完成。".to_string())),
    ]);
    let app = setup_with_adapter(Some(factory)).await;
    let agent = create_agent(&app, "时序成员").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let room = create_room(&app, "时序房间", &[agent_id]).await;
    let room_id = room["id"].as_i64().unwrap();

    post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "@时序成员 开始" }),
    )
    .await;
    let runs = wait_for_runs(&app, room_id, 1).await;
    let run_id = runs[0]["id"].as_i64().unwrap();

    let messages = get(&app, &format!("/api/rooms/{room_id}/messages"))
        .await
        .body
        .as_array()
        .unwrap()
        .clone();
    let agent_messages: Vec<&Value> = messages
        .iter()
        .filter(|message| message["senderType"] == "agent")
        .collect();
    assert_eq!(agent_messages.len(), 2);
    assert_eq!(agent_messages[0]["kind"], "progress");
    assert_eq!(agent_messages[1]["kind"], "reply");
    let progress_at = agent_messages[0]["createdAt"].as_i64().unwrap();
    let reply_at = agent_messages[1]["createdAt"].as_i64().unwrap();
    let run_started_at = runs[0]["createdAt"].as_i64().unwrap();
    assert_eq!(
        agent_messages[1]["runStartedAt"].as_i64(),
        Some(run_started_at),
        "运行起点保留 agent_runs.created_at，不受内容锚定影响"
    );
    assert!(reply_at > run_started_at);

    let detail = get(&app, &format!("/api/rooms/{room_id}/runs/{run_id}")).await;
    let activities = detail.body["activities"].as_array().unwrap();
    let tool_start = activities
        .iter()
        .find(|item| item["title"] == "调用 shell")
        .expect("缺少工具开始活动");
    let tool_end = activities
        .iter()
        .find(|item| item["title"] == "shell 完成")
        .expect("缺少工具完成活动");
    let tool_start_at = tool_start["at"].as_i64().unwrap();
    let tool_end_at = tool_end["at"].as_i64().unwrap();
    assert!(
        progress_at < tool_start_at,
        "阶段总结时间应早于后续工具调用：progress={progress_at} tool_start={tool_start_at}"
    );
    assert!(
        reply_at > tool_end_at,
        "最终回复时间必须晚于最后一次工具结束，避免活动被排到回复下方：reply={reply_at} tool_end={tool_end_at}"
    );
    assert!(reply_at > progress_at);
}

#[tokio::test]
async fn final_reply_timestamp_follows_tools_when_tools_run_before_any_text() {
    let (factory, _inputs) = delayed_factory(vec![
        (
            0,
            RunEvent::ToolStart {
                tool_call_id: "t1".to_string(),
                name: "shell".to_string(),
                input: json!({ "command": "pwd" }),
            },
        ),
        (
            30,
            RunEvent::ToolEnd {
                tool_call_id: Some("t1".to_string()),
                name: Some("shell".to_string()),
                ok: true,
                detail: "/workspace".to_string(),
            },
        ),
        (30, RunEvent::TextDelta("最终结论是完成。".to_string())),
        (0, RunEvent::Final("最终结论是完成。".to_string())),
    ]);
    let app = setup_with_adapter(Some(factory)).await;
    let agent = create_agent(&app, "先工具成员").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let room = create_room(&app, "先工具房间", &[agent_id]).await;
    let room_id = room["id"].as_i64().unwrap();

    post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "@先工具成员 开始" }),
    )
    .await;
    let runs = wait_for_runs(&app, room_id, 1).await;
    let run_id = runs[0]["id"].as_i64().unwrap();

    let messages = get(&app, &format!("/api/rooms/{room_id}/messages"))
        .await
        .body
        .as_array()
        .unwrap()
        .clone();
    let agent_messages: Vec<&Value> = messages
        .iter()
        .filter(|message| message["senderType"] == "agent")
        .collect();
    assert_eq!(agent_messages.len(), 1);
    let reply_at = agent_messages[0]["createdAt"].as_i64().unwrap();

    let detail = get(&app, &format!("/api/rooms/{room_id}/runs/{run_id}")).await;
    let activities = detail.body["activities"].as_array().unwrap();
    let tool_end = activities
        .iter()
        .find(|item| item["title"] == "shell 完成")
        .expect("缺少工具完成活动");
    let tool_end_at = tool_end["at"].as_i64().unwrap();
    assert!(
        reply_at > tool_end_at,
        "无前置文本时最终回复也必须晚于工具结束：reply={reply_at} tool_end={tool_end_at}"
    );
}

#[tokio::test]
async fn non_stream_text_delta_still_anchors_persisted_message_time() {
    // TextDelta 延后 80ms、Final 再延后 300ms：同时锁住首片锚定与终态兜底之间的时间差。
    let (factory, _inputs) = delayed_factory(vec![
        (80, RunEvent::TextDelta("非流式回复".to_string())),
        (300, RunEvent::Final("非流式回复".to_string())),
    ]);
    let app = setup_with_adapter(Some(factory)).await;
    let agent = create_agent(&app, "非流式成员").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let room = create_room(&app, "非流式房间", &[agent_id]).await;
    let room_id = room["id"].as_i64().unwrap();
    let agent_record = app
        .state
        .agent_service
        .list()
        .await
        .unwrap()
        .into_iter()
        .find(|item| item.id == agent_id)
        .expect("成员");
    let mut options = RunAgentOptions::default();
    options.stream = Some(false);
    let before = moon_server::domain::now_ms();
    let run = app
        .state
        .chat
        .run_agent(room_id, &agent_record, "直接运行", None, &options)
        .await
        .unwrap();
    let finished_at = moon_server::domain::now_ms();
    let run_started_at = run.created_at;

    let messages = get(&app, &format!("/api/rooms/{room_id}/messages"))
        .await
        .body
        .as_array()
        .unwrap()
        .clone();
    let reply = messages
        .iter()
        .find(|message| message["senderType"] == "agent")
        .expect("非流式回复");
    let reply_at = reply["createdAt"].as_i64().unwrap();
    assert!(
        reply_at >= before + 40,
        "非流式路径也应在内容到达时更新持久化时间：before={before} reply={reply_at}"
    );
    assert!(
        finished_at - reply_at >= 200,
        "非流式首片内容到达时就必须锚定时间，不能等到终态落定：reply={reply_at} finished={finished_at}"
    );
    assert!(reply_at > run_started_at);
    assert_eq!(reply["runStartedAt"].as_i64(), Some(run_started_at));
}

#[tokio::test]
async fn non_stream_final_only_anchors_persisted_message_time_at_finish() {
    let (factory, _inputs) =
        delayed_factory(vec![(80, RunEvent::Final("仅终态回复".to_string()))]);
    let app = setup_with_adapter(Some(factory)).await;
    let agent = create_agent(&app, "仅终态成员").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let room = create_room(&app, "仅终态房间", &[agent_id]).await;
    let room_id = room["id"].as_i64().unwrap();
    let agent_record = app
        .state
        .agent_service
        .list()
        .await
        .unwrap()
        .into_iter()
        .find(|item| item.id == agent_id)
        .expect("成员");
    let mut options = RunAgentOptions::default();
    options.stream = Some(false);
    let before = moon_server::domain::now_ms();
    let run = app
        .state
        .chat
        .run_agent(room_id, &agent_record, "直接运行", None, &options)
        .await
        .unwrap();

    let messages = get(&app, &format!("/api/rooms/{room_id}/messages"))
        .await
        .body
        .as_array()
        .unwrap()
        .clone();
    let reply = messages
        .iter()
        .find(|message| message["senderType"] == "agent")
        .expect("仅终态回复");
    let reply_at = reply["createdAt"].as_i64().unwrap();
    assert!(
        reply_at >= before + 40,
        "非流式且无流式正文时终态落定也必须锚定时间：before={before} reply={reply_at}"
    );
    assert!(reply_at > run.created_at);
    assert_eq!(reply["runStartedAt"].as_i64(), Some(run.created_at));
}

#[tokio::test]
async fn reuse_session_and_permission_mode_are_passed_to_adapter() {
    let (factory, inputs) = flow_factory(vec![
        RunEvent::Session("sess-1".to_string()),
        RunEvent::TextDelta("ok".to_string()),
        RunEvent::Final("ok".to_string()),
    ]);
    let app = setup_with_adapter(Some(factory)).await;
    let agent = create_agent(&app, "复用成员").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let room = create_room(&app, "复用房间", &[agent_id]).await;
    let room_id = room["id"].as_i64().unwrap();
    enable_reuse(&app, room_id, agent_id).await;
    let patched = patch(
        &app,
        &format!("/api/rooms/{room_id}"),
        json!({ "permissionMode": "plan" }),
    )
    .await;
    assert_eq!(patched.status, StatusCode::OK);

    post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "@复用成员 第一轮" }),
    )
    .await;
    wait_for_runs(&app, room_id, 1).await;
    post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "@复用成员 第二轮" }),
    )
    .await;
    wait_for_runs(&app, room_id, 2).await;

    let captured = inputs.lock().unwrap();
    assert_eq!(captured.len(), 2);
    let first_session = captured[0].session.as_ref().expect("first session");
    assert_eq!(first_session.harness_session_id, None);
    let second_session = captured[1].session.as_ref().expect("second session");
    assert_eq!(
        second_session.harness_session_id.as_deref(),
        Some("sess-1")
    );
    assert_eq!(first_session.storage_dir, second_session.storage_dir);
    assert_eq!(captured[0].permission_mode, Some(RoomPermissionMode::Plan));
    assert_eq!(captured[1].permission_mode, Some(RoomPermissionMode::Plan));

    let sessions = get(&app, &format!("/api/rooms/{room_id}/sessions")).await;
    let items = sessions.body["sessions"].as_array().unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["harnessSessionId"], "sess-1");
    assert_eq!(items[0]["status"], "active");
}

#[tokio::test]
async fn persona_is_delivered_once_through_system_prompt() {
    let (factory, inputs) = flow_factory(vec![
        RunEvent::Session("sess-persona".to_string()),
        RunEvent::TextDelta("ok".to_string()),
        RunEvent::Final("ok".to_string()),
    ]);
    let app = setup_with_adapter(Some(factory)).await;
    let agent = create_agent(&app, "管家").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let room = create_room(&app, "书房", &[agent_id]).await;
    let room_id = room["id"].as_i64().unwrap();
    enable_reuse(&app, room_id, agent_id).await;

    post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "@管家 第一问" }),
    )
    .await;
    wait_for_runs(&app, room_id, 1).await;
    post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "@管家 第二问" }),
    )
    .await;
    wait_for_runs(&app, room_id, 2).await;

    let captured = inputs.lock().unwrap();
    assert_eq!(captured.len(), 2);
    let expected_system_prompt = "你是房间「书房」中的智能体「管家」。\n人设：管家 的人设";
    assert_eq!(
        captured[0].system_prompt.as_deref(),
        Some(expected_system_prompt)
    );
    assert_eq!(
        captured[1].system_prompt.as_deref(),
        Some(expected_system_prompt)
    );
    // 身份与人设不再进入 user prompt。
    assert!(!captured[0].prompt.contains("人设："));
    assert!(!captured[0].prompt.contains("你是房间「书房」中的智能体"));
    assert!(captured[0].prompt.contains("第一问"));

    // 首轮新会话尚未投递；成功运行记录 hash 后，第二轮同人设视为已投递。
    assert!(!captured[0].system_prompt_delivered);
    assert!(captured[1].system_prompt_delivered);
}

#[tokio::test]
async fn persona_change_marks_system_prompt_undelivered() {
    let (factory, inputs) = flow_factory(vec![
        RunEvent::Session("sess-persona".to_string()),
        RunEvent::TextDelta("ok".to_string()),
        RunEvent::Final("ok".to_string()),
    ]);
    let app = setup_with_adapter(Some(factory)).await;
    let agent = create_agent(&app, "管家").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let room = create_room(&app, "书房", &[agent_id]).await;
    let room_id = room["id"].as_i64().unwrap();
    enable_reuse(&app, room_id, agent_id).await;

    post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "@管家 第一问" }),
    )
    .await;
    wait_for_runs(&app, room_id, 1).await;
    post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "@管家 第二问" }),
    )
    .await;
    wait_for_runs(&app, room_id, 2).await;

    let patched = patch(
        &app,
        &format!("/api/agents/{agent_id}"),
        json!({ "persona": "新的人设" }),
    )
    .await;
    assert_eq!(patched.status, StatusCode::OK, "{:?}", patched.body);

    post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "@管家 第三问" }),
    )
    .await;
    wait_for_runs(&app, room_id, 3).await;

    let captured = inputs.lock().unwrap();
    assert_eq!(captured.len(), 3);
    assert!(!captured[0].system_prompt_delivered);
    assert!(captured[1].system_prompt_delivered);
    assert!(
        !captured[2].system_prompt_delivered,
        "人设变化后必须重新投递"
    );
    assert_eq!(
        captured[2].system_prompt.as_deref(),
        Some("你是房间「书房」中的智能体「管家」。\n人设：新的人设")
    );
    assert!(!captured[2].prompt.contains("人设："));
}

#[tokio::test]
async fn failed_run_does_not_mark_system_prompt_delivered() {
    let inputs = Arc::new(Mutex::new(Vec::new()));
    let captured = inputs.clone();
    let calls = Arc::new(Mutex::new(0_usize));
    let call_counter = calls.clone();
    let factory: AdapterFactory = Arc::new(move |_agent: &Agent| {
        let call = {
            let mut counter = call_counter.lock().unwrap();
            *counter += 1;
            *counter
        };
        let events = if call == 1 {
            vec![
                RunEvent::Session("sess-fail".to_string()),
                RunEvent::Error("boom".to_string()),
            ]
        } else {
            vec![
                RunEvent::Session("sess-fail".to_string()),
                RunEvent::TextDelta("ok".to_string()),
                RunEvent::Final("ok".to_string()),
            ]
        };
        Ok(Arc::new(RecordingAdapter {
            events,
            inputs: captured.clone(),
        }))
    });
    let app = setup_with_adapter(Some(factory)).await;
    let agent = create_agent(&app, "失败成员").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let room = create_room(&app, "失败房", &[agent_id]).await;
    let room_id = room["id"].as_i64().unwrap();
    enable_reuse(&app, room_id, agent_id).await;

    post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "@失败成员 第一问" }),
    )
    .await;
    let runs = wait_for_runs(&app, room_id, 1).await;
    assert!(
        runs.iter().any(|run| run["status"] == "failed"),
        "首轮应失败：{runs:?}"
    );

    post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "@失败成员 第二问" }),
    )
    .await;
    wait_for_runs(&app, room_id, 2).await;
    post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "@失败成员 第三问" }),
    )
    .await;
    wait_for_runs(&app, room_id, 3).await;

    let captured = inputs.lock().unwrap();
    assert_eq!(captured.len(), 3);
    assert!(
        !captured[1].system_prompt_delivered,
        "失败运行不得写入 system prompt hash"
    );
    assert!(
        captured[2].system_prompt_delivered,
        "成功运行后下一轮应视为已投递"
    );
}

#[tokio::test]
async fn context_envelope_tracks_roster_without_system_prompt_redelivery() {
    let (factory, inputs) = flow_factory(vec![
        RunEvent::Session("sess-envelope".to_string()),
        RunEvent::TextDelta("好".to_string()),
        RunEvent::Final("好".to_string()),
    ]);
    let app = setup_with_adapter(Some(factory)).await;
    let first = create_agent(&app, "甲").await;
    let first_id = first["id"].as_i64().unwrap();
    let room = create_room(&app, "信封房间", &[first_id]).await;
    let room_id = room["id"].as_i64().unwrap();
    enable_reuse(&app, room_id, first_id).await;

    post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "@甲 第一轮" }),
    )
    .await;
    wait_for_runs(&app, room_id, 1).await;

    let second = create_agent(&app, "乙").await;
    let second_id = second["id"].as_i64().unwrap();
    let added = post(
        &app,
        &format!("/api/rooms/{room_id}/members"),
        json!({ "agentId": second_id }),
    )
    .await;
    assert_eq!(added.status, StatusCode::CREATED, "{:?}", added.body);

    post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "@甲 第二轮" }),
    )
    .await;
    let runs = wait_for_runs(&app, room_id, 2).await;

    let captured = inputs.lock().unwrap();
    assert_eq!(captured.len(), 2);
    let first_prompt = &captured[0].prompt;
    assert!(
        first_prompt.starts_with("【房间上下文】"),
        "普通聊天应以信封开头：{first_prompt}"
    );
    assert!(first_prompt.contains("房间：信封房间"));
    assert!(first_prompt.contains("甲"));
    assert!(!first_prompt.contains("乙"));
    assert!(first_prompt.contains("低信任声明："));
    assert!(first_prompt.contains("本轮新消息：1 条"));
    assert!(first_prompt.contains("- #1 用户：@甲 第一轮"));
    let envelope_pos = first_prompt.find("【房间上下文】").unwrap();
    let history_pos = first_prompt.find("房间最近对话").unwrap();
    assert!(envelope_pos < history_pos, "信封必须在历史转录之前");

    let second_prompt = &captured[1].prompt;
    assert!(second_prompt.contains("成员："));
    assert!(second_prompt.contains("乙"));
    assert!(second_prompt.contains("第二轮"));
    assert!(
        !second_prompt.contains("第一轮"),
        "复用会话的增量信封不应重复第一轮：{second_prompt}"
    );
    assert_eq!(
        captured[0].system_prompt, captured[1].system_prompt,
        "成员变化不应改 system prompt"
    );
    assert!(!captured[0].system_prompt_delivered);
    assert!(captured[1].system_prompt_delivered);

    let detail = get(
        &app,
        &format!("/api/rooms/{room_id}/runs/{}", runs[1]["id"]),
    )
    .await;
    assert_eq!(detail.status, StatusCode::OK);
    assert!(
        detail.body["run"]["prompt"]
            .as_str()
            .is_some_and(|prompt| prompt.contains("【房间上下文】")),
        "运行详情应保存信封快照"
    );

    let messages = get(&app, &format!("/api/rooms/{room_id}/messages"))
        .await
        .body
        .as_array()
        .unwrap()
        .clone();
    assert!(
        messages.iter().all(|message| !message["content"]
            .as_str()
            .unwrap_or_default()
            .contains("【房间上下文】")),
        "信封不得写入消息"
    );
}

#[tokio::test]
async fn moderator_chat_uses_separate_system_prompt() {
    let (factory, inputs) = flow_factory(text_events("主持人回复"));
    let app = setup_with_adapter(Some(factory)).await;
    let room = create_room(&app, "主持人房间", &[]).await;
    let room_id = room["id"].as_i64().unwrap();
    let builtin_id = builtin_moderator_id(&app).await;
    let agents = get(&app, "/api/agents").await;
    let moderator = agents
        .body
        .as_array()
        .unwrap()
        .iter()
        .find(|agent| agent["id"].as_i64() == Some(builtin_id))
        .expect("builtin moderator")
        .clone();

    let patched = patch(
        &app,
        &format!("/api/rooms/{room_id}"),
        json!({ "noMentionMode": "moderator" }),
    )
    .await;
    assert_eq!(patched.status, StatusCode::OK);

    post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "请接管这条消息" }),
    )
    .await;
    wait_for_runs(&app, room_id, 1).await;

    let captured = inputs.lock().unwrap();
    assert_eq!(captured.len(), 1);
    let system_prompt = captured[0]
        .system_prompt
        .as_deref()
        .expect("主持人聊天应有独立 system prompt");
    let moderator_name = moderator["name"].as_str().unwrap();
    let moderator_persona = moderator["persona"].as_str().unwrap();
    assert!(system_prompt.contains(&format!(
        "你是房间「主持人房间」中的智能体「{moderator_name}」。"
    )));
    assert!(system_prompt.contains(&format!("人设：{moderator_persona}")));
    // 主持人协议提示词仍保留，但不再夹带主持人自己的人设。
    assert!(captured[0].prompt.contains("固定内置主持人"));
    assert!(captured[0].prompt.starts_with("【房间上下文】"));
    assert!(captured[0].prompt.contains("房间：主持人房间"));
    let envelope_pos = captured[0].prompt.find("【房间上下文】").unwrap();
    let history_pos = captured[0].prompt.find("最近对话").unwrap();
    assert!(envelope_pos < history_pos, "主持人信封必须在最近对话之前");
    assert!(!captured[0].prompt.contains(&format!("人设：{moderator_persona}")));
}

#[tokio::test]
async fn empty_stream_is_reported_as_failure() {
    let (factory, _inputs) = flow_factory(Vec::new());
    let app = setup_with_adapter(Some(factory)).await;
    let agent = create_agent(&app, "空回复成员").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let room = create_room(&app, "空回复房间", &[agent_id]).await;
    let room_id = room["id"].as_i64().unwrap();

    post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "@空回复成员 你好" }),
    )
    .await;

    let runs = wait_for_runs(&app, room_id, 1).await;
    assert_eq!(runs[0]["status"], "failed");
    assert_eq!(runs[0]["error"], "harness 未返回任何回复内容");
}

#[tokio::test]
async fn profile_rules_enter_system_prompt() {
    let (factory, inputs) = flow_factory(vec![
        RunEvent::Session("sess-profile".to_string()),
        RunEvent::TextDelta("ok".to_string()),
        RunEvent::Final("ok".to_string()),
    ]);
    let app = setup_with_adapter(Some(factory)).await;
    let agent = create_agent(&app, "管家").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let room = create_room(&app, "书房", &[agent_id]).await;
    let room_id = room["id"].as_i64().unwrap();
    enable_reuse(&app, room_id, agent_id).await;

    let saved = put(
        &app,
        &format!("/api/agents/{agent_id}/profile"),
        json!({ "rules": "先读代码，再动手", "memory": "用户偏好中文回答" }),
    )
    .await;
    assert_eq!(saved.status, StatusCode::OK, "{:?}", saved.body);

    post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "@管家 第一问" }),
    )
    .await;
    wait_for_runs(&app, room_id, 1).await;

    let captured = inputs.lock().unwrap();
    assert_eq!(captured.len(), 1);
    let system_prompt = captured[0]
        .system_prompt
        .as_deref()
        .expect("应生成组合后的 system prompt");
    assert!(system_prompt.starts_with("你是房间「书房」中的智能体「管家」。\n人设：管家 的人设"));
    assert!(system_prompt.contains("## 工作方法\n先读代码，再动手"));
    assert!(system_prompt.contains("## 长期记忆\n用户偏好中文回答"));
    assert!(
        system_prompt.find("## 工作方法").unwrap()
            < system_prompt.find("## 长期记忆").unwrap()
    );
    assert!(!captured[0].system_prompt_delivered);
}

#[tokio::test]
async fn profile_change_redelivers_system_prompt() {
    let (factory, inputs) = flow_factory(vec![
        RunEvent::Session("sess-profile-change".to_string()),
        RunEvent::TextDelta("ok".to_string()),
        RunEvent::Final("ok".to_string()),
    ]);
    let app = setup_with_adapter(Some(factory)).await;
    let agent = create_agent(&app, "管家").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let room = create_room(&app, "书房", &[agent_id]).await;
    let room_id = room["id"].as_i64().unwrap();
    enable_reuse(&app, room_id, agent_id).await;

    post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "@管家 第一问" }),
    )
    .await;
    wait_for_runs(&app, room_id, 1).await;

    let saved = put(
        &app,
        &format!("/api/agents/{agent_id}/profile"),
        json!({ "rules": "新规则：先写测试" }),
    )
    .await;
    assert_eq!(saved.status, StatusCode::OK, "{:?}", saved.body);

    post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "@管家 第二问" }),
    )
    .await;
    wait_for_runs(&app, room_id, 2).await;
    post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "@管家 第三问" }),
    )
    .await;
    wait_for_runs(&app, room_id, 3).await;

    let captured = inputs.lock().unwrap();
    assert_eq!(captured.len(), 3);
    assert!(!captured[0].system_prompt_delivered);
    assert!(
        captured[1]
            .system_prompt
            .as_deref()
            .unwrap()
            .contains("新规则：先写测试")
    );
    assert!(
        !captured[1].system_prompt_delivered,
        "profile 变化后必须重新投递"
    );
    assert!(
        captured[2].system_prompt_delivered,
        "第二轮成功后应视为已投递"
    );
}

#[tokio::test]
async fn memory_entries_enter_system_prompt() {
    let (factory, inputs) = flow_factory(vec![
        RunEvent::Session("sess-memory".to_string()),
        RunEvent::TextDelta("ok".to_string()),
        RunEvent::Final("ok".to_string()),
    ]);
    let app = setup_with_adapter(Some(factory)).await;
    let agent = create_agent(&app, "管家").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let room = create_room(&app, "书房", &[agent_id]).await;
    let room_id = room["id"].as_i64().unwrap();
    enable_reuse(&app, room_id, agent_id).await;

    for content in ["偏好中文", "先读代码"] {
        let added = post(
            &app,
            &format!("/api/agents/{agent_id}/memories"),
            json!({ "content": content }),
        )
        .await;
        assert_eq!(added.status, StatusCode::CREATED, "{:?}", added.body);
    }

    post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "@管家 第一问" }),
    )
    .await;
    wait_for_runs(&app, room_id, 1).await;

    let captured = inputs.lock().unwrap();
    assert_eq!(captured.len(), 1);
    let system_prompt = captured[0]
        .system_prompt
        .as_deref()
        .expect("应生成组合后的 system prompt");
    assert!(
        system_prompt.contains("## 受控记忆\n- 偏好中文\n- 先读代码"),
        "{system_prompt}"
    );
    assert!(!captured[0].system_prompt_delivered);
}

#[tokio::test]
async fn memory_change_redelivers_system_prompt() {
    let (factory, inputs) = flow_factory(vec![
        RunEvent::Session("sess-memory-change".to_string()),
        RunEvent::TextDelta("ok".to_string()),
        RunEvent::Final("ok".to_string()),
    ]);
    let app = setup_with_adapter(Some(factory)).await;
    let agent = create_agent(&app, "管家").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let room = create_room(&app, "书房", &[agent_id]).await;
    let room_id = room["id"].as_i64().unwrap();
    enable_reuse(&app, room_id, agent_id).await;

    post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "@管家 第一问" }),
    )
    .await;
    wait_for_runs(&app, room_id, 1).await;

    let added = post(
        &app,
        &format!("/api/agents/{agent_id}/memories"),
        json!({ "content": "新记忆" }),
    )
    .await;
    assert_eq!(added.status, StatusCode::CREATED, "{:?}", added.body);
    let entry_id = added.body["id"].as_i64().unwrap();

    post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "@管家 第二问" }),
    )
    .await;
    wait_for_runs(&app, room_id, 2).await;

    let revoked = post(
        &app,
        &format!("/api/agents/{agent_id}/memories/{entry_id}/revoke"),
        json!({}),
    )
    .await;
    assert_eq!(revoked.status, StatusCode::OK, "{:?}", revoked.body);

    post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "@管家 第三问" }),
    )
    .await;
    wait_for_runs(&app, room_id, 3).await;
    post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "@管家 第四问" }),
    )
    .await;
    wait_for_runs(&app, room_id, 4).await;

    let captured = inputs.lock().unwrap();
    assert_eq!(captured.len(), 4);
    assert!(!captured[0]
        .system_prompt
        .as_deref()
        .unwrap()
        .contains("## 受控记忆"));
    assert!(captured[1]
        .system_prompt
        .as_deref()
        .unwrap()
        .contains("## 受控记忆\n- 新记忆"));
    assert!(
        !captured[1].system_prompt_delivered,
        "新增记忆后必须重新投递"
    );
    assert!(!captured[2]
        .system_prompt
        .as_deref()
        .unwrap()
        .contains("## 受控记忆"));
    assert!(
        !captured[2].system_prompt_delivered,
        "撤销记忆后必须重新投递"
    );
    assert!(
        captured[3].system_prompt_delivered,
        "稳定后应视为已投递"
    );
}

#[tokio::test]
async fn failed_run_does_not_commit_profile_hash() {
    let inputs = Arc::new(Mutex::new(Vec::new()));
    let captured = inputs.clone();
    let calls = Arc::new(Mutex::new(0_usize));
    let call_counter = calls.clone();
    let factory: AdapterFactory = Arc::new(move |_agent: &Agent| {
        let call = {
            let mut counter = call_counter.lock().unwrap();
            *counter += 1;
            *counter
        };
        let events = if call == 1 {
            vec![
                RunEvent::Session("sess-profile-fail".to_string()),
                RunEvent::Error("boom".to_string()),
            ]
        } else {
            vec![
                RunEvent::Session("sess-profile-fail".to_string()),
                RunEvent::TextDelta("ok".to_string()),
                RunEvent::Final("ok".to_string()),
            ]
        };
        Ok(Arc::new(RecordingAdapter {
            events,
            inputs: captured.clone(),
        }))
    });
    let app = setup_with_adapter(Some(factory)).await;
    let agent = create_agent(&app, "失败成员").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let room = create_room(&app, "失败房", &[agent_id]).await;
    let room_id = room["id"].as_i64().unwrap();
    enable_reuse(&app, room_id, agent_id).await;

    let saved = put(
        &app,
        &format!("/api/agents/{agent_id}/profile"),
        json!({ "rules": "失败也要保留规则" }),
    )
    .await;
    assert_eq!(saved.status, StatusCode::OK, "{:?}", saved.body);

    post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "@失败成员 第一问" }),
    )
    .await;
    let runs = wait_for_runs(&app, room_id, 1).await;
    assert!(runs.iter().any(|run| run["status"] == "failed"));

    post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "@失败成员 第二问" }),
    )
    .await;
    wait_for_runs(&app, room_id, 2).await;
    post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "@失败成员 第三问" }),
    )
    .await;
    wait_for_runs(&app, room_id, 3).await;

    let captured = inputs.lock().unwrap();
    assert_eq!(captured.len(), 3);
    assert!(
        !captured[1].system_prompt_delivered,
        "失败运行不得写入 profile hash"
    );
    assert!(
        captured[1]
            .system_prompt
            .as_deref()
            .unwrap()
            .contains("失败也要保留规则")
    );
    assert!(
        captured[2].system_prompt_delivered,
        "成功运行后下一轮应视为已投递"
    );
}

#[tokio::test]
async fn builtin_moderator_prompt_unchanged() {
    let (factory, inputs) = flow_factory(text_events("主持人回复"));
    let app = setup_with_adapter(Some(factory)).await;
    let room = create_room(&app, "主持人房间", &[]).await;
    let room_id = room["id"].as_i64().unwrap();
    let builtin_id = builtin_moderator_id(&app).await;

    // 即使内置主持人目录里存在文件，也不能进入 system prompt。
    let home = app.dir.path().join("agents").join(builtin_id.to_string());
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join("AGENTS.md"), "主持人不应看到这段").unwrap();

    let patched = patch(
        &app,
        &format!("/api/rooms/{room_id}"),
        json!({ "noMentionMode": "moderator" }),
    )
    .await;
    assert_eq!(patched.status, StatusCode::OK);

    post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "请接管这条消息" }),
    )
    .await;
    wait_for_runs(&app, room_id, 1).await;

    let captured = inputs.lock().unwrap();
    let system_prompt = captured[0]
        .system_prompt
        .as_deref()
        .expect("主持人应有 system prompt");
    assert!(system_prompt.contains("你是房间「主持人房间」中的智能体"));
    assert!(!system_prompt.contains("主持人不应看到这段"));
    assert!(!system_prompt.contains("## 工作方法"));
    drop(captured);

    let messages = get(&app, &format!("/api/rooms/{room_id}/messages")).await;
    assert!(
        messages.body.as_array().unwrap().iter().all(|message| !message["content"]
            .as_str()
            .is_some_and(|content| content.contains("未点名"))),
        "moderator 接管不应出现未点名提示：{:?}",
        messages.body
    );
}

#[tokio::test]
async fn no_reply_suppresses_reply_message_and_completes_run() {
    let (factory, _inputs) = flow_factory(text_events("NO_REPLY"));
    let app = setup_with_adapter(Some(factory)).await;
    let agent = create_agent(&app, "研究员").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let room = create_room(&app, "静默房", &[agent_id]).await;
    let room_id = room["id"].as_i64().unwrap();

    post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "@研究员 请检查" }),
    )
    .await;
    let runs = wait_for_runs(&app, room_id, 1).await;
    assert_eq!(runs[0]["status"], "succeeded", "{:?}", runs[0]);
    assert!(
        runs[0]["result"].is_null(),
        "静默运行不写回复内容：{:?}",
        runs[0]
    );

    // 「本轮无人接话」由 run 结束后的批次汇报异步落库：等提示出现后，
    // 再断言静默运行没有留下任何 agent 回复消息。
    let messages = wait_for_system_message(&app, room_id, "本轮无人接话").await;
    assert_eq!(messages.len(), 2, "只有用户消息与静默提示：{messages:?}");
    assert_eq!(messages[0]["senderType"], "user");
    assert!(
        messages.iter().all(|message| message["senderType"] != "agent"),
        "占位回复应被删除：{messages:?}"
    );
}

#[tokio::test]
async fn broadcast_pauses_after_five_turns() {
    let (factory, _inputs) = flow_factory(text_events("收到"));
    let app = setup_with_adapter(Some(factory)).await;
    let mut member_ids = Vec::new();
    for name in ["一", "二", "三", "四", "五", "六", "七"] {
        let agent = create_agent(&app, name).await;
        member_ids.push(agent["id"].as_i64().unwrap());
    }
    let room = post(
        &app,
        "/api/rooms",
        json!({
            "name": "七人广播房",
            "workspaceDir": app.dir.path().to_string_lossy(),
            "memberIds": member_ids,
            "noMentionMode": "all",
            "permissionMode": "auto",
        }),
    )
    .await;
    assert_eq!(room.status, StatusCode::CREATED, "{:?}", room.body);
    let room_id = room.body["id"].as_i64().unwrap();

    post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "大家好" }),
    )
    .await;

    // 前 5 条自动执行；第 6 条前自动暂停，余下 2 条等待。
    let runs = wait_for_runs(&app, room_id, 5).await;
    assert_eq!(runs.len(), 5, "第 6 条起应等待用户放行：{runs:?}");

    let mut queue = Value::Null;
    for _ in 0..250 {
        queue = get(&app, &format!("/api/rooms/{room_id}/queue"))
            .await
            .body;
        let waiting = queue["jobs"]
            .as_array()
            .map(|jobs| jobs.iter().filter(|job| job["state"] == "waiting").count())
            .unwrap_or(0);
        if queue["paused"] == true && waiting == 2 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert_eq!(queue["paused"], true, "第 6 条前应自动暂停：{queue:?}");
    let jobs: Vec<&Value> = queue["jobs"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|job| job["state"] == "waiting")
        .collect();
    assert_eq!(jobs.len(), 2, "余下两条仍在队列：{queue:?}");
    assert_eq!(jobs[0]["position"], 1);
    assert_eq!(jobs[1]["position"], 2);

    // 恢复后余下两条继续执行，证明暂停只影响启动顺序。
    put(
        &app,
        &format!("/api/rooms/{room_id}/queue/pause"),
        json!({ "paused": false }),
    )
    .await;
    let all_runs = wait_for_runs(&app, room_id, 7).await;
    assert_eq!(all_runs.len(), 7);
}

#[tokio::test]
async fn all_silent_plan_posts_no_reply_notice() {
    let (factory, _inputs) = flow_factory(text_events("NO_REPLY"));
    let app = setup_with_adapter(Some(factory)).await;
    let first = create_agent(&app, "甲").await;
    let second = create_agent(&app, "乙").await;
    let room = post(
        &app,
        "/api/rooms",
        json!({
            "name": "全员静默房",
            "workspaceDir": app.dir.path().to_string_lossy(),
            "memberIds": [first["id"].as_i64().unwrap(), second["id"].as_i64().unwrap()],
            "noMentionMode": "all",
            "permissionMode": "auto",
        }),
    )
    .await;
    let room_id = room.body["id"].as_i64().unwrap();

    post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "有人吗" }),
    )
    .await;
    wait_for_runs(&app, room_id, 2).await;

    let messages = wait_for_system_message(&app, room_id, "本轮无人接话").await;
    assert!(
        messages.iter().all(|message| message["senderType"] != "agent"),
        "静默运行不应留下回复消息：{messages:?}"
    );
}

#[tokio::test]
async fn failed_speech_turn_skips_no_reply_notice() {
    let inputs = Arc::new(Mutex::new(Vec::new()));
    let captured = inputs.clone();
    let factory: AdapterFactory = Arc::new(move |agent: &Agent| {
        let events = if agent.name == "静默" {
            text_events("NO_REPLY")
        } else {
            Vec::new()
        };
        Ok(Arc::new(RecordingAdapter {
            events,
            inputs: captured.clone(),
        }))
    });
    let app = setup_with_adapter(Some(factory)).await;
    let silent = create_agent(&app, "静默").await;
    let failing = create_agent(&app, "失败").await;
    let room = post(
        &app,
        "/api/rooms",
        json!({
            "name": "静默与失败房",
            "workspaceDir": app.dir.path().to_string_lossy(),
            "memberIds": [silent["id"].as_i64().unwrap(), failing["id"].as_i64().unwrap()],
            "noMentionMode": "all",
            "permissionMode": "auto",
        }),
    )
    .await;
    let room_id = room.body["id"].as_i64().unwrap();

    post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "开始" }),
    )
    .await;
    let runs = wait_for_runs(&app, room_id, 2).await;
    assert!(runs.iter().any(|run| run["status"] == "succeeded"));
    assert!(runs.iter().any(|run| run["status"] == "failed"));

    wait_for_system_message(&app, room_id, "运行失败").await;
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    let messages = get(&app, &format!("/api/rooms/{room_id}/messages")).await;
    assert!(
        !messages.body.as_array().unwrap().iter().any(|message| message["content"]
            .as_str()
            .is_some_and(|content| content.contains("本轮无人接话"))),
        "存在失败时不应提示全部静默：{:?}",
        messages.body
    );
}

#[tokio::test]
async fn cancelled_waiting_turn_skips_no_reply_notice() {
    let (factory, _inputs) = flow_factory(text_events("收到"));
    let app = setup_with_adapter(Some(factory)).await;
    let mut member_ids = Vec::new();
    for name in ["一", "二", "三", "四", "五", "六", "七"] {
        let agent = create_agent(&app, name).await;
        member_ids.push(agent["id"].as_i64().unwrap());
    }
    let room = post(
        &app,
        "/api/rooms",
        json!({
            "name": "取消广播房",
            "workspaceDir": app.dir.path().to_string_lossy(),
            "memberIds": member_ids,
            "noMentionMode": "all",
            "permissionMode": "auto",
        }),
    )
    .await;
    let room_id = room.body["id"].as_i64().unwrap();

    post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "大家好" }),
    )
    .await;
    wait_for_runs(&app, room_id, 5).await;

    let mut queue = Value::Null;
    for _ in 0..250 {
        queue = get(&app, &format!("/api/rooms/{room_id}/queue"))
            .await
            .body;
        let waiting = queue["jobs"]
            .as_array()
            .map(|jobs| jobs.iter().filter(|job| job["state"] == "waiting").count())
            .unwrap_or(0);
        if queue["paused"] == true && waiting == 2 {
            break;
        }
        tokio::time::sleep(tokio::time::Duration::from_millis(20)).await;
    }
    assert_eq!(queue["paused"], true, "第 6 条前应自动暂停：{queue:?}");
    let cancelled_id = queue["jobs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|job| job["state"] == "waiting")
        .and_then(|job| job["id"].as_i64())
        .expect("应有等待中的任务");

    let cancelled = delete(&app, &format!("/api/rooms/{room_id}/queue/{cancelled_id}")).await;
    assert_eq!(
        cancelled.status,
        StatusCode::NO_CONTENT,
        "{:?}",
        cancelled.body
    );
    put(
        &app,
        &format!("/api/rooms/{room_id}/queue/pause"),
        json!({ "paused": false }),
    )
    .await;

    // 取消的那条不产生运行；剩余一条执行后批次含取消，不提示全部静默。
    let runs = wait_for_runs(&app, room_id, 6).await;
    assert_eq!(runs.len(), 6);
    tokio::time::sleep(tokio::time::Duration::from_millis(100)).await;
    let messages = get(&app, &format!("/api/rooms/{room_id}/messages")).await;
    assert!(
        !messages.body.as_array().unwrap().iter().any(|message| message["content"]
            .as_str()
            .is_some_and(|content| content.contains("本轮无人接话"))),
        "存在取消时不应提示全部静默：{:?}",
        messages.body
    );
}
