//! 话题/线程：数据隔离、独立会话、清理隐藏与根消息软删。


use std::sync::{Arc, Mutex};

use axum::http::StatusCode;
use crate::common::{
    create_agent, create_room, delete, enable_reuse, get, patch, post, post_empty,
    setup_with_adapter, wait_for_runs,
};
use moon_server::adapters::{AdapterFactory, EventStream, HarnessAdapter};
use moon_server::domain::agent::{Agent, HarnessKind};
use moon_server::domain::message::MessageSenderType;
use moon_server::domain::run_event::{RunEvent, RunInput};
use moon_server::error::AppError;
use moon_server::domain::task::TaskStatus;
use moon_server::store::messages::AppendMessageInput;
use moon_server::store::{MessageStore, TaskStore};
use serde_json::{json, Value};

struct RecordingAdapter {
    inputs: Arc<Mutex<Vec<RunInput>>>,
}

impl HarnessAdapter for RecordingAdapter {
    fn kind(&self) -> HarnessKind {
        HarnessKind::Fake
    }

    fn run(&self, input: RunInput) -> EventStream {
        self.inputs.lock().unwrap().push(input);
        Box::pin(tokio_stream::iter(
            vec![
                Ok::<_, moon_server::error::AppError>(RunEvent::TextDelta(
                    "线程回复".to_string(),
                )),
                Ok(RunEvent::Final("线程回复".to_string())),
            ]
            .into_iter(),
        ))
    }
}

fn recording_factory() -> (AdapterFactory, Arc<Mutex<Vec<RunInput>>>) {
    let inputs = Arc::new(Mutex::new(Vec::new()));
    let captured = inputs.clone();
    let factory: AdapterFactory = Arc::new(move |_agent: &Agent| {
        Ok(Arc::new(RecordingAdapter {
            inputs: captured.clone(),
        }))
    });
    (factory, inputs)
}

/// 只输出固定终态文本；用于 NO_REPLY 静默路径。
struct FixedReplyAdapter {
    text: &'static str,
}

impl HarnessAdapter for FixedReplyAdapter {
    fn kind(&self) -> HarnessKind {
        HarnessKind::Fake
    }

    fn run(&self, _input: RunInput) -> EventStream {
        Box::pin(tokio_stream::iter(vec![Ok::<_, AppError>(
            RunEvent::Final(self.text.to_string()),
        )]))
    }
}

fn fixed_reply_factory(text: &'static str) -> AdapterFactory {
    Arc::new(move |_agent: &Agent| Ok(Arc::new(FixedReplyAdapter { text })))
}

/// 直接产出错误事件；用于线程运行失败提示路径。
struct FailingAdapter;

impl HarnessAdapter for FailingAdapter {
    fn kind(&self) -> HarnessKind {
        HarnessKind::Fake
    }

    fn run(&self, _input: RunInput) -> EventStream {
        Box::pin(tokio_stream::iter(vec![Err(AppError::internal(
            "模拟运行失败",
        ))]))
    }
}

fn failing_factory() -> AdapterFactory {
    Arc::new(|_agent: &Agent| Ok(Arc::new(FailingAdapter)))
}

async fn create_root(app: &crate::common::TestApp, room_id: i64, content: &str) -> i64 {
    // 直接落库，避免无 @ 提示系统消息污染计数；线程本身通过 API 验证。
    MessageStore::new(app.state.db.clone())
        .append(AppendMessageInput::final_message(
            room_id,
            MessageSenderType::User,
            None,
            content,
        ))
        .await
        .unwrap()
        .id
}

