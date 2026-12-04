//! 成员级例行任务：CRUD 契约与调度触发集成测试。
//!
//! 覆盖：创建时直聊绑定、参数校验、跨智能体归属、启停与删除；
//! 到期只触发一次、重复 tick 不重复、暂停/忙跳过、库内非法 cron 降级、
//! 删除智能体级联清理。


use std::sync::Arc;

use axum::http::StatusCode;
use crate::common::{create_agent, delete, get, patch, post, setup, setup_with_adapter, TestApp};
use moon_server::adapters::{AdapterFactory, EventStream, HarnessAdapter};
use moon_server::domain::agent::{Agent, HarnessKind};
use moon_server::domain::run_event::{RunEvent, RunInput};
use serde_json::{json, Value};

struct HangAdapter;

impl HarnessAdapter for HangAdapter {
    fn kind(&self) -> HarnessKind {
        HarnessKind::Fake
    }

    fn run(&self, _input: RunInput) -> EventStream {
        Box::pin(tokio_stream::pending::<Result<RunEvent, moon_server::error::AppError>>())
    }
}

fn hang_factory() -> AdapterFactory {
    Arc::new(|_agent: &Agent| Ok(Arc::new(HangAdapter)))
}

struct TextAdapter;

impl HarnessAdapter for TextAdapter {
    fn kind(&self) -> HarnessKind {
        HarnessKind::Fake
    }

    fn run(&self, _input: RunInput) -> EventStream {
        Box::pin(tokio_stream::iter(vec![
            Ok(RunEvent::TextDelta("例行完成".to_string())),
            Ok(RunEvent::Final("例行完成".to_string())),
        ]))
    }
}

fn text_factory() -> AdapterFactory {
    Arc::new(|_agent: &Agent| Ok(Arc::new(TextAdapter)))
}

async fn create_routine(app: &TestApp, agent_id: i64, name: &str, cron: &str) -> Value {
    let response = post(
        app,
        &format!("/api/agents/{agent_id}/routines"),
        json!({
            "name": name,
            "cron": cron,
            "prompt": format!("{name} 的执行指令"),
        }),
    )
    .await;
    assert_eq!(
        response.status,
        StatusCode::CREATED,
        "create routine failed: {:?}",
        response.body
    );
    response.body
}

async fn list_routines(app: &TestApp, agent_id: i64) -> Vec<Value> {
    let response = get(app, &format!("/api/agents/{agent_id}/routines")).await;
    assert_eq!(response.status, StatusCode::OK, "{:?}", response.body);
    response.body.as_array().unwrap().clone()
}

async fn room_messages(app: &TestApp, room_id: i64) -> Vec<Value> {
    let response = get(app, &format!("/api/rooms/{room_id}/messages")).await;
    assert_eq!(response.status, StatusCode::OK, "{:?}", response.body);
    response.body.as_array().unwrap().clone()
}

