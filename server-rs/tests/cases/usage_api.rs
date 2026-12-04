//! 用量成本端到端测试：运行快照、聚合、范围与单价 CRUD。


use std::sync::Arc;

use crate::common::{
    create_agent, create_room, delete, get, patch, post, put, setup_with_adapter, wait_for_runs,
};
use moon_server::adapters::{AdapterFactory, EventStream, HarnessAdapter};
use moon_server::db::migrations::LATEST_VERSION;
use moon_server::domain::agent::{Agent, HarnessKind};
use moon_server::domain::run_event::{RunEvent, RunInput};
use moon_server::error::AppError;
use serde_json::{json, Value};
use tower::ServiceExt;

struct ScriptAdapter {
    events: Vec<RunEvent>,
}

impl HarnessAdapter for ScriptAdapter {
    fn kind(&self) -> HarnessKind {
        HarnessKind::Fake
    }

    fn run(&self, _input: RunInput) -> EventStream {
        Box::pin(tokio_stream::iter(
            self.events.clone().into_iter().map(Ok::<_, AppError>),
        ))
    }
}

fn factory(events: Vec<RunEvent>) -> AdapterFactory {
    Arc::new(move |_agent: &Agent| {
        Ok(Arc::new(ScriptAdapter {
            events: events.clone(),
        }) as Arc<dyn HarnessAdapter>)
    })
}

/// 按智能体名返回不同 token 数，用于构造多分组与不同成本。
fn named_factory() -> AdapterFactory {
    Arc::new(|agent: &Agent| {
        let tokens = match agent.name.as_str() {
            "分组甲" => 4,
            "分组乙" => 6,
            "分组丙" => 10,
            "分组丁" => 2,
            other => panic!("未预期的智能体：{other}"),
        };
        Ok(Arc::new(ScriptAdapter {
            events: usage_events(tokens),
        }) as Arc<dyn HarnessAdapter>)
    })
}

fn usage_events(tokens: i64) -> Vec<RunEvent> {
    vec![
        RunEvent::Usage {
            token_count: Some(tokens),
            context_size: None,
            tool_call_count: None,
            duration_ms: None,
        },
        RunEvent::Final("完成".to_string()),
    ]
}

async fn set_model(app: &crate::common::TestApp, agent_id: i64, model: &str) {
    let response = patch(
        app,
        &format!("/api/agents/{agent_id}"),
        json!({ "modelConfig": { "model": model } }),
    )
    .await;
    assert_eq!(response.status, 200, "{:?}", response.body);
}

async fn put_price(app: &crate::common::TestApp, model: &str, price: i64) {
    let response = put(
        app,
        "/api/usage/prices",
        json!({ "modelId": model, "pricePerMillionMicros": price }),
    )
    .await;
    assert_eq!(response.status, 200, "{:?}", response.body);
}

async fn send_message(app: &crate::common::TestApp, room_id: i64, agent_name: &str, expected_runs: usize) {
    let response = post(
        app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": format!("@{agent_name} 检查一下") }),
    )
    .await;
    assert_eq!(response.status, 202, "{:?}", response.body);
    wait_for_runs(app, room_id, expected_runs).await;
}

async fn summary(app: &crate::common::TestApp) -> Value {
    let response = get(
        app,
        "/api/usage?from=0&to=4000000000000",
    )
    .await;
    assert_eq!(response.status, 200, "{:?}", response.body);
    response.body
}