async fn wait_thread_agent_reply(
    app: &crate::common::TestApp,
    room_id: i64,
    root_id: i64,
) -> Vec<Value> {
    for _ in 0..250 {
        let response = get(
            app,
            &format!("/api/rooms/{room_id}/messages/{root_id}/thread"),
        )
        .await;
        assert_eq!(response.status, StatusCode::OK, "{:?}", response.body);
        let replies = response.body["replies"].as_array().unwrap().clone();
        if replies.iter().any(|message| {
            message["senderType"] == "agent"
                && (message["status"] == "final" || message["status"] == "failed")
        }) {
            return replies;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    panic!("等待线程智能体回复超时");
}

/// 轮询线程回复数量，直到达到期望且没有 streaming 消息。
async fn wait_thread_replies(
    app: &crate::common::TestApp,
    room_id: i64,
    root_id: i64,
    expected: usize,
) -> Vec<Value> {
    for _ in 0..250 {
        let response = get(
            app,
            &format!("/api/rooms/{room_id}/messages/{root_id}/thread"),
        )
        .await;
        assert_eq!(response.status, StatusCode::OK, "{:?}", response.body);
        let replies = response.body["replies"].as_array().unwrap().clone();
        if replies.len() >= expected
            && replies.iter().all(|message| message["status"] != "streaming")
        {
            return replies;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    panic!("等待线程回复超时");
}


/// 轮询队列空闲：运行记录先落非 running，队列 pending 随后收尾；
/// 清理预览按队列忙碌返回 409，测试必须等到真正空闲再预览。
async fn wait_queue_idle(app: &crate::common::TestApp, room_id: i64) {
    for _ in 0..250 {
        let response = get(app, &format!("/api/rooms/{room_id}/queue")).await;
        assert_eq!(response.status, StatusCode::OK, "{:?}", response.body);
        if response.body["busy"] == false {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    panic!("等待队列空闲超时");
}

async fn wait_thread_watermark(
    app: &crate::common::TestApp,
    room_id: i64,
    agent_id: i64,
    root_id: i64,
    after: i64,
) -> i64 {
    for _ in 0..250 {
        let watermark: i64 = sqlx::query_scalar(
            "SELECT last_context_message_id FROM agent_sessions
              WHERE room_id = ? AND agent_id = ? AND thread_root_id = ? AND status = 'active'",
        )
        .bind(room_id)
        .bind(agent_id)
        .bind(root_id)
        .fetch_one(app.state.db.pool())
        .await
        .unwrap();
        if watermark > after {
            return watermark;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    panic!("等待线程会话水位推进超时");
}

#[tokio::test]
async fn mainline_and_thread_messages_stay_isolated_in_lists_and_prompts() {
    let (factory, inputs) = recording_factory();
    let app = setup_with_adapter(Some(factory)).await;
    let agent = create_agent(&app, "研究员").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let room = create_room(&app, "线程房", &[agent_id]).await;
    let room_id = room["id"].as_i64().unwrap();
    let root_id = create_root(&app, room_id, "话题根内容").await;
    create_root(&app, room_id, "主线秘密").await;

    let response = post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "@研究员 线程秘密", "threadRootId": root_id }),
    )
    .await;
    assert_eq!(response.status, StatusCode::ACCEPTED, "{:?}", response.body);
    assert_eq!(response.body["userMessage"]["threadRootId"], root_id);
    let replies = wait_thread_agent_reply(&app, room_id, root_id).await;
    assert_eq!(replies.len(), 2, "线程内应有用户回复与智能体回复");
    assert_eq!(replies[0]["threadRootId"], root_id);
    assert_eq!(replies[1]["threadRootId"], root_id);

    let mainline = get(&app, &format!("/api/rooms/{room_id}/messages")).await;
    let mainline = mainline.body.as_array().unwrap();
    assert_eq!(mainline.len(), 2, "主线只保留根与主线消息：{mainline:?}");
    assert_eq!(mainline[0]["threadReplyCount"], 2);
    assert!(
        mainline.iter().all(|message| message["threadRootId"].is_null()),
        "线程回复不得出现在主线：{mainline:?}"
    );

    let response = post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "@研究员 主线后续" }),
    )
    .await;
    assert_eq!(response.status, StatusCode::ACCEPTED, "{:?}", response.body);
    wait_for_runs(&app, room_id, 2).await;

    let captured = inputs.lock().unwrap();
    let thread_prompt = captured
        .iter()
        .find(|input| input.prompt.contains("线程秘密"))
        .expect("线程运行 prompt");
    assert!(thread_prompt.prompt.contains("话题根内容"));
    assert!(thread_prompt.prompt.contains("话题最近对话"));
    assert!(!thread_prompt.prompt.contains("主线秘密"));
    assert!(!thread_prompt.prompt.contains("主线后续"));

    let mainline_prompt = captured
        .iter()
        .find(|input| input.prompt.contains("主线后续"))
        .expect("主线运行 prompt");
    assert!(mainline_prompt.prompt.contains("主线秘密"));
    assert!(!mainline_prompt.prompt.contains("线程秘密"));
    assert!(!mainline_prompt.prompt.contains("话题最近对话"));
}

#[tokio::test]
async fn thread_without_mention_does_not_run_or_write_mainline_notice() {
    let (factory, inputs) = recording_factory();
    let app = setup_with_adapter(Some(factory)).await;
    let agent = create_agent(&app, "研究员").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let room = create_room(&app, "线程静默房", &[agent_id]).await;
    let room_id = room["id"].as_i64().unwrap();
    let root_id = create_root(&app, room_id, "根").await;

    let response = post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "没有点名", "threadRootId": root_id }),
    )
    .await;
    assert_eq!(response.status, StatusCode::ACCEPTED, "{:?}", response.body);
    let runs = get(&app, &format!("/api/rooms/{room_id}/runs")).await;
    assert!(runs.body.as_array().unwrap().is_empty());
    assert!(inputs.lock().unwrap().is_empty());

    let mainline = get(&app, &format!("/api/rooms/{room_id}/messages")).await;
    let mainline = mainline.body.as_array().unwrap();
    assert!(
        mainline.iter().all(|message| message["senderType"] != "system"),
        "线程无 @ 不应写主线提示：{mainline:?}"
    );
    let thread = get(
        &app,
        &format!("/api/rooms/{room_id}/messages/{root_id}/thread"),
    )
    .await;
    assert_eq!(thread.body["replies"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn thread_replies_use_independent_sessions() {
    let (factory, _inputs) = recording_factory();
    let app = setup_with_adapter(Some(factory)).await;
    let agent = create_agent(&app, "研究员").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let room = create_room(&app, "线程会话房", &[agent_id]).await;
    let room_id = room["id"].as_i64().unwrap();
    enable_reuse(&app, room_id, agent_id).await;

    let root_a = create_root(&app, room_id, "根 A").await;
    post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "@研究员 线程 A", "threadRootId": root_a }),
    )
    .await;
    wait_thread_agent_reply(&app, room_id, root_a).await;

    post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "@研究员 主线" }),
    )
    .await;
    wait_for_runs(&app, room_id, 2).await;

    let root_b = create_root(&app, room_id, "根 B").await;
    post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "@研究员 线程 B", "threadRootId": root_b }),
    )
    .await;
    wait_thread_agent_reply(&app, room_id, root_b).await;
    wait_for_runs(&app, room_id, 3).await;

    let sessions = get(&app, &format!("/api/rooms/{room_id}/sessions")).await;
    let sessions = sessions.body["sessions"].as_array().unwrap();
    let keys: Vec<Option<i64>> = sessions
        .iter()
        .filter(|session| session["agentId"] == agent_id)
        .map(|session| session["threadRootId"].as_i64())
        .collect();
    assert!(keys.contains(&None), "应有主线会话：{keys:?}");
    assert!(keys.contains(&Some(root_a)), "应有线程 A 会话：{keys:?}");
    assert!(keys.contains(&Some(root_b)), "应有线程 B 会话：{keys:?}");

    // 同一线程的第二次运行必须复用同一 active 会话，目录按 thread-{root} 隔离；
    // 复用失效时第二次插入会撞唯一索引并让运行失败。
    let before: i64 = sqlx::query_scalar(
        "SELECT last_context_message_id FROM agent_sessions
          WHERE room_id = ? AND agent_id = ? AND thread_root_id = ? AND status = 'active'",
    )
    .bind(room_id)
    .bind(agent_id)
    .bind(root_a)
    .fetch_one(app.state.db.pool())
    .await
    .unwrap();
    let response = post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "@研究员 线程 A 继续", "threadRootId": root_a }),
    )
    .await;
    assert_eq!(response.status, StatusCode::ACCEPTED, "{:?}", response.body);
    let runs = wait_for_runs(&app, room_id, 4).await;
    assert!(
        runs.iter().all(|run| run["status"] == "succeeded"),
        "线程二次运行应成功：{runs:?}"
    );

    // 运行状态先于水位提交对外可见，轮询数据库等待该线程水位推进。
    let watermark = wait_thread_watermark(&app, room_id, agent_id, root_a, before).await;
    let rows: Vec<(i64, String, i64)> = sqlx::query_as(
        "SELECT id, storage_dir, last_context_message_id FROM agent_sessions
          WHERE room_id = ? AND agent_id = ? AND thread_root_id = ? AND status = 'active'",
    )
    .bind(room_id)
    .bind(agent_id)
    .bind(root_a)
    .fetch_all(app.state.db.pool())
    .await
    .unwrap();
    assert_eq!(rows.len(), 1, "同一线程只能有一个 active 会话：{rows:?}");
    assert!(
        rows[0].1.contains(&format!("/thread-{root_a}/")),
        "线程会话目录必须独立：{}",
        rows[0].1
    );
    assert_eq!(rows[0].2, watermark);
    assert!(
        watermark > before,
        "同一线程的第二次运行应沿用并推进该会话水位：before={before} after={watermark}"
    );
}

