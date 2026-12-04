//! 通知：增量派生、归档排除、上限与参数校验。

use axum::http::StatusCode;
use serde_json::json;

use crate::common::{create_agent, create_room, get, post, setup, TestApp};

async fn create_room_with_agent(app: &TestApp, name: &str) -> (i64, i64) {
    let agent = create_agent(app, name).await;
    let agent_id = agent["id"].as_i64().unwrap();
    let room = create_room(app, &format!("{name}房"), &[agent_id]).await;
    (room["id"].as_i64().unwrap(), agent_id)
}

async fn insert_run(
    app: &TestApp,
    id: i64,
    room_id: i64,
    agent_id: i64,
    status: &str,
    finished_at: i64,
) {
    sqlx::query(
        "INSERT INTO agent_runs
           (id, room_id, agent_id, status, prompt, created_at, finished_at)
         VALUES (?, ?, ?, ?, '任务', ?, ?)",
    )
    .bind(id)
    .bind(room_id)
    .bind(agent_id)
    .bind(status)
    .bind(finished_at)
    .bind(finished_at)
    .execute(app.state.db.pool())
    .await
    .expect("insert run");
}

async fn insert_interaction(
    app: &TestApp,
    id: i64,
    room_id: i64,
    run_id: i64,
    status: &str,
    created_at: i64,
) {
    sqlx::query(
        "INSERT INTO interactions
           (id, room_id, run_id, request_id, kind, payload_json, status,
            created_at, expires_at)
         VALUES (?, ?, ?, ?, 'permission', '{}', ?, ?, ?)",
    )
    .bind(id)
    .bind(room_id)
    .bind(run_id)
    .bind(format!("req-{id}"))
    .bind(status)
    .bind(created_at)
    .bind(created_at + 60_000)
    .execute(app.state.db.pool())
    .await
    .expect("insert interaction");
}

#[tokio::test]
async fn lists_finished_failed_and_needs_you_since() {
    let app = setup().await;
    let (room_a, agent_a) = create_room_with_agent(&app, "通知A").await;
    let (room_b, agent_b) = create_room_with_agent(&app, "通知B").await;

    insert_run(&app, 1, room_a, agent_a, "succeeded", 100).await;
    insert_interaction(&app, 1, room_a, 1, "pending", 150).await;
    insert_run(&app, 2, room_a, agent_a, "failed", 200).await;
    insert_run(&app, 4, room_a, agent_a, "interrupted", 250).await;
    insert_run(&app, 3, room_b, agent_b, "succeeded", 300).await;

    let body = get(&app, "/api/notifications?since=0").await;
    assert_eq!(body.status, StatusCode::OK, "{:?}", body.body);
    let items = body.body["items"].as_array().unwrap();
    assert_eq!(items.len(), 4, "interrupted 不通知");
    assert_eq!(
        items.iter().map(|item| item["key"].as_str().unwrap()).collect::<Vec<_>>(),
        vec![
            "run:1:succeeded",
            "interaction:1",
            "run:2:failed",
            "run:3:succeeded"
        ]
    );
    assert_eq!(
        items
            .iter()
            .map(|item| item["kind"].as_str().unwrap())
            .collect::<Vec<_>>(),
        vec!["run_finished", "needs_you", "run_failed", "run_finished"]
    );
    assert_eq!(items[0]["roomName"], "通知A房");
    assert_eq!(items[0]["agentName"], "通知A");
    assert_eq!(items[0]["roomId"], room_a);
    assert_eq!(items[0]["agentId"], agent_a);
    assert_eq!(items[0]["createdAt"], 100);
    assert_eq!(body.body["latestAt"], 300);

    let default_since = get(&app, "/api/notifications").await;
    assert_eq!(
        default_since.status,
        StatusCode::OK,
        "{:?}",
        default_since.body
    );
    assert_eq!(
        default_since.body["items"].as_array().unwrap().len(),
        items.len(),
        "缺省 since 等价于 0"
    );

    let filtered = get(&app, "/api/notifications?since=160").await;
    let filtered_items = filtered.body["items"].as_array().unwrap();
    assert_eq!(
        filtered_items
            .iter()
            .map(|item| item["key"].as_str().unwrap())
            .collect::<Vec<_>>(),
        vec!["run:2:failed", "run:3:succeeded"]
    );
    assert_eq!(filtered.body["latestAt"], 300);
}

#[tokio::test]
async fn excludes_archived_rooms_and_validates_since() {
    let app = setup().await;
    let (room_id, agent_id) = create_room_with_agent(&app, "归档通知").await;
    insert_run(&app, 1, room_id, agent_id, "succeeded", 100).await;
    insert_interaction(&app, 1, room_id, 1, "pending", 50).await;

    let archived = post(&app, &format!("/api/rooms/{room_id}/archive"), json!({})).await;
    assert_eq!(archived.status, StatusCode::OK, "{:?}", archived.body);

    let body = get(&app, "/api/notifications?since=0").await;
    assert!(body.body["items"].as_array().unwrap().is_empty());
    assert_eq!(body.body["latestAt"], 0);

    for query in ["/api/notifications?since=abc", "/api/notifications?since=-1"] {
        let invalid = get(&app, query).await;
        assert_eq!(invalid.status, StatusCode::BAD_REQUEST, "{query}");
    }
}

#[tokio::test]
async fn caps_items_at_fifty() {
    let app = setup().await;
    let (room_id, agent_id) = create_room_with_agent(&app, "通知上限").await;
    for index in 0..55 {
        insert_run(
            &app,
            100 + index,
            room_id,
            agent_id,
            "succeeded",
            1000 + index,
        )
        .await;
    }

    let body = get(&app, "/api/notifications?since=0").await;
    let items = body.body["items"].as_array().unwrap();
    assert_eq!(items.len(), 50);
    assert_eq!(items.first().unwrap()["createdAt"], 1000);
    assert_eq!(items.last().unwrap()["createdAt"], 1049);

    let next = get(&app, "/api/notifications?since=1049").await;
    let next_items = next.body["items"].as_array().unwrap();
    assert_eq!(next_items.len(), 5);
    assert_eq!(next_items.first().unwrap()["createdAt"], 1050);
}