#[tokio::test]
async fn summary_counts_tokens_costs_and_snapshotted_prices() {
    let app = setup_with_adapter(Some(factory(usage_events(1000)))).await;
    let agent = create_agent(&app, "用量成员").await;
    let agent_id = agent["id"].as_i64().unwrap();
    set_model(&app, agent_id, "m1").await;
    let room = create_room(&app, "用量房间", &[agent_id]).await;
    let room_id = room["id"].as_i64().unwrap();

    put_price(&app, "m1", 150_000).await;
    send_message(&app, room_id, "用量成员", 1).await;

    let first = summary(&app).await;
    assert_eq!(first["totals"]["runs"], 1);
    assert_eq!(first["totals"]["runsWithUsage"], 1);
    assert_eq!(first["totals"]["tokens"], 1000);
    // 1000 tokens × 150000 micros / 1e6 = 150 micros。
    assert_eq!(first["totals"]["costMicros"], 150);
    assert_eq!(first["totals"]["unpricedRuns"], 0);

    // 改价后旧运行仍用快照价，新运行用新价。
    put_price(&app, "m1", 250_000).await;
    send_message(&app, room_id, "用量成员", 2).await;
    let second = summary(&app).await;
    assert_eq!(second["totals"]["runs"], 2);
    assert_eq!(second["totals"]["tokens"], 2000);
    assert_eq!(second["totals"]["costMicros"], 400);

    let by_model = second["byModel"].as_array().unwrap();
    assert_eq!(by_model.len(), 1);
    assert_eq!(by_model[0]["key"], "m1");
    assert_eq!(by_model[0]["label"], "m1");
    assert_eq!(by_model[0]["runs"], 2);
    assert_eq!(by_model[0]["tokens"], 2000);
    assert_eq!(by_model[0]["costMicros"], 400);
    assert_eq!(by_model[0]["unpricedRuns"], 0);

    let by_agent = second["byAgent"].as_array().unwrap();
    assert_eq!(by_agent.len(), 1);
    assert_eq!(by_agent[0]["label"], "用量成员");
    assert_eq!(by_agent[0]["runs"], 2);
    let by_room = second["byRoom"].as_array().unwrap();
    assert_eq!(by_room[0]["label"], "用量房间");
    assert_eq!(by_room[0]["runs"], 2);

    let by_day = second["byDay"].as_array().unwrap();
    assert!(!by_day.is_empty());
    let day_tokens: i64 = by_day
        .iter()
        .map(|row| row["tokens"].as_i64().unwrap())
        .sum();
    assert_eq!(day_tokens, 2000);
}

/// 把某个智能体最近一次运行的 created_at 改成固定时间，用于构造跨天与边界。
async fn move_run(app: &crate::common::TestApp, runs: &[Value], agent_id: i64, created_at: i64) {
    let run = runs
        .iter()
        .find(|run| run["agentId"] == agent_id)
        .expect("找不到指定智能体的运行");
    let run_id = run["id"].as_i64().unwrap();
    sqlx::query("UPDATE agent_runs SET created_at = ? WHERE id = ?")
        .bind(created_at)
        .bind(run_id)
        .execute(app.state.db.pool())
        .await
        .unwrap();
}

const DAY_ONE: i64 = 1_700_000_000_000;
const DAY_TWO: i64 = DAY_ONE + 86_400_000;