#[tokio::test]
async fn cleanup_hides_threads_and_soft_delete_keeps_replies() {
    let (factory, _inputs) = recording_factory();
    let app = setup_with_adapter(Some(factory)).await;
    let agent = create_agent(&app, "研究员").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let room = create_room(&app, "清理房", &[agent_id]).await;
    let room_id = room["id"].as_i64().unwrap();
    let root_id = create_root(&app, room_id, "话题根").await;
    create_root(&app, room_id, "待删除").await;
    post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "@研究员 线程内容", "threadRootId": root_id }),
    )
    .await;
    wait_thread_agent_reply(&app, room_id, root_id).await;
    wait_for_runs(&app, room_id, 1).await;
    wait_queue_idle(&app, room_id).await;

    let preview = get(
        &app,
        &format!("/api/rooms/{room_id}/messages/cleanup/preview?keepRecent=0"),
    )
    .await;
    assert_eq!(preview.status, StatusCode::OK, "{:?}", preview.body);
    assert_eq!(preview.body["eligible"], 1);
    assert_eq!(preview.body["deleting"], 1);
    assert_eq!(preview.body["keeping"], 0);
    assert_eq!(preview.body["hidden"], 3, "根 + 线程用户 + 智能体回复");

    let cleanup = post(
        &app,
        &format!("/api/rooms/{room_id}/messages/cleanup"),
        json!({ "keepRecent": 0 }),
    )
    .await;
    assert_eq!(cleanup.status, StatusCode::OK, "{:?}", cleanup.body);
    assert_eq!(cleanup.body["deleted"], 1);
    assert_eq!(cleanup.body["hidden"], 3);

    let thread = get(
        &app,
        &format!("/api/rooms/{room_id}/messages/{root_id}/thread"),
    )
    .await;
    assert_eq!(thread.status, StatusCode::OK);
    assert_eq!(thread.body["root"]["content"], "话题根");
    assert_eq!(thread.body["replies"].as_array().unwrap().len(), 2);

    let mainline = get(&app, &format!("/api/rooms/{room_id}/messages")).await;
    assert!(mainline.body.as_array().unwrap().is_empty());

    let deleted = delete(
        &app,
        &format!("/api/rooms/{room_id}/messages/{root_id}"),
    )
    .await;
    assert_eq!(deleted.status, StatusCode::OK, "{:?}", deleted.body);
    assert!(deleted.body["deletedAt"].is_number());
    let thread = get(
        &app,
        &format!("/api/rooms/{room_id}/messages/{root_id}/thread"),
    )
    .await;
    assert_eq!(thread.body["root"]["content"], "");
    assert_eq!(thread.body["replies"].as_array().unwrap().len(), 2);

    let rejected = post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "@研究员 不能再发", "threadRootId": root_id }),
    )
    .await;
    assert_eq!(rejected.status, StatusCode::BAD_REQUEST, "{:?}", rejected.body);

    // 恢复取审计原文回填，回复关系保持不变。
    let restored = post_empty(
        &app,
        &format!("/api/rooms/{room_id}/messages/{root_id}/restore"),
    )
    .await;
    assert_eq!(restored.status, StatusCode::OK, "{:?}", restored.body);
    assert_eq!(restored.body["content"], "话题根");
    assert!(restored.body["deletedAt"].is_null());
    let thread = get(
        &app,
        &format!("/api/rooms/{room_id}/messages/{root_id}/thread"),
    )
    .await;
    assert_eq!(thread.body["root"]["content"], "话题根");
    assert_eq!(thread.body["replies"].as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn soft_delete_requires_user_author_and_restore_recovers_audited_content() {
    let app = setup_with_adapter(None).await;
    let agent = create_agent(&app, "研究员").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let room = create_room(&app, "删除审计房", &[agent_id]).await;
    let room_id = room["id"].as_i64().unwrap();

    let agent_message = MessageStore::new(app.state.db.clone())
        .append(AppendMessageInput::final_message(
            room_id,
            MessageSenderType::Agent,
            Some(agent_id),
            "智能体回复",
        ))
        .await
        .unwrap();

    let rejected_delete = delete(
        &app,
        &format!("/api/rooms/{room_id}/messages/{}", agent_message.id),
    )
    .await;
    assert_eq!(
        rejected_delete.status,
        StatusCode::CONFLICT,
        "{:?}",
        rejected_delete.body
    );

    let user_message = create_root(&app, room_id, "待删除原文").await;
    let deleted = delete(
        &app,
        &format!("/api/rooms/{room_id}/messages/{user_message}"),
    )
    .await;
    assert_eq!(deleted.status, StatusCode::OK, "{:?}", deleted.body);
    assert_eq!(deleted.body["content"], "");
    assert!(deleted.body["deletedAt"].is_number());

    let audit: Vec<(i64, String)> =
        sqlx::query_as("SELECT room_id, content FROM message_deletions WHERE message_id = ?")
            .bind(user_message)
            .fetch_all(app.state.db.pool())
            .await
            .unwrap();
    assert_eq!(
        audit,
        vec![(room_id, "待删除原文".to_string())],
        "软删必须在审计表保留原文"
    );

    // 重复删除幂等：返回当前 tombstone，不追加审计。
    let again = delete(
        &app,
        &format!("/api/rooms/{room_id}/messages/{user_message}"),
    )
    .await;
    assert_eq!(again.status, StatusCode::OK, "{:?}", again.body);
    let audit_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM message_deletions WHERE message_id = ?")
            .bind(user_message)
            .fetch_one(app.state.db.pool())
            .await
            .unwrap();
    assert_eq!(audit_count, 1, "重复删除不得重复留档");

    let rejected_restore = post_empty(
        &app,
        &format!("/api/rooms/{room_id}/messages/{}/restore", agent_message.id),
    )
    .await;
    assert_eq!(
        rejected_restore.status,
        StatusCode::CONFLICT,
        "{:?}",
        rejected_restore.body
    );

    let restored = post_empty(
        &app,
        &format!("/api/rooms/{room_id}/messages/{user_message}/restore"),
    )
    .await;
    assert_eq!(restored.status, StatusCode::OK, "{:?}", restored.body);
    assert_eq!(restored.body["content"], "待删除原文");
    assert!(restored.body["deletedAt"].is_null());

    // 未删除时恢复幂等返回当前行。
    let idempotent = post_empty(
        &app,
        &format!("/api/rooms/{room_id}/messages/{user_message}/restore"),
    )
    .await;
    assert_eq!(idempotent.status, StatusCode::OK, "{:?}", idempotent.body);
    assert_eq!(idempotent.body["content"], "待删除原文");

    // v51 之前遗留的无审计 tombstone 不可恢复，避免假成功。
    let legacy = create_root(&app, room_id, "旧库删除").await;
    sqlx::query("UPDATE messages SET content = '', deleted_at = 1 WHERE id = ?")
        .bind(legacy)
        .execute(app.state.db.pool())
        .await
        .unwrap();
    let legacy_restore = post_empty(
        &app,
        &format!("/api/rooms/{room_id}/messages/{legacy}/restore"),
    )
    .await;
    assert_eq!(
        legacy_restore.status,
        StatusCode::CONFLICT,
        "{:?}",
        legacy_restore.body
    );
}

#[tokio::test]
async fn thread_silent_run_notice_stays_in_thread() {
    let app = setup_with_adapter(Some(fixed_reply_factory("NO_REPLY"))).await;
    let agent = create_agent(&app, "研究员").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let room = create_room(&app, "线程静默提示房", &[agent_id]).await;
    let room_id = room["id"].as_i64().unwrap();
    let root_id = create_root(&app, room_id, "静默话题根").await;

    let response = post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "@研究员 只静默", "threadRootId": root_id }),
    )
    .await;
    assert_eq!(response.status, StatusCode::ACCEPTED, "{:?}", response.body);
    wait_for_runs(&app, room_id, 1).await;

    // 用户消息 + 线程内「本轮无人接话」提示；提示必须带线程键。
    let replies = wait_thread_replies(&app, room_id, root_id, 2).await;
    let notice = replies
        .iter()
        .find(|message| message["content"] == "本轮无人接话")
        .expect("线程内应有无人接话提示");
    assert_eq!(notice["threadRootId"], root_id);

    let mainline = get(&app, &format!("/api/rooms/{room_id}/messages")).await;
    let mainline = mainline.body.as_array().unwrap();
    assert_eq!(mainline.len(), 1, "主线只保留话题根：{mainline:?}");
    assert!(
        mainline.iter().all(|message| message["senderType"] != "system"),
        "静默提示不得写入主线：{mainline:?}"
    );
}

