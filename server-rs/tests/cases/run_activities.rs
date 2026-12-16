//! 运行活动持久化：重启后运行详情仍可回看。

use std::sync::{Arc, Mutex};

use axum::http::StatusCode;
use crate::common::{
    create_agent, create_room, get, post, setup_with_adapter, wait_for_runs, TestApp,
};
use moon_server::adapters::{AdapterFactory, EventStream, HarnessAdapter};
use moon_server::db::Db;
use moon_server::domain::agent::{Agent, HarnessKind};
use moon_server::domain::run_event::{RunEvent, RunInput};
use moon_server::{build_app, AppState, AppStateOptions};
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

fn activity_field<'a>(activity: &'a Value, key: &str) -> &'a Value {
    activity.get(key).unwrap_or(&Value::Null)
}

#[tokio::test]
async fn run_detail_survives_restart() {
    let (factory, _inputs) = flow_factory(vec![
        RunEvent::Status("准备执行".to_string()),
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
        RunEvent::ToolEnd {
            tool_call_id: None,
            name: Some("ghost".to_string()),
            ok: false,
            detail: "boom".to_string(),
        },
        RunEvent::Final("完成".to_string()),
    ]);
    let app = setup_with_adapter(Some(factory)).await;
    let agent = create_agent(&app, "持久成员").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let room = create_room(&app, "持久房间", &[agent_id]).await;
    let room_id = room["id"].as_i64().unwrap();

    let response = post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "@持久成员 开始" }),
    )
    .await;
    assert_eq!(response.status, StatusCode::ACCEPTED, "{:?}", response.body);
    let runs = wait_for_runs(&app, room_id, 1).await;
    let run_id = runs[0]["id"].as_i64().unwrap();

    let first = get(&app, &format!("/api/rooms/{room_id}/runs/{run_id}")).await;
    assert_eq!(first.status, StatusCode::OK);
    let first_activities = first.body["activities"].as_array().unwrap().clone();
    assert!(
        first_activities.iter().any(|item| item["kind"] == "tool"),
        "首次详情应包含工具活动：{first_activities:?}"
    );
    assert!(
        first_activities.iter().any(|item| item["kind"] == "status"),
        "首次详情应包含阶段活动：{first_activities:?}"
    );

    let start = first_activities
        .iter()
        .find(|item| item["title"] == "调用 shell")
        .expect("缺少工具开始活动");
    assert_eq!(start["toolCallId"], "t1");
    assert_eq!(start["toolName"], "shell");
    assert!(
        start.get("ok").is_none(),
        "开始活动不应带结果字段：{start:?}"
    );
    let input: Value =
        serde_json::from_str(start["input"].as_str().expect("input 应为 JSON 文本"))
            .expect("input 必须是合法 JSON");
    assert_eq!(input, json!({ "command": "cargo test" }));

    let end = first_activities
        .iter()
        .find(|item| item["title"] == "shell 完成")
        .expect("缺少工具完成活动");
    assert_eq!(end["toolCallId"], "t1");
    assert_eq!(end["ok"], true);
    assert!(end.get("toolName").is_none(), "完成活动不带工具名：{end:?}");
    assert!(end.get("input").is_none(), "完成活动不带输入：{end:?}");

    let orphan = first_activities
        .iter()
        .find(|item| item["title"] == "ghost 失败")
        .expect("缺少无 id 的失败活动");
    assert!(
        orphan.get("toolCallId").is_none(),
        "缺失 id 时留空：{orphan:?}"
    );
    assert_eq!(orphan["ok"], false);

    // 模拟进程重启：释放旧装配，保留同一数据库文件与临时目录。
    let TestApp { router, state, dir } = app;
    drop(router);
    drop(state);

    let db = Db::open(dir.path().join("moon.db")).await.unwrap();
    let state = AppState::new_with_options(
        db,
        dir.path().join("sessions"),
        AppStateOptions::default(),
    )
    .await
    .unwrap();
    let restarted = TestApp {
        router: build_app(state.clone()),
        state,
        dir,
    };

    let second = get(
        &restarted,
        &format!("/api/rooms/{room_id}/runs/{run_id}"),
    )
    .await;
    assert_eq!(second.status, StatusCode::OK);
    let second_activities = second.body["activities"].as_array().unwrap();
    assert_eq!(
        second_activities.len(),
        first_activities.len(),
        "重启后活动数量不应减少：{second_activities:?}"
    );
    for (persisted, live) in first_activities.iter().zip(second_activities) {
        assert_eq!(
            activity_field(persisted, "seq"),
            activity_field(live, "seq"),
            "重启后 seq 顺序必须一致"
        );
        assert_eq!(activity_field(persisted, "kind"), activity_field(live, "kind"));
        assert_eq!(activity_field(persisted, "title"), activity_field(live, "title"));
        assert_eq!(
            activity_field(persisted, "toolCallId"),
            activity_field(live, "toolCallId"),
            "重启后工具调用 id 必须一致"
        );
        assert_eq!(
            activity_field(persisted, "toolName"),
            activity_field(live, "toolName")
        );
        assert_eq!(
            activity_field(persisted, "input"),
            activity_field(live, "input"),
            "重启后工具输入必须一致"
        );
        assert_eq!(activity_field(persisted, "ok"), activity_field(live, "ok"));
    }
}

