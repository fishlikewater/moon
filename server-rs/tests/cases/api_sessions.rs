
use std::sync::{Arc, Mutex};

use crate::common::{
    builtin_moderator_id, create_agent, create_room, delete, enable_reuse, get, post, post_empty,
    put, setup, setup_with_adapter, wait_for_runs,
};
use moon_server::adapters::{AdapterFactory, EventStream, HarnessAdapter};
use moon_server::domain::agent::{Agent, HarnessKind};
use moon_server::domain::run_event::{RunEvent, RunInput};
use moon_server::domain::task::{TaskPriority, TaskStatus};
use moon_server::error::AppError;
use moon_server::store::tasks::CreateTaskInput;
use moon_server::store::TaskStore;
use serde_json::json;
use axum::http::StatusCode;

async fn agent_by_id(app: &crate::common::TestApp, agent_id: i64) -> Agent {
    app.state
        .agent_service
        .list()
        .await
        .unwrap()
        .into_iter()
        .find(|agent| agent.id == agent_id)
        .expect("agent")
}

#[tokio::test]
async fn session_list_hides_storage_and_tracks_reuse_settings() {
    let app = setup().await;
    let agent = create_agent(&app, "会话成员").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let room = create_room(&app, "会话房间", &[agent_id]).await;
    let room_id = room["id"].as_i64().unwrap();
    let builtin_id = builtin_moderator_id(&app).await;

    let initial = get(&app, &format!("/api/rooms/{room_id}/sessions")).await;
    assert_eq!(initial.status, StatusCode::OK);
    let members = initial.body["members"].as_array().unwrap();
    assert_eq!(members.len(), 2);
    assert!(members.iter().any(|item| item["agentId"] == builtin_id));
    assert!(members.iter().all(|item| item["reuseSession"] == true));
    assert_eq!(initial.body["sessions"], json!([]));

    let disabled = put(
        &app,
        &format!("/api/rooms/{room_id}/members/{agent_id}/session-settings"),
        json!({ "reuseSession": false }),
    )
    .await;
    assert_eq!(disabled.status, StatusCode::OK);
    let listed = get(&app, &format!("/api/rooms/{room_id}/sessions")).await;
    let member = listed.body["members"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["agentId"] == agent_id)
        .unwrap();
    assert_eq!(member["reuseSession"], false);

    enable_reuse(&app, room_id, agent_id).await;
    let listed = get(&app, &format!("/api/rooms/{room_id}/sessions")).await;
    let member = listed.body["members"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["agentId"] == agent_id)
        .unwrap();
    assert_eq!(member["reuseSession"], true);

    let invalid = put(
        &app,
        &format!("/api/rooms/{room_id}/members/{agent_id}/session-settings"),
        json!({ "reuseSession": "yes" }),
    )
    .await;
    assert_eq!(invalid.status, StatusCode::BAD_REQUEST);
    assert_eq!(
        invalid.body["error"]["message"],
        "reuseSession 必须是布尔值"
    );

    let missing_member = put(
        &app,
        &format!("/api/rooms/{room_id}/members/99999/session-settings"),
        json!({ "reuseSession": true }),
    )
    .await;
    assert_eq!(missing_member.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn failed_and_deleted_sessions_follow_room_busy_state() {
    let app = setup().await;
    let agent = create_agent(&app, "归档成员").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let room = create_room(&app, "归档房间", &[agent_id]).await;
    let room_id = room["id"].as_i64().unwrap();
    enable_reuse(&app, room_id, agent_id).await;

    let domain_agent = agent_by_id(&app, agent_id).await;
    let resolved = app
        .state
        .session_service
        .resolve_run_session(room_id, &domain_agent)
        .await
        .unwrap()
        .expect("reuse session");
    assert!(std::path::Path::new(&resolved.context.storage_dir).exists());

    let listed = get(&app, &format!("/api/rooms/{room_id}/sessions")).await;
    let sessions = listed.body["sessions"].as_array().unwrap();
    assert_eq!(sessions.len(), 1);
    assert_eq!(sessions[0]["status"], "active");
    assert_eq!(sessions[0]["harness"], "fake");
    assert!(sessions[0].get("storageDir").is_none(), "不得泄露内部存储路径");
    let session_id = sessions[0]["id"].as_i64().unwrap();

    let archived = post_empty(
        &app,
        &format!("/api/rooms/{room_id}/sessions/{session_id}/archive"),
    )
    .await;
    assert_eq!(archived.status, StatusCode::OK, "{:?}", archived.body);
    assert_eq!(archived.body["status"], "archived");

    let repeat = post_empty(
        &app,
        &format!("/api/rooms/{room_id}/sessions/{session_id}/archive"),
    )
    .await;
    assert_eq!(repeat.status, StatusCode::CONFLICT);
    assert_eq!(
        repeat.body["error"]["message"],
        "会话已归档，无需重复归档"
    );

    let next = app
        .state
        .session_service
        .resolve_run_session(room_id, &domain_agent)
        .await
        .unwrap()
        .expect("new session after archive");
    assert_ne!(next.id, session_id);

    app.state
        .session_service
        .set_busy_checker(Arc::new(|_| true));
    let busy_archive = post_empty(
        &app,
        &format!("/api/rooms/{room_id}/sessions/{}/archive", next.id),
    )
    .await;
    assert_eq!(busy_archive.status, StatusCode::CONFLICT);
    assert_eq!(
        busy_archive.body["error"]["message"],
        "房间有排队或运行中的任务，请等待完成后再操作会话"
    );
    let busy_delete = delete(
        &app,
        &format!("/api/rooms/{room_id}/sessions/{}", next.id),
    )
    .await;
    assert_eq!(busy_delete.status, StatusCode::CONFLICT);

    app.state
        .session_service
        .set_busy_checker(Arc::new(|_| false));
    let removed = delete(
        &app,
        &format!("/api/rooms/{room_id}/sessions/{}", next.id),
    )
    .await;
    assert_eq!(removed.status, StatusCode::NO_CONTENT);
    assert!(
        !std::path::Path::new(&next.context.storage_dir).exists(),
        "删除会话应清理存储目录"
    );

    let after = get(&app, &format!("/api/rooms/{room_id}/sessions")).await;
    assert_eq!(after.body["sessions"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn removing_member_archives_active_session() {
    let app = setup().await;
    let agent = create_agent(&app, "被移出成员").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let room = create_room(&app, "移出房间", &[agent_id]).await;
    let room_id = room["id"].as_i64().unwrap();
    enable_reuse(&app, room_id, agent_id).await;

    let domain_agent = agent_by_id(&app, agent_id).await;
    let resolved = app
        .state
        .session_service
        .resolve_run_session(room_id, &domain_agent)
        .await
        .unwrap()
        .unwrap();

    let removed = delete(&app, &format!("/api/rooms/{room_id}/members/{agent_id}")).await;
    assert_eq!(removed.status, StatusCode::OK);

    let sessions = get(&app, &format!("/api/rooms/{room_id}/sessions")).await;
    let session = &sessions.body["sessions"].as_array().unwrap()[0];
    assert_eq!(session["status"], "archived");
    assert!(
        std::path::Path::new(&resolved.context.storage_dir).exists(),
        "归档保留存储"
    );
}

#[tokio::test]
async fn switching_harness_archives_old_session_and_creates_new_one() {
    let app = setup().await;
    let agent = create_agent(&app, "换 harness 成员").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let room = create_room(&app, "换 harness 房间", &[agent_id]).await;
    let room_id = room["id"].as_i64().unwrap();
    enable_reuse(&app, room_id, agent_id).await;

    let fake_agent = agent_by_id(&app, agent_id).await;
    let first = app
        .state
        .session_service
        .resolve_run_session(room_id, &fake_agent)
        .await
        .unwrap()
        .unwrap();

    let patched = crate::common::patch(
        &app,
        &format!("/api/agents/{agent_id}"),
        json!({ "harness": "zcode" }),
    )
    .await;
    assert_eq!(patched.status, StatusCode::OK);
    let zcode_agent = agent_by_id(&app, agent_id).await;
    let second = app
        .state
        .session_service
        .resolve_run_session(room_id, &zcode_agent)
        .await
        .unwrap()
        .unwrap();

    assert_ne!(first.id, second.id);
    assert_eq!(
        first.handover_from_harness, None,
        "普通首次会话不记录来源 harness"
    );
    assert_eq!(
        second.handover_from_harness,
        Some(HarnessKind::Fake),
        "切换后新会话记录旧 harness"
    );
    // 同一 harness 的活动会话保持原样，不重建。
    let again = app
        .state
        .session_service
        .resolve_run_session(room_id, &zcode_agent)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(again.id, second.id);
    assert_eq!(again.handover_from_harness, Some(HarnessKind::Fake));

    let sessions = get(&app, &format!("/api/rooms/{room_id}/sessions")).await;
    let items = sessions.body["sessions"].as_array().unwrap();
    assert_eq!(items.len(), 2);
    let first_item = items.iter().find(|item| item["id"] == first.id).unwrap();
    let second_item = items.iter().find(|item| item["id"] == second.id).unwrap();
    assert_eq!(first_item["status"], "archived");
    assert_eq!(second_item["status"], "active");
    assert_eq!(second_item["harness"], "zcode");
}

#[tokio::test]
async fn sessions_are_isolated_per_room() {
    let app = setup().await;
    let agent = create_agent(&app, "跨房间成员").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let room_a = create_room(&app, "房间 A", &[agent_id]).await;
    let room_b = create_room(&app, "房间 B", &[agent_id]).await;
    let room_a_id = room_a["id"].as_i64().unwrap();
    let room_b_id = room_b["id"].as_i64().unwrap();
    enable_reuse(&app, room_a_id, agent_id).await;
    enable_reuse(&app, room_b_id, agent_id).await;

    let domain_agent = agent_by_id(&app, agent_id).await;
    let session_a = app
        .state
        .session_service
        .resolve_run_session(room_a_id, &domain_agent)
        .await
        .unwrap()
        .unwrap();
    let session_b = app
        .state
        .session_service
        .resolve_run_session(room_b_id, &domain_agent)
        .await
        .unwrap()
        .unwrap();
    assert_ne!(session_a.id, session_b.id);

    let cross_archive = post_empty(
        &app,
        &format!("/api/rooms/{room_b_id}/sessions/{}/archive", session_a.id),
    )
    .await;
    assert_eq!(cross_archive.status, StatusCode::NOT_FOUND);

    let cross_delete = delete(
        &app,
        &format!("/api/rooms/{room_b_id}/sessions/{}", session_a.id),
    )
    .await;
    assert_eq!(cross_delete.status, StatusCode::NOT_FOUND);

    let room_storage = app
        .dir
        .path()
        .join("sessions")
        .join(format!("room-{room_a_id}"));
    assert!(room_storage.exists());
    let removed = delete(&app, &format!("/api/rooms/{room_a_id}")).await;
    assert_eq!(removed.status, StatusCode::NO_CONTENT);
    assert!(!room_storage.exists(), "删除房间应清理会话存储");

    let remaining: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM agent_sessions WHERE room_id = ?")
            .bind(room_a_id)
            .fetch_one(app.state.db.pool())
            .await
            .unwrap();
    assert_eq!(remaining, 0);
}

#[tokio::test]
async fn unknown_room_or_invalid_id_is_rejected() {
    let app = setup().await;

    let missing = get(&app, "/api/rooms/99999/sessions").await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
    assert_eq!(missing.body["error"]["message"], "房间不存在：99999");

    let invalid = get(&app, "/api/rooms/abc/sessions").await;
    assert_eq!(invalid.status, StatusCode::BAD_REQUEST);
    assert_eq!(invalid.body["error"]["message"], "非法的房间 id：abc");
}

#[tokio::test]
async fn sessions_overview_lists_all_rooms_with_names_and_order() {
    let app = setup().await;
    let agent = create_agent(&app, "总览成员").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let room_a = create_room(&app, "总览房间 A", &[agent_id]).await;
    let room_a_id = room_a["id"].as_i64().unwrap();
    let room_b = create_room(&app, "总览房间 B", &[]).await;
    let room_b_id = room_b["id"].as_i64().unwrap();
    let builtin_id = builtin_moderator_id(&app).await;

    enable_reuse(&app, room_a_id, agent_id).await;
    enable_reuse(&app, room_b_id, builtin_id).await;

    let domain_agent = agent_by_id(&app, agent_id).await;
    let first = app
        .state
        .session_service
        .resolve_run_session(room_a_id, &domain_agent)
        .await
        .unwrap()
        .unwrap();
    let builtin = agent_by_id(&app, builtin_id).await;
    let second = app
        .state
        .session_service
        .resolve_run_session(room_b_id, &builtin)
        .await
        .unwrap()
        .unwrap();

    let listed = get(&app, "/api/sessions").await;
    assert_eq!(listed.status, StatusCode::OK, "{:?}", listed.body);
    let sessions = listed.body.as_array().unwrap();
    assert_eq!(sessions.len(), 2);
    // 同毫秒创建时以 id 倒序兜底。
    assert_eq!(sessions[0]["id"], second.id);
    assert_eq!(sessions[1]["id"], first.id);
    assert_eq!(sessions[0]["roomName"], "总览房间 B");
    assert_eq!(sessions[0]["agentName"], "Moon 主持人");
    assert_eq!(sessions[1]["roomName"], "总览房间 A");
    assert_eq!(sessions[1]["agentName"], "总览成员");
    assert!(sessions.iter().all(|item| item.get("storageDir").is_none()));
    assert!(sessions.iter().all(|item| item["status"] == "active"));

    // 归档后仍出现在总览中。
    let archived = post_empty(
        &app,
        &format!("/api/rooms/{room_a_id}/sessions/{}/archive", first.id),
    )
    .await;
    assert_eq!(archived.status, StatusCode::OK, "{:?}", archived.body);
    let after_archive = get(&app, "/api/sessions").await;
    assert!(after_archive
        .body
        .as_array()
        .unwrap()
        .iter()
        .any(|item| item["id"] == first.id && item["status"] == "archived"));

    // 相同 created_at 且从未使用时，按 id 倒序兜底。
    sqlx::query("UPDATE agent_sessions SET created_at = 1000, last_used_at = NULL")
        .execute(app.state.db.pool())
        .await
        .unwrap();
    let tied = get(&app, "/api/sessions").await;
    assert_eq!(tied.body[0]["id"], second.id);
    assert_eq!(tied.body[1]["id"], first.id);

    // 删除房间后其会话级联消失。
    let removed = delete(&app, &format!("/api/rooms/{room_a_id}")).await;
    assert_eq!(removed.status, StatusCode::NO_CONTENT, "{:?}", removed.body);
    let after_delete = get(&app, "/api/sessions").await;
    let remaining = after_delete.body.as_array().unwrap();
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0]["id"], second.id);
}

/// 捕获每次运行输入的适配器；用于断言 bootstrap prompt。
struct PromptRecordingAdapter {
    inputs: Arc<Mutex<Vec<RunInput>>>,
}

impl HarnessAdapter for PromptRecordingAdapter {
    fn kind(&self) -> HarnessKind {
        HarnessKind::Fake
    }

    fn run(&self, input: RunInput) -> EventStream {
        self.inputs.lock().unwrap().push(input);
        Box::pin(tokio_stream::iter(
            vec![Ok::<_, AppError>(RunEvent::Final("收到".to_string()))].into_iter(),
        ))
    }
}

fn prompt_recording_factory() -> (AdapterFactory, Arc<Mutex<Vec<RunInput>>>) {
    let inputs = Arc::new(Mutex::new(Vec::new()));
    let captured = inputs.clone();
    let factory: AdapterFactory = Arc::new(move |_agent: &Agent| {
        Ok(Arc::new(PromptRecordingAdapter {
            inputs: captured.clone(),
        }))
    });
    (factory, inputs)
}

#[tokio::test]
async fn harness_switch_injects_handover_into_bootstrap_prompt() {
    let (factory, inputs) = prompt_recording_factory();
    let app = setup_with_adapter(Some(factory)).await;
    let agent = create_agent(&app, "交接成员").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let room = create_room(&app, "交接房间", &[agent_id]).await;
    let room_id = room["id"].as_i64().unwrap();
    enable_reuse(&app, room_id, agent_id).await;

    // 直接落库任务，供摘要的任务段使用。
    let tasks = TaskStore::new(app.state.db.clone());
    for (title, status) in [
        ("交接已完成", TaskStatus::Done),
        ("交接未决", TaskStatus::InProgress),
    ] {
        tasks
            .create(CreateTaskInput {
                room_id,
                title: title.to_string(),
                description: String::new(),
                status,
                priority: TaskPriority::Normal,
                assignee_agent_id: None,
                due_at: None,
                scheduled_at: None,
                plan: None,
                created_by_agent_id: None,
                source: None,
                source_kind: None,
                source_ref: None,
                source_actor: None,
                policy_version: None,
                rules: String::new(),
            })
            .await
            .unwrap();
    }

    // 首次运行：普通新会话不注入摘要。
    let response = post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "@交接成员 第一轮指令" }),
    )
    .await;
    assert_eq!(response.status, StatusCode::ACCEPTED, "{:?}", response.body);
    wait_for_runs(&app, room_id, 1).await;
    {
        let captured = inputs.lock().unwrap();
        assert_eq!(captured.len(), 1);
        assert!(
            !captured[0].prompt.contains("【交接摘要】"),
            "首次会话不应注入交接摘要：{}",
            captured[0].prompt
        );
    }

    // 切换 harness 后首次运行：归档旧会话并在新会话 bootstrap 注入摘要。
    let patched = crate::common::patch(
        &app,
        &format!("/api/agents/{agent_id}"),
        json!({ "harness": "zcode" }),
    )
    .await;
    assert_eq!(patched.status, StatusCode::OK, "{:?}", patched.body);
    let response = post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "@交接成员 第二轮指令" }),
    )
    .await;
    assert_eq!(response.status, StatusCode::ACCEPTED, "{:?}", response.body);
    wait_for_runs(&app, room_id, 2).await;
    let prompt = {
        let captured = inputs.lock().unwrap();
        assert_eq!(captured.len(), 2);
        captured[1].prompt.clone()
    };
    assert!(prompt.contains("【交接摘要】"), "{prompt}");
    assert!(prompt.contains("harness「fake」切换到「zcode」"), "{prompt}");
    let envelope_at = prompt.find("【房间上下文】").expect("信封段");
    let handover_at = prompt.find("【交接摘要】").expect("交接摘要段");
    assert!(
        envelope_at < handover_at,
        "交接摘要必须位于房间上下文信封之后：{prompt}"
    );
    assert!(prompt.contains("第一轮指令"), "目标段应包含此前用户指令：{prompt}");
    assert!(prompt.contains("已完成任务"), "{prompt}");
    assert!(prompt.contains("交接已完成"), "{prompt}");
    assert!(prompt.contains("未决任务"), "{prompt}");
    assert!(prompt.contains("交接未决"), "{prompt}");

    // 模拟新 harness 已建立会话：后续运行不再注入。
    let active_session_id: i64 = sqlx::query_scalar(
        "SELECT id FROM agent_sessions
          WHERE room_id = ? AND agent_id = ? AND status = 'active'",
    )
    .bind(room_id)
    .bind(agent_id)
    .fetch_one(app.state.db.pool())
    .await
    .unwrap();
    sqlx::query("UPDATE agent_sessions SET harness_session_id = 'sess_test' WHERE id = ?")
        .bind(active_session_id)
        .execute(app.state.db.pool())
        .await
        .unwrap();

    let response = post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "@交接成员 第三轮指令" }),
    )
    .await;
    assert_eq!(response.status, StatusCode::ACCEPTED, "{:?}", response.body);
    wait_for_runs(&app, room_id, 3).await;
    let captured = inputs.lock().unwrap();
    assert_eq!(captured.len(), 3);
    assert!(
        !captured[2].prompt.contains("【交接摘要】"),
        "已建立 harness 会话后不再注入：{}",
        captured[2].prompt
    );
}
