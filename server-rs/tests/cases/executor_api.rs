//! 执行器会话作用域：任务维度会话与存储目录隔离，以及 report/ask 控制面。

use std::sync::{Arc, Mutex};

use axum::http::StatusCode;
use serde_json::json;

use moon_server::adapters::{AdapterFactory, EventStream, HarnessAdapter};
use moon_server::domain::agent::{Agent, HarnessKind};
use moon_server::domain::interaction::{
    InteractionKind, InteractionOption, InteractionRequest, InteractionStatus,
};
use moon_server::domain::run_event::{RunEvent, RunInput};
use moon_server::domain::task::TaskStatus;
use moon_server::services::chat::RunAgentOptions;
use moon_server::store::runs::CreateRunInput;
use moon_server::store::{RunStore, TaskStore};

use crate::common::{
    create_agent, create_room, enable_reuse, get, patch, post, setup, setup_with_adapter, TestApp,
};

async fn create_task(app: &TestApp, room_id: i64, title: &str) -> i64 {
    let response = post(
        app,
        &format!("/api/rooms/{room_id}/tasks"),
        json!({ "title": title }),
    )
    .await;
    assert_eq!(
        response.status,
        StatusCode::CREATED,
        "create task failed: {:?}",
        response.body
    );
    response.body["id"].as_i64().unwrap()
}

#[tokio::test]
async fn executor_sessions_are_scoped_per_task() {
    let app = setup().await;
    let agent_json = create_agent(&app, "执行器").await;
    let agent_id = agent_json["id"].as_i64().unwrap();
    let room = create_room(&app, "会话隔离", &[agent_id]).await;
    let room_id = room["id"].as_i64().unwrap();
    enable_reuse(&app, room_id, agent_id).await;

    let task_a_id = create_task(&app, room_id, "任务A").await;
    let task_b_id = create_task(&app, room_id, "任务B").await;

    let agents = app.state.agent_service.list().await.unwrap();
    let agent = agents.iter().find(|item| item.id == agent_id).unwrap();

    let main = app
        .state
        .session_service
        .resolve_run_session(room_id, agent)
        .await
        .unwrap()
        .unwrap();
    let exec_a = app
        .state
        .session_service
        .resolve_executor_run_session(room_id, agent, None, task_a_id)
        .await
        .unwrap()
        .unwrap();
    let exec_b = app
        .state
        .session_service
        .resolve_executor_run_session(room_id, agent, None, task_b_id)
        .await
        .unwrap()
        .unwrap();
    let again_a = app
        .state
        .session_service
        .resolve_executor_run_session(room_id, agent, None, task_a_id)
        .await
        .unwrap()
        .unwrap();

    assert_eq!(exec_a.id, again_a.id, "同一任务必须复用同一执行器会话");
    assert_ne!(exec_a.id, exec_b.id, "不同任务必须使用不同执行器会话");
    assert_ne!(exec_a.id, main.id, "执行器会话不得与主线会话共享");
    assert_ne!(
        exec_a.context.storage_dir, exec_b.context.storage_dir,
        "不同任务必须使用不同存储目录"
    );
    assert!(
        exec_a
            .context
            .storage_dir
            .replace('\\', "/")
            .contains(&format!("task-{task_a_id}")),
        "执行器目录应包含任务维度：{}",
        exec_a.context.storage_dir
    );
    assert!(
        exec_b
            .context
            .storage_dir
            .replace('\\', "/")
            .contains(&format!("task-{task_b_id}")),
        "执行器目录应包含任务维度：{}",
        exec_b.context.storage_dir
    );
}

#[tokio::test]
async fn executor_session_keeps_thread_dimension() {
    let app = setup().await;
    let agent_json = create_agent(&app, "执行器").await;
    let agent_id = agent_json["id"].as_i64().unwrap();
    let room = create_room(&app, "执行器话题", &[agent_id]).await;
    let room_id = room["id"].as_i64().unwrap();
    enable_reuse(&app, room_id, agent_id).await;
    let task_id = create_task(&app, room_id, "任务").await;

    let agents = app.state.agent_service.list().await.unwrap();
    let agent = agents.iter().find(|item| item.id == agent_id).unwrap();

    let without_thread = app
        .state
        .session_service
        .resolve_executor_run_session(room_id, agent, None, task_id)
        .await
        .unwrap()
        .unwrap();
    let with_thread = app
        .state
        .session_service
        .resolve_executor_run_session(room_id, agent, Some(1), task_id)
        .await
        .unwrap()
        .unwrap();

    assert_ne!(
        without_thread.id, with_thread.id,
        "同一任务在不同话题下应保持会话隔离"
    );
    assert!(
        with_thread
            .context
            .storage_dir
            .replace('\\', "/")
            .contains("thread-1"),
        "话题维度应进入执行器目录：{}",
        with_thread.context.storage_dir
    );
}

async fn create_run(app: &TestApp, room_id: i64, agent_id: i64, task_id: Option<i64>) -> i64 {
    RunStore::new(app.state.db.clone())
        .create(CreateRunInput {
            room_id,
            agent_id,
            task_id,
            prompt: "执行任务".to_string(),
            model_id: None,
            model_price_micros: None,
        })
        .await
        .unwrap()
        .id
}