#[tokio::test]
async fn thread_failed_run_notice_stays_in_thread() {
    let app = setup_with_adapter(Some(failing_factory())).await;
    let agent = create_agent(&app, "研究员").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let room = create_room(&app, "线程失败提示房", &[agent_id]).await;
    let room_id = room["id"].as_i64().unwrap();
    let root_id = create_root(&app, room_id, "失败话题根").await;

    let response = post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "@研究员 触发失败", "threadRootId": root_id }),
    )
    .await;
    assert_eq!(response.status, StatusCode::ACCEPTED, "{:?}", response.body);
    wait_for_runs(&app, room_id, 1).await;

    // 用户消息 + 失败的智能体气泡 + 线程内失败提示。
    let replies = wait_thread_replies(&app, room_id, root_id, 3).await;
    let notice = replies
        .iter()
        .find(|message| {
            message["senderType"] == "system"
                && message["content"]
                    .as_str()
                    .is_some_and(|text| text.contains("运行失败"))
        })
        .expect("线程内应有运行失败提示");
    assert_eq!(notice["threadRootId"], root_id);
    assert!(
        replies
            .iter()
            .any(|message| message["status"] == "failed"),
        "失败的智能体消息应留在话题内：{replies:?}"
    );

    let mainline = get(&app, &format!("/api/rooms/{room_id}/messages")).await;
    let mainline = mainline.body.as_array().unwrap();
    assert_eq!(mainline.len(), 1, "主线只保留话题根：{mainline:?}");
    assert!(
        mainline.iter().all(|message| message["senderType"] != "system"),
        "失败提示不得写入主线：{mainline:?}"
    );
}