#[tokio::test]
async fn summary_groups_by_model_agent_room_and_day() {
    let app = setup_with_adapter(Some(named_factory())).await;
    let agent_a = create_agent(&app, "分组甲").await;
    let agent_a_id = agent_a["id"].as_i64().unwrap();
    let agent_b = create_agent(&app, "分组乙").await;
    let agent_b_id = agent_b["id"].as_i64().unwrap();
    let agent_c = create_agent(&app, "分组丙").await;
    let agent_c_id = agent_c["id"].as_i64().unwrap();
    let agent_d = create_agent(&app, "分组丁").await;
    let agent_d_id = agent_d["id"].as_i64().unwrap();
    set_model(&app, agent_a_id, "m1").await;
    set_model(&app, agent_b_id, "m3").await;
    set_model(&app, agent_c_id, "m2").await;
    set_model(&app, agent_d_id, "m4").await;

    let room_one = create_room(&app, "分组房间一", &[agent_a_id, agent_b_id]).await;
    let room_one_id = room_one["id"].as_i64().unwrap();
    let room_two = create_room(&app, "分组房间二", &[agent_c_id, agent_d_id]).await;
    let room_two_id = room_two["id"].as_i64().unwrap();

    put_price(&app, "m1", 125_000).await;
    put_price(&app, "m3", 250_000).await;
    put_price(&app, "m2", 500_000).await;
    put_price(&app, "m4", 500_000).await;

    send_message(&app, room_one_id, "分组甲", 1).await;
    send_message(&app, room_one_id, "分组乙", 2).await;
    send_message(&app, room_two_id, "分组丙", 1).await;
    send_message(&app, room_two_id, "分组丁", 2).await;

    // 固定 created_at：丁在前一天，其余在次日，避免跨午夜造成日期漂移。
    let runs_one = wait_for_runs(&app, room_one_id, 2).await;
    let runs_two = wait_for_runs(&app, room_two_id, 2).await;
    move_run(&app, &runs_one, agent_a_id, DAY_TWO).await;
    move_run(&app, &runs_one, agent_b_id, DAY_TWO + 1).await;
    move_run(&app, &runs_two, agent_c_id, DAY_TWO + 2).await;
    move_run(&app, &runs_two, agent_d_id, DAY_ONE).await;

    let body = summary(&app).await;
    assert_eq!(body["totals"]["runs"], 4);
    assert_eq!(body["totals"]["runsWithUsage"], 4);
    assert_eq!(body["totals"]["tokens"], 22);
    // 逐条成本 1/2/5/1 求和为 9；先求和再四舍五入会得到 8。
    assert_eq!(body["totals"]["costMicros"], 9);
    assert_eq!(body["totals"]["unpricedRuns"], 0);

    let by_model = body["byModel"].as_array().unwrap();
    let model_keys: Vec<&str> = by_model
        .iter()
        .map(|row| row["key"].as_str().unwrap())
        .collect();
    assert_eq!(model_keys, vec!["m2", "m3", "m1", "m4"]);
    let model_costs: Vec<i64> = by_model
        .iter()
        .map(|row| row["costMicros"].as_i64().unwrap())
        .collect();
    assert_eq!(model_costs, vec![5, 2, 1, 1]);
    assert_eq!(by_model[0]["tokens"], 10);
    assert_eq!(by_model[1]["tokens"], 6);
    assert_eq!(by_model[2]["tokens"], 4);
    assert_eq!(by_model[3]["tokens"], 2);

    let by_agent = body["byAgent"].as_array().unwrap();
    let agent_labels: Vec<&str> = by_agent
        .iter()
        .map(|row| row["label"].as_str().unwrap())
        .collect();
    assert_eq!(agent_labels, vec!["分组丙", "分组乙", "分组甲", "分组丁"]);
    let agent_costs: Vec<i64> = by_agent
        .iter()
        .map(|row| row["costMicros"].as_i64().unwrap())
        .collect();
    assert_eq!(agent_costs, vec![5, 2, 1, 1]);

    let by_room = body["byRoom"].as_array().unwrap();
    assert_eq!(by_room.len(), 2);
    assert_eq!(by_room[0]["label"], "分组房间二");
    assert_eq!(by_room[0]["runs"], 2);
    assert_eq!(by_room[0]["tokens"], 12);
    assert_eq!(by_room[0]["costMicros"], 6);
    assert_eq!(by_room[1]["label"], "分组房间一");
    assert_eq!(by_room[1]["runs"], 2);
    assert_eq!(by_room[1]["tokens"], 10);
    assert_eq!(by_room[1]["costMicros"], 3);

    let by_day = body["byDay"].as_array().unwrap();
    assert_eq!(by_day.len(), 2);
    assert!(by_day[0]["day"].as_str().unwrap() < by_day[1]["day"].as_str().unwrap());
    assert_eq!(by_day[0]["runs"], 1);
    assert_eq!(by_day[0]["tokens"], 2);
    assert_eq!(by_day[0]["costMicros"], 1);
    assert_eq!(by_day[1]["runs"], 3);
    assert_eq!(by_day[1]["tokens"], 20);
    assert_eq!(by_day[1]["costMicros"], 8);

    // 闭区间：恰为边界时计入，越过任一端即排除。
    let exact = get(
        &app,
        &format!("/api/usage?from={DAY_ONE}&to={DAY_ONE}"),
    )
    .await;
    assert_eq!(exact.status, 200, "{:?}", exact.body);
    assert_eq!(exact.body["totals"]["runs"], 1);
    assert_eq!(exact.body["byModel"][0]["key"], "m4");

    let after = get(
        &app,
        &format!("/api/usage?from={}&to=4000000000000", DAY_ONE + 1),
    )
    .await;
    assert_eq!(after.status, 200, "{:?}", after.body);
    assert_eq!(after.body["totals"]["runs"], 3);

    let before = get(&app, &format!("/api/usage?from=0&to={}", DAY_ONE - 1)).await;
    assert_eq!(before.status, 200, "{:?}", before.body);
    assert_eq!(before.body["totals"]["runs"], 0);
}

#[tokio::test]
async fn unpriced_runs_keep_tokens_but_no_cost() {
    let app = setup_with_adapter(Some(factory(usage_events(1000)))).await;
    let agent = create_agent(&app, "未定价成员").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let room = create_room(&app, "未定价房间", &[agent_id]).await;
    let room_id = room["id"].as_i64().unwrap();
    send_message(&app, room_id, "未定价成员", 1).await;

    let body = summary(&app).await;
    assert_eq!(body["totals"]["runs"], 1);
    assert_eq!(body["totals"]["tokens"], 1000);
    assert_eq!(body["totals"]["costMicros"], 0);
    assert_eq!(body["totals"]["unpricedRuns"], 1);

    let by_model = body["byModel"].as_array().unwrap();
    assert_eq!(by_model[0]["key"], "");
    assert_eq!(by_model[0]["label"], "未记录模型");
    assert_eq!(by_model[0]["unpricedRuns"], 1);
}

