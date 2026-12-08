//! 诊断端点契约：本机只读聚合与远程设备拒绝。

use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use http_body_util::BodyExt;
use moon_server::access::AccessGuard;
use moon_server::db::Db;
use moon_server::domain::remote::RemoteScope;
use moon_server::{build_app, AppState, AppStateOptions};
use serde_json::{json, Value};
use tower::ServiceExt;

use crate::common::{create_agent, create_room, get, post, post_empty, setup, TestApp};

async fn diagnostics(app: &TestApp) -> crate::common::ApiResponse {
    get(app, "/api/diagnostics").await
}

#[tokio::test]
async fn returns_metadata_and_counts() {
    let app = setup().await;
    create_agent(&app, "诊断成员").await;
    create_room(&app, "诊断房间", &[]).await;
    let archived_room = create_room(&app, "诊断归档房间", &[]).await;
    let archived = post(
        &app,
        &format!(
            "/api/rooms/{}/archive",
            archived_room["id"].as_i64().unwrap()
        ),
        json!({}),
    )
    .await;
    assert_eq!(archived.status, StatusCode::OK, "{:?}", archived.body);

    let response = diagnostics(&app).await;
    assert_eq!(response.status, StatusCode::OK, "{:?}", response.body);
    assert_eq!(response.body["version"], env!("CARGO_PKG_VERSION"));
    assert!(response.body["startedAt"].as_i64().unwrap() > 0);
    assert!(response.body["uptimeMs"].as_i64().unwrap() >= 0);
    assert!(!response.body["storageRoot"].as_str().unwrap().is_empty());
    assert!(response.body["dbPath"].as_str().unwrap().ends_with("moon.db"));
    assert!(response.body["dbBytes"].as_u64().unwrap() > 0);
    assert_eq!(
        response.body["schemaVersion"],
        moon_server::db::migrations::LATEST_VERSION
    );
    let counts = &response.body["counts"];
    for key in [
        "agents",
        "rooms",
        "archivedRooms",
        "messages",
        "sessions",
        "tasks",
        "workflowRuns",
        "agentRuns",
        "queueJobs",
        "pendingInteractions",
        "orphanedInteractions",
    ] {
        assert!(
            counts[key].as_i64().is_some_and(|value| value >= 0),
            "missing count {key}: {counts:?}"
        );
    }
    assert!(counts["agents"].as_i64().unwrap() >= 1);
    assert!(counts["rooms"].as_i64().unwrap() >= 2);
    assert_eq!(counts["archivedRooms"], 1);
    assert_eq!(counts["queueJobs"], 0);
    assert_eq!(counts["pendingInteractions"], 0);
    assert_eq!(counts["orphanedInteractions"], 0);
    assert!(response.body["remoteServer"].is_null());
}