#[tokio::test]
async fn create_routine_binds_direct_chat_and_validates_input() {
    let app = setup().await;
    let agent = create_agent(&app, "例行成员").await;
    let agent_id = agent["id"].as_i64().unwrap();

    let routine = create_routine(&app, agent_id, "每日巡检", "*/5 * * * *").await;
    assert_eq!(routine["agentId"].as_i64(), Some(agent_id));
    assert_eq!(routine["enabled"], true);
    assert!(routine["nextRunAt"].as_i64().unwrap() > moon_server::domain::now_ms());
    let room_id = routine["roomId"].as_i64().expect("roomId");
    assert!(room_id > 0);

    // 直聊被幂等创建，且任务列表可读回。
    let direct = get(&app, &format!("/api/agents/{agent_id}/direct-chat")).await;
    assert_eq!(direct.status, StatusCode::OK);
    assert_eq!(direct.body["id"].as_i64(), Some(room_id));
    assert_eq!(list_routines(&app, agent_id).await.len(), 1);

    let invalid_cron = post(
        &app,
        &format!("/api/agents/{agent_id}/routines"),
        json!({ "name": "坏表达式", "cron": "61 * * * *", "prompt": "不会创建" }),
    )
    .await;
    assert_eq!(invalid_cron.status, StatusCode::BAD_REQUEST);
    assert!(
        invalid_cron.body["error"]["message"]
            .as_str()
            .is_some_and(|message| message.contains("cron")),
        "{:?}",
        invalid_cron.body
    );

    let empty_name = post(
        &app,
        &format!("/api/agents/{agent_id}/routines"),
        json!({ "name": "  ", "cron": "* * * * *", "prompt": "x" }),
    )
    .await;
    assert_eq!(empty_name.status, StatusCode::BAD_REQUEST);

    let long_prompt = post(
        &app,
        &format!("/api/agents/{agent_id}/routines"),
        json!({ "name": "长指令", "cron": "* * * * *", "prompt": "x".repeat(4001) }),
    )
    .await;
    assert_eq!(long_prompt.status, StatusCode::BAD_REQUEST);

    let missing_agent = post(
        &app,
        "/api/agents/9999/routines",
        json!({ "name": "无主任务", "cron": "* * * * *", "prompt": "x" }),
    )
    .await;
    assert_eq!(missing_agent.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn routine_update_and_delete_are_scoped_to_agent() {
    let app = setup().await;
    let first = create_agent(&app, "成员甲").await;
    let second = create_agent(&app, "成员乙").await;
    let first_id = first["id"].as_i64().unwrap();
    let second_id = second["id"].as_i64().unwrap();
    let first_routine = create_routine(&app, first_id, "甲的例行", "* * * * *").await;
    let second_routine = create_routine(&app, second_id, "乙的例行", "* * * * *").await;
    let first_routine_id = first_routine["id"].as_i64().unwrap();
    let second_routine_id = second_routine["id"].as_i64().unwrap();
    let original_next = first_routine["nextRunAt"].as_i64().unwrap();

    let cross = patch(
        &app,
        &format!("/api/agents/{first_id}/routines/{second_routine_id}"),
        json!({ "name": "越权改名" }),
    )
    .await;
    assert_eq!(cross.status, StatusCode::NOT_FOUND);

    let renamed = patch(
        &app,
        &format!("/api/agents/{first_id}/routines/{first_routine_id}"),
        json!({ "name": "改名后的例行" }),
    )
    .await;
    assert_eq!(renamed.status, StatusCode::OK);
    assert_eq!(renamed.body["name"], "改名后的例行");
    assert_eq!(renamed.body["nextRunAt"].as_i64(), Some(original_next));

    let cron_changed = patch(
        &app,
        &format!("/api/agents/{first_id}/routines/{first_routine_id}"),
        json!({ "cron": "0 9 * * *" }),
    )
    .await;
    assert_eq!(cron_changed.status, StatusCode::OK);
    assert_eq!(cron_changed.body["cron"], "0 9 * * *");
    let cron_next = cron_changed.body["nextRunAt"].as_i64().unwrap();
    assert!(cron_next > moon_server::domain::now_ms());

    let disabled = patch(
        &app,
        &format!("/api/agents/{first_id}/routines/{first_routine_id}"),
        json!({ "enabled": false }),
    )
    .await;
    assert_eq!(disabled.status, StatusCode::OK);
    assert_eq!(disabled.body["enabled"], false);
    assert_eq!(
        disabled.body["nextRunAt"].as_i64(),
        Some(cron_next),
        "停用不应改写到期时间"
    );

    // 模拟停用期间时间流逝：把到期时间改到过去；恢复启用必须从 now 重算，
    // 而不是保留旧值（删除重算分支会让下面的 now 断言失败）。
    let past = moon_server::domain::now_ms() - 60_000;
    sqlx::query("UPDATE agent_routines SET next_run_at = ? WHERE id = ?")
        .bind(past)
        .bind(first_routine_id)
        .execute(app.state.db.pool())
        .await
        .unwrap();
    let enabled = patch(
        &app,
        &format!("/api/agents/{first_id}/routines/{first_routine_id}"),
        json!({ "enabled": true }),
    )
    .await;
    assert_eq!(enabled.status, StatusCode::OK);
    assert_eq!(enabled.body["enabled"], true);
    assert!(
        enabled.body["nextRunAt"].as_i64().unwrap() > moon_server::domain::now_ms() - 1_000,
        "恢复启用必须从当前时间重算下一次"
    );

    let delete_cross = delete(
        &app,
        &format!("/api/agents/{first_id}/routines/{second_routine_id}"),
    )
    .await;
    assert_eq!(delete_cross.status, StatusCode::NOT_FOUND);

    let deleted = delete(
        &app,
        &format!("/api/agents/{first_id}/routines/{first_routine_id}"),
    )
    .await;
    assert_eq!(deleted.status, StatusCode::NO_CONTENT);
    assert!(list_routines(&app, first_id).await.is_empty());
    assert_eq!(list_routines(&app, second_id).await.len(), 1);
}

#[tokio::test]
async fn tick_triggers_due_routine_once_and_advances_next_run() {
    let app = setup_with_adapter(Some(text_factory())).await;
    let agent = create_agent(&app, "准时成员").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let routine = create_routine(&app, agent_id, "每分钟巡检", "* * * * *").await;
    let routine_id = routine["id"].as_i64().unwrap();
    let room_id = routine["roomId"].as_i64().unwrap();
    let target = routine["nextRunAt"].as_i64().unwrap();

    let report = app.state.routine_scheduler.tick(target).await.unwrap();
    assert_eq!(report.triggered, vec![routine_id]);

    let messages = room_messages(&app, room_id).await;
    let user_messages: Vec<_> = messages
        .iter()
        .filter(|message| message["senderType"] == "user")
        .collect();
    assert_eq!(user_messages.len(), 1, "应只写入一条例行消息");
    let content = user_messages[0]["content"].as_str().unwrap();
    assert!(content.contains("【例行任务：每分钟巡检】"));
    assert!(content.contains("每分钟巡检 的执行指令"));

    // 运行由既有直聊链路触发；等待终态避免测试结束时仍有后台运行。
    crate::common::wait_for_runs(&app, room_id, 1).await;

    let again = app.state.routine_scheduler.tick(target).await.unwrap();
    assert!(again.triggered.is_empty(), "重复 tick 不得重复触发");
    let user_after: Vec<_> = room_messages(&app, room_id)
        .await
        .into_iter()
        .filter(|message| message["senderType"] == "user")
        .collect();
    assert_eq!(user_after.len(), 1, "重复 tick 不得重复写入例行消息");

    let stored = list_routines(&app, agent_id).await.remove(0);
    assert_eq!(stored["lastStatus"], "triggered");
    assert_eq!(stored["lastTriggeredAt"].as_i64(), Some(target));
    assert!(stored["nextRunAt"].as_i64().unwrap() > target);
}

#[tokio::test]
async fn paused_agent_skips_and_resumes_on_next_tick() {
    let app = setup_with_adapter(Some(text_factory())).await;
    let agent = create_agent(&app, "暂停成员").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let routine = create_routine(&app, agent_id, "暂停巡检", "* * * * *").await;
    let routine_id = routine["id"].as_i64().unwrap();
    let room_id = routine["roomId"].as_i64().unwrap();
    let target = routine["nextRunAt"].as_i64().unwrap();

    let paused = patch(
        &app,
        &format!("/api/agents/{agent_id}"),
        json!({ "status": "paused" }),
    )
    .await;
    assert_eq!(paused.status, StatusCode::OK);

    let report = app.state.routine_scheduler.tick(target).await.unwrap();
    assert_eq!(report.skipped, vec![routine_id]);
    assert!(room_messages(&app, room_id).await.is_empty());
    let stored = list_routines(&app, agent_id).await.remove(0);
    assert_eq!(stored["lastStatus"], "skipped_paused");
    assert!(stored["nextRunAt"].as_i64().unwrap() > target);

    let resumed = patch(
        &app,
        &format!("/api/agents/{agent_id}"),
        json!({ "status": "active" }),
    )
    .await;
    assert_eq!(resumed.status, StatusCode::OK);
    let next_target = stored["nextRunAt"].as_i64().unwrap();
    let report = app.state.routine_scheduler.tick(next_target).await.unwrap();
    assert_eq!(report.triggered, vec![routine_id]);
    let messages = room_messages(&app, room_id).await;
    assert_eq!(
        messages
            .iter()
            .filter(|message| message["senderType"] == "user")
            .count(),
        1
    );
}

#[tokio::test]
async fn busy_direct_chat_skips_without_writing_routine_message() {
    let app = setup_with_adapter(Some(hang_factory())).await;
    let agent = create_agent(&app, "忙碌成员").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let routine = create_routine(&app, agent_id, "忙时巡检", "* * * * *").await;
    let routine_id = routine["id"].as_i64().unwrap();
    let room_id = routine["roomId"].as_i64().unwrap();
    let target = routine["nextRunAt"].as_i64().unwrap();

    // 先占住直聊队列：请求立即入队，hang adapter 让运行保持 running。
    let occupied = post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "先占住运行" }),
    )
    .await;
    assert_eq!(occupied.status, StatusCode::ACCEPTED, "{:?}", occupied.body);
    // 入队是异步的：等队列真正进入 busy，再验证例行任务跳过。
    for _ in 0..100 {
        if app.state.chat.is_room_busy(room_id) {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert!(app.state.chat.is_room_busy(room_id), "占位运行应让直聊进入忙状态");

    let report = app.state.routine_scheduler.tick(target).await.unwrap();
    assert_eq!(report.skipped, vec![routine_id]);
    let messages = room_messages(&app, room_id).await;
    assert_eq!(
        messages
            .iter()
            .filter(|message| message["senderType"] == "user")
            .count(),
        1,
        "忙时不得写入例行消息"
    );
    let stored = list_routines(&app, agent_id).await.remove(0);
    assert_eq!(stored["lastStatus"], "skipped_busy");
    assert!(stored["nextRunAt"].as_i64().unwrap() > target);
}

#[tokio::test]
async fn invalid_cron_row_fails_safely_and_waits_a_day() {
    let app = setup().await;
    let agent = create_agent(&app, "坏数据成员").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let routine = create_routine(&app, agent_id, "坏表达式", "* * * * *").await;
    let routine_id = routine["id"].as_i64().unwrap();
    let target = routine["nextRunAt"].as_i64().unwrap();

    sqlx::query("UPDATE agent_routines SET cron = '61 * * * *' WHERE id = ?")
        .bind(routine_id)
        .execute(app.state.db.pool())
        .await
        .unwrap();

    let report = app.state.routine_scheduler.tick(target).await.unwrap();
    assert_eq!(report.failed, vec![routine_id]);
    let stored = list_routines(&app, agent_id).await.remove(0);
    assert_eq!(stored["lastStatus"], "failed");
    assert!(stored["lastError"]
        .as_str()
        .is_some_and(|message| message.contains("cron")));
    assert!(
        stored["nextRunAt"].as_i64().unwrap() >= target + 23 * 60 * 60 * 1000,
        "非法 cron 应退避一天，避免热循环"
    );
}

#[tokio::test]
async fn disabled_routine_is_not_scanned() {
    let app = setup().await;
    let agent = create_agent(&app, "停用成员").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let routine = create_routine(&app, agent_id, "停用巡检", "* * * * *").await;
    let routine_id = routine["id"].as_i64().unwrap();
    let room_id = routine["roomId"].as_i64().unwrap();
    let target = routine["nextRunAt"].as_i64().unwrap();

    let disabled = patch(
        &app,
        &format!("/api/agents/{agent_id}/routines/{routine_id}"),
        json!({ "enabled": false }),
    )
    .await;
    assert_eq!(disabled.status, StatusCode::OK);

    let report = app.state.routine_scheduler.tick(target).await.unwrap();
    assert!(report.triggered.is_empty());
    assert!(report.skipped.is_empty());
    assert!(room_messages(&app, room_id).await.is_empty());
    let stored = list_routines(&app, agent_id).await.remove(0);
    assert_eq!(stored["lastStatus"], Value::Null);
}

#[tokio::test]
async fn deleting_agent_cascades_routines() {
    let app = setup().await;
    let agent = create_agent(&app, "待删除成员").await;
    let agent_id = agent["id"].as_i64().unwrap();
    create_routine(&app, agent_id, "被清理的例行", "* * * * *").await;

    let deleted = delete(&app, &format!("/api/agents/{agent_id}")).await;
    assert_eq!(deleted.status, StatusCode::NO_CONTENT);

    let remaining: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM agent_routines WHERE agent_id = ?")
            .bind(agent_id)
            .fetch_one(app.state.db.pool())
            .await
            .unwrap();
    assert_eq!(remaining, 0, "删除智能体应级联清理例行任务");
}

/// 关闭连接级外键后改写引用，模拟 list_due 快照与引用消失之间的竞态。
async fn detach_routine_reference(app: &TestApp, routine_id: i64, column: &str, value: i64) {
    let mut conn = app.state.db.pool().acquire().await.unwrap();
    sqlx::query("PRAGMA foreign_keys = OFF")
        .execute(&mut *conn)
        .await
        .unwrap();
    sqlx::query(&format!("UPDATE agent_routines SET {column} = ? WHERE id = ?"))
        .bind(value)
        .bind(routine_id)
        .execute(&mut *conn)
        .await
        .unwrap();
    sqlx::query("PRAGMA foreign_keys = ON")
        .execute(&mut *conn)
        .await
        .unwrap();
}

#[tokio::test]
async fn delivery_failure_keeps_routine_and_advances_next_run() {
    let app = setup().await;
    let agent = create_agent(&app, "投递失败成员").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let routine = create_routine(&app, agent_id, "失败保留", "* * * * *").await;
    let routine_id = routine["id"].as_i64().unwrap();
    let target = routine["nextRunAt"].as_i64().unwrap();

    // 指向不存在的直聊，handle_user_message 会以 404 拒绝，投递失败。
    detach_routine_reference(&app, routine_id, "room_id", 9999).await;

    let report = app.state.routine_scheduler.tick(target).await.unwrap();
    assert_eq!(report.failed, vec![routine_id]);
    let stored = list_routines(&app, agent_id).await.remove(0);
    assert_eq!(stored["lastStatus"], "failed");
    assert!(stored["lastError"]
        .as_str()
        .is_some_and(|message| !message.is_empty()));
    assert!(
        stored["nextRunAt"].as_i64().unwrap() > target,
        "投递失败也必须推进到下一次，避免热循环"
    );
    assert_eq!(
        list_routines(&app, agent_id).await.len(),
        1,
        "投递失败不得删除任务"
    );
}

#[tokio::test]
async fn missing_agent_is_skipped_paused() {
    let app = setup().await;
    let agent = create_agent(&app, "消失成员").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let routine = create_routine(&app, agent_id, "消失成员巡检", "* * * * *").await;
    let routine_id = routine["id"].as_i64().unwrap();
    let target = routine["nextRunAt"].as_i64().unwrap();

    // 正常路径由外键级联删除；这里模拟快照之后引用消失，验证跳过语义。
    detach_routine_reference(&app, routine_id, "agent_id", 9999).await;

    let report = app.state.routine_scheduler.tick(target).await.unwrap();
    assert_eq!(report.skipped, vec![routine_id]);
    assert!(report.failed.is_empty());
    let status: Option<String> =
        sqlx::query_scalar("SELECT last_status FROM agent_routines WHERE id = ?")
            .bind(routine_id)
            .fetch_one(app.state.db.pool())
            .await
            .unwrap();
    assert_eq!(status.as_deref(), Some("skipped_paused"));
}

#[tokio::test]
async fn claim_rejects_routine_disabled_after_snapshot() {
    let app = setup().await;
    let agent = create_agent(&app, "停用竞态成员").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let routine = create_routine(&app, agent_id, "停用竞态", "* * * * *").await;
    let routine_id = routine["id"].as_i64().unwrap();
    let old_next = routine["nextRunAt"].as_i64().unwrap();

    let disabled = patch(
        &app,
        &format!("/api/agents/{agent_id}/routines/{routine_id}"),
        json!({ "enabled": false }),
    )
    .await;
    assert_eq!(disabled.status, StatusCode::OK);

    // 模拟 list_due 取到快照后用户停用：claim 必须拒绝并保持 next_run_at 不变。
    let store = moon_server::store::RoutineStore::new(app.state.db.clone());
    assert!(
        !store
            .claim(routine_id, old_next, old_next + 60_000)
            .await
            .unwrap(),
        "停用后的任务不能被到期扫描占用"
    );
    let stored = store.get_by_id(routine_id).await.unwrap().expect("任务仍存在");
    assert_eq!(stored.next_run_at, old_next);
}