async fn create_thread_root(app: &crate::common::TestApp, room_id: i64, content: &str) -> i64 {
    let response = post(
        app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": content }),
    )
    .await;
    assert_eq!(response.status, StatusCode::ACCEPTED, "{:?}", response.body);
    response.body["userMessage"]["id"].as_i64().unwrap()
}

async fn create_task_for(
    app: &crate::common::TestApp,
    room_id: i64,
    agent_id: i64,
    title: &str,
) -> i64 {
    let response = post(
        app,
        &format!("/api/rooms/{room_id}/tasks"),
        json!({ "title": title, "assigneeAgentId": agent_id }),
    )
    .await;
    assert_eq!(response.status, StatusCode::CREATED, "{:?}", response.body);
    response.body["id"].as_i64().unwrap()
}

async fn bind_thread(app: &crate::common::TestApp, task_id: i64, thread_root_id: i64) {
    let response = post(
        app,
        &format!("/api/tasks/{task_id}/subscriptions"),
        json!({ "threadRootId": thread_root_id }),
    )
    .await;
    assert_eq!(response.status, StatusCode::OK, "{:?}", response.body);
    assert_eq!(response.body["taskId"], task_id);
    assert_eq!(response.body["threadRootId"], thread_root_id);
}

async fn set_task_status(app: &crate::common::TestApp, task_id: i64, status: &str) {
    let response = patch(
        app,
        &format!("/api/tasks/{task_id}/status"),
        json!({ "status": status }),
    )
    .await;
    assert_eq!(response.status, StatusCode::OK, "{:?}", response.body);
}