#[tokio::test]
async fn counts_cover_every_table_and_status_filter() {
    let app = setup().await;
    // 每张表写入互不相同的行数，且每张全表计数都混入两种 status/kind：
    // 误加过滤、过滤方向写反或表名互换都会让精确断言失败。
    let agent_a = create_agent(&app, "计数成员甲").await;
    let agent_b = create_agent(&app, "计数成员乙").await;
    let agent_a_id = agent_a["id"].as_i64().unwrap();
    let agent_b_id = agent_b["id"].as_i64().unwrap();
    let room = create_room(&app, "计数房间", &[agent_a_id, agent_b_id]).await;
    let room_id = room["id"].as_i64().unwrap();
    let archived = create_room(&app, "计数归档房间", &[]).await;
    let archived_id = archived["id"].as_i64().unwrap();
    create_room(&app, "计数普通房间", &[]).await;
    let direct = post_empty(
        &app,
        &format!("/api/agents/{agent_a_id}/direct-chat"),
    )
    .await;
    assert!(direct.status.is_success(), "{:?}", direct.body);
    let archived = post(
        &app,
        &format!("/api/rooms/{archived_id}/archive"),
        json!({}),
    )
    .await;
    assert_eq!(archived.status, StatusCode::OK, "{:?}", archived.body);

    let db = app.state.db.pool();

    // messages：5 = 3 final（1 条软删）+ 2 failed。
    for (seq, status, deleted) in [
        (1_i64, "final", None),
        (2, "final", None),
        (3, "final", Some(11_i64)),
        (4, "failed", None),
        (5, "failed", None),
    ] {
        sqlx::query(
            "INSERT INTO messages
               (room_id, seq, sender_type, status, content, created_at, deleted_at)
             VALUES (?, ?, 'user', ?, '内容', 10, ?)",
        )
        .bind(room_id)
        .bind(seq)
        .bind(status)
        .bind(deleted)
        .execute(db)
        .await
        .unwrap();
    }

    // sessions：6 = 2 active + 4 archived；活跃唯一索引按房间+成员区分。
    for (agent_id, status) in [
        (agent_a_id, "active"),
        (agent_b_id, "active"),
        (agent_a_id, "archived"),
        (agent_a_id, "archived"),
        (agent_b_id, "archived"),
        (agent_b_id, "archived"),
    ] {
        sqlx::query(
            "INSERT INTO agent_sessions
               (room_id, agent_id, harness, status, storage_dir, created_at)
             VALUES (?, ?, 'zcode', ?, '/tmp/session', 10)",
        )
        .bind(room_id)
        .bind(agent_id)
        .bind(status)
        .execute(db)
        .await
        .unwrap();
    }

    // tasks：7 = 4 pending + 3 done。
    for index in 0..7 {
        let status = if index < 4 { "pending" } else { "done" };
        sqlx::query(
            "INSERT INTO tasks (room_id, title, description, status, created_at, updated_at)
             VALUES (?, ?, '', ?, 10, 10)",
        )
        .bind(room_id)
        .bind(format!("任务 {index}"))
        .bind(status)
        .execute(db)
        .await
        .unwrap();
    }

    // agent_runs：9 = 4 succeeded + 5 failed。
    for index in 0..9 {
        let status = if index < 4 { "succeeded" } else { "failed" };
        sqlx::query(
            "INSERT INTO agent_runs (room_id, agent_id, status, prompt, created_at)
             VALUES (?, ?, ?, '任务', 10)",
        )
        .bind(room_id)
        .bind(agent_a_id)
        .bind(status)
        .execute(db)
        .await
        .unwrap();
    }

    // workflow_runs：8 = 5 succeeded + 3 failed。
    for index in 0..8 {
        let status = if index < 5 { "succeeded" } else { "failed" };
        sqlx::query(
            "INSERT INTO workflow_runs
               (name, version, script_hash, room_id, status, created_at, updated_at)
             VALUES (?, 1, 'hash', ?, ?, 10, 10)",
        )
        .bind(format!("flow-{index}"))
        .bind(room_id)
        .bind(status)
        .execute(db)
        .await
        .unwrap();
    }

    // queue_jobs：10 = 6 chat + 4 task。
    for index in 0..10 {
        let kind = if index < 6 { "chat" } else { "task" };
        sqlx::query(
            "INSERT INTO room_queue_jobs
               (room_id, agent_id, label, kind, instruction, enqueued_at)
             VALUES (?, ?, ?, ?, '指令', 10)",
        )
        .bind(room_id)
        .bind(agent_a_id)
        .bind(format!("标签 {index}"))
        .bind(kind)
        .execute(db)
        .await
        .unwrap();
    }

    // interactions：11 pending + 12 orphaned；无过滤总数为 23。
    let run_id: i64 = sqlx::query_scalar("SELECT MIN(id) FROM agent_runs")
        .fetch_one(db)
        .await
        .unwrap();
    for index in 0..11 {
        sqlx::query(
            "INSERT INTO interactions
               (room_id, run_id, request_id, kind, payload_json, status, created_at, expires_at)
             VALUES (?, ?, ?, 'approval', '{}', 'pending', 10, 20)",
        )
        .bind(room_id)
        .bind(run_id)
        .bind(format!("p{index}"))
        .execute(db)
        .await
        .unwrap();
    }
    for index in 0..12 {
        sqlx::query(
            "INSERT INTO interactions
               (room_id, run_id, request_id, kind, payload_json, status, created_at, expires_at)
             VALUES (?, ?, ?, 'approval', '{}', 'orphaned', 10, 20)",
        )
        .bind(room_id)
        .bind(run_id)
        .bind(format!("o{index}"))
        .execute(db)
        .await
        .unwrap();
    }

    let builtin_agents: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM agents WHERE builtin_role IS NOT NULL")
            .fetch_one(db)
            .await
            .unwrap();

    let response = diagnostics(&app).await;
    assert_eq!(response.status, StatusCode::OK, "{:?}", response.body);
    let counts = &response.body["counts"];
    assert_eq!(counts["agents"], 2 + builtin_agents);
    assert_eq!(counts["rooms"], 4);
    assert_eq!(counts["archivedRooms"], 1);
    assert_eq!(counts["messages"], 5);
    assert_eq!(counts["sessions"], 6);
    assert_eq!(counts["tasks"], 7);
    assert_eq!(counts["workflowRuns"], 8);
    assert_eq!(counts["agentRuns"], 9);
    assert_eq!(counts["queueJobs"], 10);
    assert_eq!(counts["pendingInteractions"], 11);
    assert_eq!(counts["orphanedInteractions"], 12);
}