async fn task_status(app: &TestApp, task_id: i64) -> TaskStatus {
    TaskStore::new(app.state.db.clone())
        .get_by_id(task_id)
        .await
        .unwrap()
        .unwrap()
        .status
}

async fn submit_report(app: &TestApp, run_id: i64, state: &str) -> crate::common::ApiResponse {
    post(
        app,
        &format!("/api/runs/{run_id}/report"),
        json!({ "state": state, "summary": format!("阶段：{state}") }),
    )
    .await
}

#[tokio::test]
async fn report_drives_task_status_and_appends_events() {
    let app = setup().await;
    let agent_json = create_agent(&app, "执行器").await;
    let agent_id = agent_json["id"].as_i64().unwrap();
    let room = create_room(&app, "汇报联动", &[agent_id]).await;
    let room_id = room["id"].as_i64().unwrap();
    let task_id = create_task(&app, room_id, "汇报任务").await;

    let response = patch(
        &app,
        &format!("/api/tasks/{task_id}/status"),
        json!({ "status": "in_progress" }),
    )
    .await;
    assert_eq!(response.status, StatusCode::OK, "{:?}", response.body);

    let run_id = create_run(&app, room_id, agent_id, Some(task_id)).await;

    let progress = submit_report(&app, run_id, "progress").await;
    assert_eq!(progress.status, StatusCode::OK, "{:?}", progress.body);
    assert_eq!(progress.body["state"], "progress");
    assert_eq!(progress.body["taskId"], task_id);
    assert_eq!(task_status(&app, task_id).await, TaskStatus::InProgress);

    let ready = submit_report(&app, run_id, "ready").await;
    assert_eq!(ready.status, StatusCode::OK, "{:?}", ready.body);
    assert_eq!(task_status(&app, task_id).await, TaskStatus::Review);

    let dropped = submit_report(&app, run_id, "dropped").await;
    assert_eq!(dropped.status, StatusCode::OK, "{:?}", dropped.body);
    assert_eq!(task_status(&app, task_id).await, TaskStatus::Done);

    let events = TaskStore::new(app.state.db.clone())
        .list_events(task_id)
        .await
        .unwrap();
    let reports: Vec<_> = events
        .iter()
        .filter(|event| event.event_type == "report")
        .collect();
    assert_eq!(reports.len(), 3, "每次 report 都应追加一条任务事件");
    assert_eq!(
        reports.last().unwrap().payload.as_ref().unwrap()["state"],
        "dropped"
    );

    let invalid = submit_report(&app, run_id, "bogus").await;
    assert_eq!(
        invalid.status,
        StatusCode::BAD_REQUEST,
        "{:?}",
        invalid.body
    );
}

#[tokio::test]
async fn failed_report_blocks_running_task() {
    let app = setup().await;
    let agent_json = create_agent(&app, "执行器").await;
    let agent_id = agent_json["id"].as_i64().unwrap();
    let room = create_room(&app, "阻塞联动", &[agent_id]).await;
    let room_id = room["id"].as_i64().unwrap();
    let task_id = create_task(&app, room_id, "阻塞任务").await;
    let response = patch(
        &app,
        &format!("/api/tasks/{task_id}/status"),
        json!({ "status": "in_progress" }),
    )
    .await;
    assert_eq!(response.status, StatusCode::OK);

    let run_id = create_run(&app, room_id, agent_id, Some(task_id)).await;
    let failed = post(
        &app,
        &format!("/api/runs/{run_id}/report"),
        json!({ "state": "failed", "summary": "依赖缺失" }),
    )
    .await;
    assert_eq!(failed.status, StatusCode::OK, "{:?}", failed.body);
    assert_eq!(task_status(&app, task_id).await, TaskStatus::Blocked);
}