#[tokio::test]
async fn room_activities_survive_restart_and_respect_scope() {
    let (factory, _inputs) = flow_factory(vec![
        RunEvent::Status("准备执行".to_string()),
        RunEvent::ToolStart {
            tool_call_id: "t1".to_string(),
            name: "shell".to_string(),
            input: json!({
                "command": "cargo test",
                "token": "ROOM_HISTORY_INPUT",
            }),
        },
        RunEvent::ToolEnd {
            tool_call_id: Some("t1".to_string()),
            name: Some("shell".to_string()),
            ok: true,
            detail: "完整工具输出 ROOM_HISTORY_TAIL".to_string(),
        },
        RunEvent::Final("完成".to_string()),
    ]);
    let app = setup_with_adapter(Some(factory)).await;
    let agent = create_agent(&app, "历史活动成员").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let room = create_room(&app, "历史活动房", &[agent_id]).await;
    let room_id = room["id"].as_i64().unwrap();
    let empty_room = create_room(&app, "空活动房", &[agent_id]).await;
    let empty_room_id = empty_room["id"].as_i64().unwrap();

    let response = post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "@历史活动成员 开始" }),
    )
    .await;
    assert_eq!(response.status, StatusCode::ACCEPTED, "{:?}", response.body);
    let runs = wait_for_runs(&app, room_id, 1).await;
    let run_id = runs[0]["id"].as_i64().unwrap();

    let detail = get(&app, &format!("/api/rooms/{room_id}/runs/{run_id}")).await;
    assert_eq!(detail.status, StatusCode::OK);
    let expected = detail.body["activities"].clone();

    let history = get(&app, &format!("/api/rooms/{room_id}/run-activities")).await;
    assert_eq!(history.status, StatusCode::OK);
    assert_eq!(
        history.body, expected,
        "房间历史活动应与运行详情的持久化活动一致"
    );
    let activities = history.body.as_array().unwrap();
    assert!(!activities.is_empty(), "应返回历史活动");
    let keys: Vec<(i64, i64)> = activities
        .iter()
        .map(|item| {
            (
                item["runId"].as_i64().unwrap(),
                item["seq"].as_i64().unwrap(),
            )
        })
        .collect();
    assert!(
        keys.windows(2).all(|pair| pair[0] < pair[1]),
        "应按 runId、seq 严格升序：{keys:?}"
    );
    let start = activities
        .iter()
        .find(|item| item["title"] == "调用 shell")
        .expect("缺少工具开始活动");
    assert_eq!(start["toolCallId"], "t1");
    assert_eq!(start["toolName"], "shell");
    assert!(
        start["input"]
            .as_str()
            .unwrap()
            .contains("ROOM_HISTORY_INPUT"),
        "应返回完整工具输入：{start:?}"
    );
    let end = activities
        .iter()
        .find(|item| item["title"] == "shell 完成")
        .expect("缺少工具完成活动");
    assert_eq!(
        end["detail"].as_str(),
        Some("完整工具输出 ROOM_HISTORY_TAIL")
    );
    assert_eq!(end["ok"], true);

    let other = get(
        &app,
        &format!("/api/rooms/{empty_room_id}/run-activities"),
    )
    .await;
    assert_eq!(other.status, StatusCode::OK);
    assert_eq!(other.body, json!([]), "其他房间不应看到本房间活动");
    let missing = get(&app, "/api/rooms/999999/run-activities").await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);

    // 模拟进程重启：释放旧装配，保留同一数据库文件与临时目录。
    let TestApp { router, state, dir } = app;
    drop(router);
    drop(state);
    let db = Db::open(dir.path().join("moon.db")).await.unwrap();
    let state = AppState::new_with_options(
        db,
        dir.path().join("sessions"),
        AppStateOptions::default(),
    )
    .await
    .unwrap();
    let restarted = TestApp {
        router: build_app(state.clone()),
        state,
        dir,
    };

    let after_restart = get(
        &restarted,
        &format!("/api/rooms/{room_id}/run-activities"),
    )
    .await;
    assert_eq!(after_restart.status, StatusCode::OK);
    assert_eq!(
        after_restart.body, expected,
        "重启后仍应返回数据库中的活动"
    );

    let cleanup = post(
        &restarted,
        &format!("/api/rooms/{room_id}/messages/cleanup"),
        json!({ "keepRecent": 0 }),
    )
    .await;
    assert_eq!(cleanup.status, StatusCode::OK, "{:?}", cleanup.body);
    let hidden = get(
        &restarted,
        &format!("/api/rooms/{room_id}/run-activities"),
    )
    .await;
    assert_eq!(hidden.status, StatusCode::OK);
    assert_eq!(
        hidden.body,
        json!([]),
        "历史清理水位之前的运行活动不再返回"
    );
    let detail_after = get(
        &restarted,
        &format!("/api/rooms/{room_id}/runs/{run_id}"),
    )
    .await;
    assert_eq!(detail_after.status, StatusCode::OK);
    assert_eq!(
        detail_after.body["activities"], expected,
        "历史清理不应删除运行活动本身"
    );
}

