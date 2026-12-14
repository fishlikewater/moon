//! 收件箱：四分区派生、done/snooze 覆盖、动作边界与隔离。

use axum::http::StatusCode;
use serde_json::{json, Value};

use crate::common::{create_agent, create_room, get, post, setup, TestApp};

async fn create_room_with_agent(app: &TestApp, name: &str) -> (i64, i64) {
    let agent = create_agent(app, name).await;
    let agent_id = agent["id"].as_i64().unwrap();
    let room = create_room(app, &format!("{name}房"), &[agent_id]).await;
    (room["id"].as_i64().unwrap(), agent_id)
}

async fn insert_run(app: &TestApp, id: i64, room_id: i64, agent_id: i64, status: &str) {
    sqlx::query(
        "INSERT INTO agent_runs (id, room_id, agent_id, status, prompt, created_at)
         VALUES (?, ?, ?, ?, '任务', 10)",
    )
    .bind(id)
    .bind(room_id)
    .bind(agent_id)
    .bind(status)
    .execute(app.state.db.pool())
    .await
    .expect("insert run");
}

async fn insert_failed_run(
    app: &TestApp,
    id: i64,
    room_id: i64,
    agent_id: i64,
    created_at: i64,
    finished_at: i64,
) {
    sqlx::query(
        "INSERT INTO agent_runs
           (id, room_id, agent_id, status, prompt, created_at, finished_at)
         VALUES (?, ?, ?, 'failed', '任务', ?, ?)",
    )
    .bind(id)
    .bind(room_id)
    .bind(agent_id)
    .bind(created_at)
    .bind(finished_at)
    .execute(app.state.db.pool())
    .await
    .expect("insert failed run");
}

async fn insert_pending_interaction(
    app: &TestApp,
    room_id: i64,
    run_id: i64,
    request_id: &str,
) -> i64 {
    let payload = json!({
        "id": request_id,
        "kind": "permission",
        "title": "Bash 请求授权",
        "detail": null,
        "options": [{ "id": "allow", "label": "允许", "description": null, "kind": "allow_once" }],
        "expiresAt": 9_999_999_999_999_i64,
    });
    sqlx::query(
        "INSERT INTO interactions
           (room_id, run_id, request_id, kind, payload_json, status,
            decision_json, created_at, resolved_at, expires_at)
         VALUES (?, ?, ?, 'permission', ?, 'pending', NULL, 10, NULL, ?)",
    )
    .bind(room_id)
    .bind(run_id)
    .bind(request_id)
    .bind(payload.to_string())
    .bind(9_999_999_999_999_i64)
    .execute(app.state.db.pool())
    .await
    .expect("insert interaction");
    sqlx::query_scalar("SELECT id FROM interactions WHERE run_id = ? AND request_id = ?")
        .bind(run_id)
        .bind(request_id)
        .fetch_one(app.state.db.pool())
        .await
        .expect("interaction id")
}

async fn insert_unread_message(app: &TestApp, room_id: i64, agent_id: i64, id: i64) {
    sqlx::query(
        "INSERT INTO messages
           (id, room_id, seq, sender_type, sender_agent_id, status, kind,
            content, created_at)
         VALUES (?, ?, 1, 'agent', ?, 'final', 'reply', '完成', 40)",
    )
    .bind(id)
    .bind(room_id)
    .bind(agent_id)
    .execute(app.state.db.pool())
    .await
    .expect("insert message");
}

fn find_item(response: &Value, key: &str) -> Value {
    response["items"]
        .as_array()
        .expect("items array")
        .iter()
        .find(|item| item["key"] == key)
        .cloned()
        .unwrap_or_else(|| panic!("收件箱缺少 {key}：{response}"))
}