#[tokio::test]
async fn range_filters_runs_and_rejects_inverted_bounds() {
    let app = setup_with_adapter(Some(factory(usage_events(1000)))).await;
    let agent = create_agent(&app, "范围成员").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let room = create_room(&app, "范围房间", &[agent_id]).await;
    let room_id = room["id"].as_i64().unwrap();
    send_message(&app, room_id, "范围成员", 1).await;

    let empty = get(&app, "/api/usage?from=4000000000000&to=4000000000001").await;
    assert_eq!(empty.status, 200, "{:?}", empty.body);
    assert_eq!(empty.body["totals"]["runs"], 0);
    assert_eq!(empty.body["byModel"], json!([]));

    let inverted = get(&app, "/api/usage?from=2&to=1").await;
    assert_eq!(inverted.status, 400, "{:?}", inverted.body);
}

#[tokio::test]
async fn price_crud_validates_and_trims_model_ids() {
    let app = setup_with_adapter(None).await;

    let empty = get(&app, "/api/usage/prices").await;
    assert_eq!(empty.status, 200);
    assert_eq!(empty.body, json!([]));

    put_price(&app, "  agnes/agnes-3.0-flash  ", 250_000).await;
    put_price(&app, "m1", 150_000).await;
    let listed = get(&app, "/api/usage/prices").await;
    assert_eq!(listed.status, 200);
    let models: Vec<&str> = listed.body
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["modelId"].as_str().unwrap())
        .collect();
    assert_eq!(models, vec!["agnes/agnes-3.0-flash", "m1"]);
    assert_eq!(listed.body[0]["pricePerMillionMicros"], 250_000);

    for (payload, expected) in [
        (json!({ "modelId": "  ", "pricePerMillionMicros": 1 }), 400),
        (json!({ "modelId": "m1", "pricePerMillionMicros": 0 }), 400),
        (json!({ "modelId": "m1", "pricePerMillionMicros": -5 }), 400),
        (
            json!({ "modelId": "m1", "pricePerMillionMicros": 1_000_000_000_001i64 }),
            400,
        ),
        (json!({ "modelId": "m1", "pricePerMillionMicros": "1.5" }), 400),
    ] {
        let response = put(&app, "/api/usage/prices", payload).await;
        assert_eq!(response.status, expected, "{:?}", response.body);
    }

    let invalid_json = app
        .router
        .clone()
        .oneshot(
            axum::http::Request::builder()
                .method(axum::http::Method::PUT)
                .uri("/api/usage/prices")
                .header(axum::http::header::CONTENT_TYPE, "application/json")
                .body(axum::body::Body::from("{not json"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(invalid_json.status(), 400);

    let removed = delete(&app, "/api/usage/prices?modelId=agnes%2Fagnes-3.0-flash").await;
    assert_eq!(removed.status, 204);
    let removed_again = delete(&app, "/api/usage/prices?modelId=agnes%2Fagnes-3.0-flash").await;
    assert_eq!(removed_again.status, 204);
    let listed = get(&app, "/api/usage/prices").await;
    assert_eq!(listed.body.as_array().unwrap().len(), 1);
    assert_eq!(listed.body[0]["modelId"], "m1");

    let missing = delete(&app, "/api/usage/prices").await;
    assert_eq!(missing.status, 400);

    // 长度与单价的上下界：恰好 128 字符、单价 1 与 1e12 可保存；129 字符拒绝。
    let max_id = "x".repeat(128);
    put_price(&app, &max_id, 1).await;
    put_price(&app, &max_id, 1_000_000_000_000).await;
    let too_long = "x".repeat(129);
    let response = put(
        &app,
        "/api/usage/prices",
        json!({ "modelId": too_long, "pricePerMillionMicros": 1 }),
    )
    .await;
    assert_eq!(response.status, 400, "{:?}", response.body);
}

#[tokio::test]
async fn migration_adds_snapshot_columns_and_price_table() {
    let app = setup_with_adapter(None).await;
    let version: i64 = sqlx::query_scalar("PRAGMA user_version")
        .fetch_one(app.state.db.pool())
        .await
        .unwrap();
    assert_eq!(version, LATEST_VERSION);
    let columns: Vec<String> = sqlx::query_scalar("SELECT name FROM pragma_table_info('agent_runs')")
        .fetch_all(app.state.db.pool())
        .await
        .unwrap();
    assert!(columns.iter().any(|name| name == "model_id"));
    assert!(columns.iter().any(|name| name == "model_price_micros"));
    let table: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'model_prices'",
    )
    .fetch_one(app.state.db.pool())
    .await
    .unwrap();
    assert_eq!(table, 1);
}