#[tokio::test]
async fn room_activities_merge_memory_when_persisted_rows_missing() {
    let (factory, _inputs) = flow_factory(vec![
        RunEvent::ToolStart {
            tool_call_id: "t-mem".to_string(),
            name: "shell".to_string(),
            input: json!({ "command": "echo memory" }),
        },
        RunEvent::ToolEnd {
            tool_call_id: Some("t-mem".to_string()),
            name: Some("shell".to_string()),
            ok: true,
            detail: "内存回退".to_string(),
        },
        RunEvent::Final("完成".to_string()),
    ]);
    let app = setup_with_adapter(Some(factory)).await;
    let agent = create_agent(&app, "内存回退成员").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let room = create_room(&app, "内存回退房", &[agent_id]).await;
    let room_id = room["id"].as_i64().unwrap();

    post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "@内存回退成员 开始" }),
    )
    .await;
    let runs = wait_for_runs(&app, room_id, 1).await;
    let run_id = runs[0]["id"].as_i64().unwrap();
    sqlx::query("DELETE FROM run_activities WHERE run_id = ?")
        .bind(run_id)
        .execute(app.state.db.pool())
        .await
        .expect("delete persisted rows");

    let history = get(&app, &format!("/api/rooms/{room_id}/run-activities")).await;
    assert_eq!(history.status, StatusCode::OK);
    let activities = history.body.as_array().unwrap();
    assert!(
        activities.iter().any(|item| item["title"] == "调用 shell"),
        "持久化行缺失时仍应由内存快照补齐：{activities:?}"
    );
    assert!(
        activities.iter().any(|item| item["detail"] == "内存回退"),
        "内存快照完整活动应返回：{activities:?}"
    );
}

#[tokio::test]
async fn activities_are_capped_at_limit() {
    let events: Vec<RunEvent> = (1..=301)
        .map(|index| RunEvent::Status(format!("步骤 {index}")))
        .chain(std::iter::once(RunEvent::Final("完成".to_string())))
        .collect();
    let (factory, _inputs) = flow_factory(events);
    let app = setup_with_adapter(Some(factory)).await;
    let agent = create_agent(&app, "限额成员").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let room = create_room(&app, "限额房间", &[agent_id]).await;
    let room_id = room["id"].as_i64().unwrap();

    post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "@限额成员 开始" }),
    )
    .await;
    let runs = wait_for_runs(&app, room_id, 1).await;
    let run_id = runs[0]["id"].as_i64().unwrap();

    let detail = get(&app, &format!("/api/rooms/{room_id}/runs/{run_id}")).await;
    let activities = detail.body["activities"].as_array().unwrap();
    assert_eq!(activities.len(), 300, "单次运行最多保留 300 条");
    assert_eq!(activities[0]["seq"], 2, "超过上限时丢弃最旧条目");
    assert_eq!(activities[299]["seq"], 301);
}