#[tokio::test]
async fn repeated_reads_do_not_change_state() {
    let app = setup().await;
    let agent = create_agent(&app, "稳定成员").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let room = create_room(&app, "稳定房间", &[agent_id]).await;
    let room_id = room["id"].as_i64().unwrap();
    let db = app.state.db.pool();
    sqlx::query(
        "INSERT INTO messages
           (room_id, seq, sender_type, sender_agent_id, status, content, created_at)
         VALUES (?, 1, 'agent', ?, 'final', '原始内容', 10)",
    )
    .bind(room_id)
    .bind(agent_id)
    .execute(db)
    .await
    .unwrap();
    let task_id: i64 = sqlx::query_scalar(
        "INSERT INTO tasks (room_id, title, description, status, created_at, updated_at)
         VALUES (?, '稳定任务', '', 'pending', 10, 10)
         RETURNING id",
    )
    .bind(room_id)
    .fetch_one(db)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO task_events (task_id, type, payload_json, created_at)
         VALUES (?, 'created', '{}', 10)",
    )
    .bind(task_id)
    .execute(db)
    .await
    .unwrap();

    let first = diagnostics(&app).await;
    let second = diagnostics(&app).await;
    assert_eq!(first.status, StatusCode::OK);
    assert_eq!(second.status, StatusCode::OK);
    assert_eq!(first.body["counts"], second.body["counts"]);
    assert_eq!(first.body["schemaVersion"], second.body["schemaVersion"]);
    assert_eq!(first.body["counts"]["messages"], 1);

    // 已落库内容与未计数表都不应被诊断读取改写。
    let content: String = sqlx::query_scalar("SELECT content FROM messages WHERE room_id = ?")
        .bind(room_id)
        .fetch_one(db)
        .await
        .unwrap();
    assert_eq!(content, "原始内容");
    let name: String = sqlx::query_scalar("SELECT name FROM agents WHERE id = ?")
        .bind(agent_id)
        .fetch_one(db)
        .await
        .unwrap();
    assert_eq!(name, "稳定成员");
    let events: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM task_events")
        .fetch_one(db)
        .await
        .unwrap();
    assert_eq!(events, 1);
    let runs: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM agent_runs")
        .fetch_one(db)
        .await
        .unwrap();
    assert_eq!(runs, 0);
}

#[tokio::test]
async fn every_device_scope_is_forbidden() {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(dir.path().join("moon.db")).await.unwrap();
    let state = AppState::new_with_options(
        db,
        dir.path().join("sessions"),
        AppStateOptions {
            adapter_factory: None,
            hub: None,
            access_guard: Some(AccessGuard::new("host-token")),
            remote_server: None,
        },
    )
    .await
    .unwrap();
    let router = build_app(state.clone());
    let app = TestApp { router, state, dir };

    for (scope, name) in [
        (RemoteScope::ReadOnly, "只读诊断手机"),
        (RemoteScope::Operable, "可操作诊断手机"),
        (RemoteScope::Full, "完全诊断手机"),
    ] {
        let pairing = app
            .state
            .remote_access
            .create_pairing(scope)
            .unwrap();
        let device = app
            .state
            .remote_access
            .pair(&pairing.code, name)
            .await
            .unwrap();
        let response = app
            .router
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/diagnostics")
                    .header(header::AUTHORIZATION, format!("Bearer {}", device.token))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let status = response.status();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        let body: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(status, StatusCode::FORBIDDEN, "{name}: {body:?}");
        assert_eq!(body["error"]["code"], "FORBIDDEN");
        assert_eq!(body["error"]["message"], "诊断信息仅本机可访问");
    }
}

#[tokio::test]
async fn in_memory_database_reports_null_path_and_zero_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open_in_memory().await.unwrap();
    let state = AppState::new_with_options(
        db,
        dir.path().join("sessions"),
        AppStateOptions {
            adapter_factory: None,
            hub: None,
            access_guard: None,
            remote_server: None,
        },
    )
    .await
    .unwrap();
    let app = TestApp {
        router: build_app(state.clone()),
        state,
        dir,
    };

    let response = diagnostics(&app).await;
    assert_eq!(response.status, StatusCode::OK, "{:?}", response.body);
    assert!(response.body["dbPath"].is_null());
    assert_eq!(response.body["dbBytes"], 0);
}