#[tokio::test]
async fn subscribed_thread_delivers_task_executor_run() {
    let (factory, inputs) = recording_factory();
    let app = setup_with_adapter(Some(factory)).await;
    let agent_json = create_agent(&app, "执行器").await;
    let agent_id = agent_json["id"].as_i64().unwrap();
    let room = create_room(&app, "订阅房间", &[agent_id]).await;
    let room_id = room["id"].as_i64().unwrap();
    let task_id = create_task_for(&app, room_id, agent_id, "订阅任务").await;
    set_task_status(&app, task_id, "in_progress").await;
    let root_id = create_thread_root(&app, room_id, "根消息").await;
    bind_thread(&app, task_id, root_id).await;

    let first = post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "补充要求：加回归测试", "threadRootId": root_id }),
    )
    .await;
    assert_eq!(first.status, StatusCode::ACCEPTED, "{:?}", first.body);

    let runs = wait_for_runs(&app, room_id, 1).await;
    assert_eq!(runs.len(), 1, "订阅消息应产生一条执行器运行");
    assert_eq!(runs[0]["taskId"], task_id);
    {
        let captured = inputs.lock().unwrap();
        assert_eq!(captured.len(), 1);
        let prompt = &captured[0].prompt;
        assert!(prompt.contains("【任务执行】"), "{prompt}");
        assert!(prompt.contains("订阅任务"), "{prompt}");
        assert!(prompt.contains("补充要求：加回归测试"), "{prompt}");
        assert!(captured[0].moon.is_some(), "执行器运行必须注入 Moon 环境");
        assert_eq!(captured[0].moon.as_ref().unwrap().task_id, Some(task_id));
    }
    let thread = get(
        &app,
        &format!("/api/rooms/{room_id}/messages/{root_id}/thread"),
    )
    .await;
    assert_eq!(thread.status, StatusCode::OK);
    let reply = thread
        .body["replies"]
        .as_array()
        .unwrap()
        .iter()
        .find(|message| message["senderType"] == "agent")
        .expect("执行器回复应落回话题");
    assert_eq!(reply["threadRootId"], root_id);

    let second = post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "再补一条", "threadRootId": root_id }),
    )
    .await;
    assert_eq!(second.status, StatusCode::ACCEPTED);
    let runs = wait_for_runs(&app, room_id, 2).await;
    assert_eq!(runs.len(), 2, "每条用户消息都应交付一次");

    MessageStore::new(app.state.db.clone())
        .append(AppendMessageInput::final_message(
            room_id,
            MessageSenderType::Agent,
            Some(agent_id),
            "智能体消息不触发交付".to_string(),
        ).with_thread_root(Some(root_id)))
        .await
        .unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    let runs = get(&app, &format!("/api/rooms/{room_id}/runs")).await;
    assert_eq!(
        runs.body.as_array().unwrap().len(),
        2,
        "智能体消息不应触发任务交付"
    );
}

