
use axum::http::StatusCode;
use crate::common::{create_agent, create_room, get, setup};

/// 插入一条运行记录并返回其 id。
async fn insert_run(app: &crate::common::TestApp, room_id: i64, agent_id: i64, status: &str) -> i64 {
    sqlx::query(
        "INSERT INTO agent_runs (room_id, agent_id, status, prompt, created_at)
         VALUES (?, ?, ?, 'p', 1)",
    )
    .bind(room_id)
    .bind(agent_id)
    .bind(status)
    .execute(app.state.db.pool())
    .await
    .unwrap();
    sqlx::query_scalar("SELECT MAX(id) FROM agent_runs")
        .fetch_one(app.state.db.pool())
        .await
        .unwrap()
}

#[tokio::test]
async fn active_runs_only_returns_running_in_id_order() {
    let app = setup().await;
    let agent = create_agent(&app, "运行查询").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let room = create_room(&app, "运行房间", &[agent_id]).await;
    let room_id = room["id"].as_i64().unwrap();

    let first = insert_run(&app, room_id, agent_id, "running").await;
    let succeeded = insert_run(&app, room_id, agent_id, "succeeded").await;
    let second = insert_run(&app, room_id, agent_id, "running").await;
    let failed = insert_run(&app, room_id, agent_id, "failed").await;

    let response = get(&app, "/api/runs/active").await;
    assert_eq!(response.status, StatusCode::OK);
    let runs = response.body.as_array().unwrap();
    assert_eq!(
        runs.iter()
            .map(|run| run["id"].as_i64().unwrap())
            .collect::<Vec<_>>(),
        vec![first, second],
        "只返回 running，并按 id 升序"
    );
    assert!(runs
        .iter()
        .all(|run| run["status"] == "running" && run["roomId"] == room_id));
    assert!(
        runs.iter()
            .all(|run| run["id"].as_i64() != Some(succeeded) && run["id"].as_i64() != Some(failed)),
        "结束运行不返回"
    );

    sqlx::query("UPDATE agent_runs SET status = 'succeeded' WHERE id = ?")
        .bind(first)
        .execute(app.state.db.pool())
        .await
        .unwrap();

    let after_finish = get(&app, "/api/runs/active").await;
    assert_eq!(after_finish.status, StatusCode::OK);
    assert_eq!(
        after_finish
            .body
            .as_array()
            .unwrap()
            .iter()
            .map(|run| run["id"].as_i64().unwrap())
            .collect::<Vec<_>>(),
        vec![second],
        "运行结束后下一次查询不再返回"
    );

    sqlx::query("UPDATE agent_runs SET status = 'interrupted' WHERE id = ?")
        .bind(second)
        .execute(app.state.db.pool())
        .await
        .unwrap();

    let empty = get(&app, "/api/runs/active").await;
    assert_eq!(empty.status, StatusCode::OK);
    assert_eq!(empty.body.as_array().unwrap().len(), 0, "无 running 时返回空数组");
}