#[tokio::test]
async fn question_flows_into_inbox_and_back() {
    let app = setup().await;
    let agent_json = create_agent(&app, "执行器").await;
    let agent_id = agent_json["id"].as_i64().unwrap();
    let room = create_room(&app, "提问房间", &[agent_id]).await;
    let room_id = room["id"].as_i64().unwrap();
    let run_id = create_run(&app, room_id, agent_id, None).await;

    let created = post(
        &app,
        &format!("/api/runs/{run_id}/questions"),
        json!({
            "question": "继续执行吗？",
            "options": ["继续", "停止"],
            "timeoutSecs": 120,
        }),
    )
    .await;
    assert_eq!(created.status, StatusCode::OK, "{:?}", created.body);
    let request_id = created.body["id"].as_str().unwrap().to_string();
    assert_eq!(created.body["status"], "pending");

    let inbox = get(&app, "/api/inbox").await;
    assert_eq!(inbox.status, StatusCode::OK);
    let items = inbox.body["items"].as_array().unwrap();
    let item = items
        .iter()
        .find(|item| item["reason"] == "question")
        .expect("提问应进入收件箱");
    assert_eq!(item["section"], "needs_you");
    assert_eq!(item["runId"], run_id);

    let resolved = post(
        &app,
        &format!("/api/rooms/{room_id}/runs/{run_id}/interactions"),
        json!({ "interactionId": request_id, "action": "answer", "text": "继续" }),
    )
    .await;
    assert_eq!(resolved.status, StatusCode::OK, "{:?}", resolved.body);

    let question = get(
        &app,
        &format!("/api/runs/{run_id}/questions/{request_id}"),
    )
    .await;
    assert_eq!(question.status, StatusCode::OK);
    assert_eq!(question.body["status"], "resolved");
    assert_eq!(question.body["decision"]["type"], "answered");
    assert_eq!(question.body["decision"]["text"], "继续");

    let again = post(
        &app,
        &format!("/api/rooms/{room_id}/runs/{run_id}/interactions"),
        json!({ "interactionId": question.body["request"]["id"], "action": "decline" }),
    )
    .await;
    assert_eq!(again.status, StatusCode::CONFLICT, "{:?}", again.body);

    let inbox_after = get(&app, "/api/inbox").await;
    assert!(
        !inbox_after.body["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item["reason"] == "question"),
        "已回答的问题不应继续留在收件箱"
    );
}

#[tokio::test]
async fn question_expires_lazily_on_read() {
    let app = setup().await;
    let agent_json = create_agent(&app, "执行器").await;
    let agent_id = agent_json["id"].as_i64().unwrap();
    let room = create_room(&app, "过期提问", &[agent_id]).await;
    let room_id = room["id"].as_i64().unwrap();
    let run_id = create_run(&app, room_id, agent_id, None).await;

    let request = InteractionRequest {
        id: "q-expired".to_string(),
        kind: InteractionKind::Question,
        title: "过期问题".to_string(),
        detail: None,
        options: vec![InteractionOption {
            id: "option-1".to_string(),
            label: "继续".to_string(),
            description: None,
            kind: "option".to_string(),
        }],
        expires_at: 1,
    };
    app.state
        .interactions
        .create_question(room_id, run_id, request)
        .await
        .unwrap();

    let question = get(&app, &format!("/api/runs/{run_id}/questions/q-expired")).await;
    assert_eq!(question.status, StatusCode::OK);
    assert_eq!(question.body["status"], "expired");
    assert_eq!(question.body["status"], InteractionStatus::Expired.as_str());
}

struct PromptAdapter {
    inputs: Arc<Mutex<Vec<RunInput>>>,
}

impl HarnessAdapter for PromptAdapter {
    fn kind(&self) -> HarnessKind {
        HarnessKind::Fake
    }

    fn run(&self, input: RunInput) -> EventStream {
        self.inputs.lock().unwrap().push(input);
        Box::pin(tokio_stream::iter(vec![Ok(RunEvent::Final(
            "完成".to_string(),
        ))]))
    }
}

#[tokio::test]
async fn executor_run_injects_moon_env_and_prompt_section() {
    let inputs = Arc::new(Mutex::new(Vec::new()));
    let captured = inputs.clone();
    let factory: AdapterFactory = Arc::new(move |_agent: &Agent| {
        Ok(Arc::new(PromptAdapter {
            inputs: captured.clone(),
        }))
    });
    let app = setup_with_adapter(Some(factory)).await;
    let agent_json = create_agent(&app, "执行器").await;
    let agent_id = agent_json["id"].as_i64().unwrap();
    let room = create_room(&app, "提示词房间", &[agent_id]).await;
    let room_id = room["id"].as_i64().unwrap();
    enable_reuse(&app, room_id, agent_id).await;
    let task_id = create_task(&app, room_id, "提示词任务").await;

    let agents = app.state.agent_service.list().await.unwrap();
    let agent = agents.iter().find(|item| item.id == agent_id).unwrap();
    let mut executor_options = RunAgentOptions::default();
    executor_options.executor_task_id = Some(task_id);
    app.state
        .chat
        .run_agent(
            room_id,
            agent,
            "执行任务",
            Some(task_id),
            &executor_options,
        )
        .await
        .unwrap();

    app.state
        .chat
        .run_agent(room_id, agent, "普通聊天", None, &RunAgentOptions::default())
        .await
        .unwrap();

    let captured = inputs.lock().unwrap();
    assert_eq!(captured.len(), 2);
    let executor = &captured[0];
    assert!(
        executor.prompt.contains("【Moon 运行控制】"),
        "执行器提示词应包含控制面说明"
    );
    assert!(executor.prompt.contains("report ready"));
    let moon = executor.moon.as_ref().expect("执行器运行必须注入 Moon 环境");
    let keys: Vec<&str> = moon.env_pairs().into_iter().map(|(key, _)| key).collect();
    for expected in [
        "MOON_RUN_ID",
        "MOON_ROOM_ID",
        "MOON_TASK_ID",
        "MOON_CLI",
        "MOON_DATA_DIR",
        "MOON_API_BASE",
    ] {
        assert!(keys.contains(&expected), "缺少环境变量 {expected}");
    }
    assert_eq!(moon.task_id, Some(task_id));

    let normal = &captured[1];
    assert!(!normal.prompt.contains("【Moon 运行控制】"));
    assert!(normal.moon.is_none());
}