#[tokio::test]
async fn done_task_reopens_but_cancelled_is_ignored() {
    let (factory, _inputs) = recording_factory();
    let app = setup_with_adapter(Some(factory)).await;
    let agent_json = create_agent(&app, "执行器").await;
    let agent_id = agent_json["id"].as_i64().unwrap();
    let room = create_room(&app, "重开房间", &[agent_id]).await;
    let room_id = room["id"].as_i64().unwrap();
    let done_id = create_task_for(&app, room_id, agent_id, "已完成任务").await;
    let cancelled_id = create_task_for(&app, room_id, agent_id, "已取消任务").await;
    let root_id = create_thread_root(&app, room_id, "根消息").await;

    set_task_status(&app, done_id, "in_progress").await;
    set_task_status(&app, done_id, "review").await;
    set_task_status(&app, done_id, "done").await;
    set_task_status(&app, cancelled_id, "cancelled").await;
    bind_thread(&app, done_id, root_id).await;
    bind_thread(&app, cancelled_id, root_id).await;

    let response = post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "这里还要改一处", "threadRootId": root_id }),
    )
    .await;
    assert_eq!(response.status, StatusCode::ACCEPTED);

    let runs = wait_for_runs(&app, room_id, 1).await;
    assert_eq!(runs.len(), 1, "只有已重开的任务会交付");

    let tasks = TaskStore::new(app.state.db.clone());
    let done = tasks.get_by_id(done_id).await.unwrap().unwrap();
    assert_eq!(done.status, TaskStatus::InProgress, "完成任务应被重开");
    let cancelled = tasks.get_by_id(cancelled_id).await.unwrap().unwrap();
    assert_eq!(cancelled.status, TaskStatus::Cancelled, "取消任务不重开");
    assert!(
        tasks
            .list_events(done_id)
            .await
            .unwrap()
            .iter()
            .any(|event| event.event_type == "reopened"),
        "重开必须留下 reopened 事件"
    );
}

#[tokio::test]
async fn done_source_task_with_revoked_source_is_not_reopened() {
    let (factory, _inputs) = recording_factory();
    let app = setup_with_adapter(Some(factory)).await;
    let agent_json = create_agent(&app, "执行器").await;
    let agent_id = agent_json["id"].as_i64().unwrap();
    let room = create_room(&app, "来源授权房间", &[agent_id]).await;
    let room_id = room["id"].as_i64().unwrap();
    let webhook_id = create_task_for(&app, room_id, agent_id, "Webhook 任务").await;
    let github_id = create_task_for(&app, room_id, agent_id, "GitHub 任务").await;
    sqlx::query("UPDATE tasks SET source_kind = 'webhook', source_ref = '999' WHERE id = ?")
        .bind(webhook_id)
        .execute(app.state.db.pool())
        .await
        .unwrap();
    sqlx::query("UPDATE tasks SET source_kind = 'github', source_ref = 'issue:1' WHERE id = ?")
        .bind(github_id)
        .execute(app.state.db.pool())
        .await
        .unwrap();
    let root_id = create_thread_root(&app, room_id, "根消息").await;
    for task_id in [webhook_id, github_id] {
        set_task_status(&app, task_id, "in_progress").await;
        set_task_status(&app, task_id, "review").await;
        set_task_status(&app, task_id, "done").await;
        bind_thread(&app, task_id, root_id).await;
    }

    let response = post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "来源失效后还能继续吗", "threadRootId": root_id }),
    )
    .await;
    assert_eq!(response.status, StatusCode::ACCEPTED);
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;

    let tasks = TaskStore::new(app.state.db.clone());
    for task_id in [webhook_id, github_id] {
        let task = tasks.get_by_id(task_id).await.unwrap().unwrap();
        assert_eq!(task.status, TaskStatus::Done, "来源授权失效不得重开任务");
    }
    let runs = get(&app, &format!("/api/rooms/{room_id}/runs")).await;
    assert!(
        runs.body.as_array().unwrap().is_empty(),
        "授权失效任务不得交付执行器"
    );
    let messages = get(&app, &format!("/api/rooms/{room_id}/messages")).await;
    let notices: Vec<&Value> = messages
        .body
        .as_array()
        .unwrap()
        .iter()
        .filter(|message| {
            message["content"]
                .as_str()
                .is_some_and(|text| text.contains("不会重开"))
        })
        .collect();
    assert_eq!(notices.len(), 2, "每个授权失效任务都应提示一次");
    assert!(notices
        .iter()
        .any(|message| message["taskId"] == webhook_id));
    assert!(notices
        .iter()
        .any(|message| message["taskId"] == github_id));
}