#[tokio::test]
async fn run_detail_preserves_full_tool_payload() {
    let long_input = json!({
        "url": "https://example.com/notice",
        "content": format!("{}{}", "i".repeat(2400), "TAIL_INPUT"),
    });
    let long_detail = format!(
        "The returned content is the main text extracted from the page.\n\n{}{}",
        "正文段落。".repeat(400),
        "TAIL_OUTPUT"
    );
    let (factory, _inputs) = flow_factory(vec![
        RunEvent::ToolStart {
            tool_call_id: "t-long".to_string(),
            name: "FetchURL".to_string(),
            input: long_input.clone(),
        },
        RunEvent::ToolEnd {
            tool_call_id: Some("t-long".to_string()),
            name: Some("FetchURL".to_string()),
            ok: true,
            detail: long_detail.clone(),
        },
        RunEvent::TextDelta("完整结果已返回。".to_string()),
        RunEvent::Final("完整结果已返回。".to_string()),
    ]);
    let app = setup_with_adapter(Some(factory)).await;
    let agent = create_agent(&app, "完整载荷成员").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let room = create_room(&app, "完整载荷房间", &[agent_id]).await;
    let room_id = room["id"].as_i64().unwrap();

    post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "@完整载荷成员 获取页面" }),
    )
    .await;
    let runs = wait_for_runs(&app, room_id, 1).await;
    let run_id = runs[0]["id"].as_i64().unwrap();

    let detail = get(&app, &format!("/api/rooms/{room_id}/runs/{run_id}")).await;
    assert_eq!(detail.status, StatusCode::OK);
    let activities = detail.body["activities"].as_array().unwrap();
    let start = activities
        .iter()
        .find(|item| item["title"] == "调用 FetchURL")
        .expect("缺少工具开始活动");
    let start_input: Value =
        serde_json::from_str(start["input"].as_str().expect("input 应为 JSON 文本"))
            .expect("input 必须是合法 JSON");
    assert_eq!(start_input, long_input, "工具输入应完整保留");
    assert!(start_input["content"].as_str().unwrap().ends_with("TAIL_INPUT"));
    // ToolStart 明细仍是一行摘要，不承载完整输入。
    assert!(
        start["detail"].as_str().unwrap().chars().count() <= 401,
        "ToolStart 摘要应保持紧凑：{:?}",
        start["detail"]
    );

    let end = activities
        .iter()
        .find(|item| item["title"] == "FetchURL 完成")
        .expect("缺少工具完成活动");
    assert_eq!(end["detail"].as_str(), Some(long_detail.as_str()));
    assert!(long_detail.chars().count() > 800);

    // 直接核对数据库持久化内容，避免只验证内存快照。
    let stored: (String, Option<String>) = sqlx::query_as(
        "SELECT detail, input_json FROM run_activities
          WHERE run_id = ? AND seq = ? AND ok = 1",
    )
    .bind(run_id)
    .bind(2_i64)
    .fetch_one(app.state.db.pool())
    .await
    .expect("应存在工具完成活动行");
    assert_eq!(stored.0, long_detail);
    assert_eq!(stored.1, None);

    let stored_start: (String, Option<String>) = sqlx::query_as(
        "SELECT detail, input_json FROM run_activities
          WHERE run_id = ? AND seq = ? AND tool_name = 'FetchURL'",
    )
    .bind(run_id)
    .bind(1_i64)
    .fetch_one(app.state.db.pool())
    .await
    .expect("应存在工具开始活动行");
    let expected_input_json = serde_json::to_string(&long_input).unwrap();
    assert_eq!(stored_start.1.as_deref(), Some(expected_input_json.as_str()));
}

#[tokio::test]
async fn startup_prune_removes_expired_activities() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("prune.db");
    let db = Db::open(&path).await.unwrap();
    let now = moon_server::domain::now_ms();
    let expired = now - 31 * 24 * 60 * 60 * 1000;
    sqlx::raw_sql(&format!(
        "INSERT INTO agents (id, name, persona, harness, created_at)
         VALUES (1, '旧成员', '人设', 'fake', 1);
         INSERT INTO rooms (id, name, workspace_dir, created_at)
         VALUES (1, '旧房', '.', 1);
         INSERT INTO agent_runs (id, room_id, agent_id, status, prompt, created_at)
         VALUES (1, 1, 1, 'succeeded', '提示', 1);
         INSERT INTO run_activities (run_id, seq, kind, title, detail, at)
         VALUES (1, 1, 'tool', '过期活动', NULL, {expired}),
                (1, 2, 'tool', '保留活动', NULL, {now});"
    ))
    .execute(db.pool())
    .await
    .unwrap();
    db.close().await;

    let state = AppState::new_with_options(
        Db::open(&path).await.unwrap(),
        dir.path().join("sessions"),
        AppStateOptions::default(),
    )
    .await
    .unwrap();
    let rows: Vec<(i64, i64)> = sqlx::query_as("SELECT seq, at FROM run_activities ORDER BY seq")
        .fetch_all(state.db.pool())
        .await
        .unwrap();
    assert_eq!(rows, vec![(2, now)], "启动清理只删除保留期外的活动");
}