#[tokio::test]
async fn inbox_lists_four_sources_with_counts() {
    let app = setup().await;
    let (room_id, agent_id) = create_room_with_agent(&app, "收件箱来源").await;
    insert_run(&app, 1, room_id, agent_id, "running").await;
    insert_failed_run(&app, 2, room_id, agent_id, 20, 30).await;
    let interaction_id = insert_pending_interaction(&app, room_id, 1, "req-1").await;
    insert_unread_message(&app, room_id, agent_id, 100).await;

    let response = get(&app, "/api/inbox").await;
    assert_eq!(response.status, StatusCode::OK, "{:?}", response.body);

    let interaction = find_item(&response.body, &format!("interaction:{interaction_id}"));
    assert_eq!(interaction["section"], "needs_you");
    assert_eq!(interaction["reason"], "approval");
    assert_eq!(interaction["roomId"], room_id);
    assert_eq!(interaction["agentId"], agent_id);
    assert_eq!(interaction["interactionStatus"], "pending");

    let failed = find_item(&response.body, "run:2:failed");
    assert_eq!(failed["section"], "needs_you");
    assert_eq!(failed["reason"], "failed");

    let running = find_item(&response.body, "run:1:running");
    assert_eq!(running["section"], "running");
    assert_eq!(running["reason"], "running");

    let unread = find_item(&response.body, &format!("room:{room_id}:unread"));
    assert_eq!(unread["section"], "needs_you");
    assert_eq!(unread["reason"], "unread");
    assert_eq!(unread["unreadCount"], 1);

    assert_eq!(response.body["counts"]["needsYou"], 3);
    assert_eq!(response.body["counts"]["running"], 1);
    assert_eq!(response.body["counts"]["snoozed"], 0);
    assert_eq!(response.body["counts"]["done"], 0);

    let counts = get(&app, "/api/inbox/counts").await;
    assert_eq!(counts.status, StatusCode::OK, "{:?}", counts.body);
    assert_eq!(counts.body["needsYou"], 3);
    assert_eq!(counts.body["running"], 1);
}

#[tokio::test]
async fn done_hides_item_without_touching_source() {
    let app = setup().await;
    let (room_id, agent_id) = create_room_with_agent(&app, "完成覆盖").await;
    insert_failed_run(&app, 3, room_id, agent_id, 20, 30).await;

    let done = post(&app, "/api/inbox/run:3:failed/done", json!({})).await;
    assert_eq!(done.status, StatusCode::OK, "{:?}", done.body);

    let response = get(&app, "/api/inbox").await;
    let failed = find_item(&response.body, "run:3:failed");
    assert_eq!(failed["section"], "done");
    assert_eq!(response.body["counts"]["done"], 1);
    assert_eq!(response.body["counts"]["needsYou"], 0);

    let status: String = sqlx::query_scalar("SELECT status FROM agent_runs WHERE id = 3")
        .fetch_one(app.state.db.pool())
        .await
        .expect("run status");
    assert_eq!(status, "failed", "done 只写覆盖状态，不改运行");
}

#[tokio::test]
async fn pending_and_running_reject_done() {
    let app = setup().await;
    let (room_id, agent_id) = create_room_with_agent(&app, "动作边界").await;
    insert_run(&app, 4, room_id, agent_id, "running").await;
    let interaction_id = insert_pending_interaction(&app, room_id, 4, "req-1").await;

    let running = post(&app, "/api/inbox/run:4:running/done", json!({})).await;
    assert_eq!(running.status, StatusCode::CONFLICT, "{:?}", running.body);

    let snoozed = post(
        &app,
        "/api/inbox/run:4:running/snooze",
        json!({ "until": "1h" }),
    )
    .await;
    assert_eq!(snoozed.status, StatusCode::OK, "{:?}", snoozed.body);
    let snoozed_done = post(&app, "/api/inbox/run:4:running/done", json!({})).await;
    assert_eq!(
        snoozed_done.status,
        StatusCode::CONFLICT,
        "snoozed 的进行中运行仍不能 done：{:?}",
        snoozed_done.body
    );

    let pending = post(
        &app,
        &format!("/api/inbox/interaction:{interaction_id}/done"),
        json!({}),
    )
    .await;
    assert_eq!(pending.status, StatusCode::CONFLICT, "{:?}", pending.body);

    let stored: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM inbox_state WHERE status = 'done'")
        .fetch_one(app.state.db.pool())
        .await
        .expect("inbox_state count");
    assert_eq!(stored, 0, "被拒绝的动作不得写 done");

    let unknown = post(&app, "/api/inbox/missing:1/done", json!({})).await;
    assert_eq!(unknown.status, StatusCode::NOT_FOUND, "{:?}", unknown.body);
}