#[tokio::test]
async fn done_github_task_reopens_while_source_authorized() {
    let (factory, _inputs) = recording_factory();
    let app = setup_with_adapter(Some(factory)).await;
    let agent_json = create_agent(&app, "执行器").await;
    let agent_id = agent_json["id"].as_i64().unwrap();
    let room = create_room(&app, "来源有效房间", &[agent_id]).await;
    let room_id = room["id"].as_i64().unwrap();
    let source = post(
        &app,
        &format!("/api/rooms/{room_id}/sources"),
        json!({
            "name": "上游",
            "repo": "octo/moon",
            "token": "token",
            "pollSecs": 60,
            "mode": "observe",
            "allowlist": ["*"]
        }),
    )
    .await;
    assert_eq!(source.status, StatusCode::CREATED, "{:?}", source.body);
    let task_id = create_task_for(&app, room_id, agent_id, "来源有效任务").await;
    sqlx::query("UPDATE tasks SET source_kind = 'github', source_ref = 'issue:2' WHERE id = ?")
        .bind(task_id)
        .execute(app.state.db.pool())
        .await
        .unwrap();
    set_task_status(&app, task_id, "in_progress").await;
    set_task_status(&app, task_id, "review").await;
    set_task_status(&app, task_id, "done").await;
    let root_id = create_thread_root(&app, room_id, "根消息").await;
    bind_thread(&app, task_id, root_id).await;

    let response = post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "来源仍有效，继续处理", "threadRootId": root_id }),
    )
    .await;
    assert_eq!(response.status, StatusCode::ACCEPTED);

    let runs = wait_for_runs(&app, room_id, 1).await;
    assert_eq!(runs.len(), 1, "来源有效时任务应重开并交付");
    let task = TaskStore::new(app.state.db.clone())
        .get_by_id(task_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(task.status, TaskStatus::InProgress);
}

#[tokio::test]
async fn done_webhook_task_reopens_while_webhook_exists() {
    let (factory, _inputs) = recording_factory();
    let app = setup_with_adapter(Some(factory)).await;
    let agent_json = create_agent(&app, "执行器").await;
    let agent_id = agent_json["id"].as_i64().unwrap();
    let room = create_room(&app, "Webhook 授权房间", &[agent_id]).await;
    let room_id = room["id"].as_i64().unwrap();
    let webhook = post(
        &app,
        &format!("/api/rooms/{room_id}/webhooks"),
        json!({ "name": "CI" }),
    )
    .await;
    assert_eq!(webhook.status, StatusCode::CREATED, "{:?}", webhook.body);
    let webhook_id = webhook.body["webhook"]["id"].as_i64().unwrap();
    let task_id = create_task_for(&app, room_id, agent_id, "Webhook 来源任务").await;
    sqlx::query("UPDATE tasks SET source_kind = 'webhook', source_ref = ? WHERE id = ?")
        .bind(webhook_id.to_string())
        .bind(task_id)
        .execute(app.state.db.pool())
        .await
        .unwrap();
    set_task_status(&app, task_id, "in_progress").await;
    set_task_status(&app, task_id, "review").await;
    set_task_status(&app, task_id, "done").await;
    let root_id = create_thread_root(&app, room_id, "根消息").await;
    bind_thread(&app, task_id, root_id).await;

    let response = post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "webhook 仍有效，继续处理", "threadRootId": root_id }),
    )
    .await;
    assert_eq!(response.status, StatusCode::ACCEPTED);

    let runs = wait_for_runs(&app, room_id, 1).await;
    assert_eq!(runs.len(), 1, "webhook 仍存在时应重开并交付");
    let task = TaskStore::new(app.state.db.clone())
        .get_by_id(task_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(task.status, TaskStatus::InProgress);

    // webhook 被删除后再次完成任务，重开应被拒绝并提示。
    set_task_status(&app, task_id, "review").await;
    set_task_status(&app, task_id, "done").await;
    let removed = delete(&app, &format!("/api/webhooks/{webhook_id}")).await;
    assert_eq!(removed.status, StatusCode::NO_CONTENT);
    let response = post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "webhook 已删除还能继续吗", "threadRootId": root_id }),
    )
    .await;
    assert_eq!(response.status, StatusCode::ACCEPTED);
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    let task = TaskStore::new(app.state.db.clone())
        .get_by_id(task_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(task.status, TaskStatus::Done, "webhook 删除后不得重开");
    let messages = get(&app, &format!("/api/rooms/{room_id}/messages")).await;
    assert!(
        messages.body.as_array().unwrap().iter().any(|message| {
            message["taskId"] == task_id
                && message["content"]
                    .as_str()
                    .is_some_and(|text| text.contains("不会重开"))
        }),
        "webhook 删除后应提示不会重开"
    );
}