#[tokio::test]
async fn snooze_roundtrip_expiry_and_validation() {
    let app = setup().await;
    let (room_id, agent_id) = create_room_with_agent(&app, "稍后处理").await;
    insert_unread_message(&app, room_id, agent_id, 100).await;
    let key = format!("room:{room_id}:unread");

    let snoozed = post(&app, &format!("/api/inbox/{key}/snooze"), json!({ "until": "1h" })).await;
    assert_eq!(snoozed.status, StatusCode::OK, "{:?}", snoozed.body);

    let response = get(&app, "/api/inbox").await;
    let item = find_item(&response.body, &key);
    assert_eq!(item["section"], "snoozed");
    assert!(item["snoozedUntil"].as_i64().is_some());
    assert_eq!(response.body["counts"]["snoozed"], 1);
    assert_eq!(response.body["counts"]["needsYou"], 0);

    sqlx::query("UPDATE inbox_state SET snoozed_until = 1 WHERE item_key = ?")
        .bind(&key)
        .execute(app.state.db.pool())
        .await
        .expect("force expiry");
    let response = get(&app, "/api/inbox").await;
    assert_eq!(
        find_item(&response.body, &key)["section"],
        "needs_you",
        "到点后回原分区"
    );

    let invalid = post(&app, &format!("/api/inbox/{key}/snooze"), json!({ "until": "later" })).await;
    assert_eq!(invalid.status, StatusCode::BAD_REQUEST, "{:?}", invalid.body);

    insert_failed_run(&app, 6, room_id, agent_id, 20, 30).await;
    post(&app, "/api/inbox/run:6:failed/done", json!({})).await;
    let done_snooze = post(
        &app,
        "/api/inbox/run:6:failed/snooze",
        json!({ "until": "tomorrow" }),
    )
    .await;
    assert_eq!(done_snooze.status, StatusCode::CONFLICT, "{:?}", done_snooze.body);
}

#[tokio::test]
async fn terminal_interactions_land_in_done() {
    let app = setup().await;
    let (room_id, agent_id) = create_room_with_agent(&app, "终态交互").await;
    insert_run(&app, 7, room_id, agent_id, "running").await;
    let interaction_id = insert_pending_interaction(&app, room_id, 7, "req-1").await;
    sqlx::query("UPDATE interactions SET status = 'expired', resolved_at = 50 WHERE id = ?")
        .bind(interaction_id)
        .execute(app.state.db.pool())
        .await
        .expect("expire interaction");

    let response = get(&app, "/api/inbox").await;
    let item = find_item(&response.body, &format!("interaction:{interaction_id}"));
    assert_eq!(item["section"], "done");
    assert_eq!(item["interactionStatus"], "expired");
    assert_eq!(response.body["counts"]["done"], 1);
}

#[tokio::test]
async fn derives_task_and_workflow_attention() {
    let app = setup().await;
    let (room_id, _agent_id) = create_room_with_agent(&app, "注意力").await;

    sqlx::query(
        "INSERT INTO tasks (id, room_id, title, status, created_at, updated_at)
         VALUES (101, ?, '待验收任务', 'review', 100, 101),
                (102, ?, '阻塞任务', 'blocked', 102, 103)",
    )
    .bind(room_id)
    .bind(room_id)
    .execute(app.state.db.pool())
    .await
    .expect("insert tasks");

    sqlx::query(
        "INSERT INTO workflow_runs
           (id, name, version, script_hash, room_id, status, created_at, updated_at)
         VALUES (201, '等待流', 1, 'hash', ?, 'paused', 200, 201),
                (202, '失败流', 1, 'hash', ?, 'failed', 202, 203)",
    )
    .bind(room_id)
    .bind(room_id)
    .execute(app.state.db.pool())
    .await
    .expect("insert workflows");
    sqlx::query(
        "INSERT INTO workflow_steps (id, run_id, name, kind, status, started_at)
         VALUES (301, 201, '确认', 'ask', 'waiting', 201)",
    )
    .execute(app.state.db.pool())
    .await
    .expect("insert waiting step");

    let response = get(&app, "/api/inbox").await;
    assert_eq!(response.status, StatusCode::OK);
    let items = response.body["items"].as_array().unwrap();
    let find = |key: &str| {
        items
            .iter()
            .find(|item| item["key"] == key)
            .unwrap_or_else(|| panic!("缺少收件箱项 {key}: {items:?}"))
    };

    let review = find("task:101:review");
    assert_eq!(review["reason"], "review");
    assert_eq!(review["section"], "needs_you");
    assert_eq!(review["taskId"], 101);
    assert_eq!(find("task:102:blocked")["reason"], "blocked");
    assert_eq!(find("workflow:201:waiting")["reason"], "question");
    assert_eq!(find("workflow:201:waiting")["workflowRunId"], 201);
    assert_eq!(find("workflow:202:failed")["reason"], "failed");

    let done = post(&app, "/api/inbox/task:101:review/done", json!({})).await;
    assert_eq!(done.status, StatusCode::OK, "{:?}", done.body);
    let after = get(&app, "/api/inbox").await;
    assert!(
        after.body["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item["key"] == "task:101:review" && item["section"] == "done"),
        "完成任务只写收件箱覆盖状态"
    );
}
