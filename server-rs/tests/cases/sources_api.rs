//! 来源 API 与 GitHub 轮询测试：配置校验、令牌掩码、研判矩阵、自动建任务、
//! 评论回流与候选决策。

use std::sync::{Arc, Mutex};

use axum::http::StatusCode;
use moon_server::services::github_source::{
    parse_comment, parse_issue, GithubClient, GithubComment, GithubFetchError, GithubFuture,
    GithubIssue, GithubSourceConfig,
};
use serde_json::{json, Value};

use crate::common::{create_agent, create_room, delete, get, patch, post, post_empty, setup};

/// 可编排的假 GitHub：按夹具返回 issues/comments，可注入一次失败。
struct FakeGithub {
    issues: Mutex<Vec<Value>>,
    comments: Mutex<Vec<Value>>,
    error: Mutex<Option<GithubFetchError>>,
}

impl FakeGithub {
    fn new() -> Self {
        Self {
            issues: Mutex::new(Vec::new()),
            comments: Mutex::new(Vec::new()),
            error: Mutex::new(None),
        }
    }

    fn set_issues(&self, items: Vec<Value>) {
        *self.issues.lock().unwrap() = items;
    }

    fn set_comments(&self, items: Vec<Value>) {
        *self.comments.lock().unwrap() = items;
    }

    fn fail_next(&self, error: GithubFetchError) {
        *self.error.lock().unwrap() = Some(error);
    }
}

impl GithubClient for FakeGithub {
    fn list_issues<'a>(
        &'a self,
        _config: &'a GithubSourceConfig,
        _since_ms: Option<i64>,
    ) -> GithubFuture<'a, Vec<GithubIssue>> {
        Box::pin(async move {
            if let Some(error) = self.error.lock().unwrap().take() {
                return Err(error);
            }
            Ok(self
                .issues
                .lock()
                .unwrap()
                .iter()
                .filter_map(parse_issue)
                .collect())
        })
    }

    fn list_comments<'a>(
        &'a self,
        _config: &'a GithubSourceConfig,
        _since_ms: Option<i64>,
    ) -> GithubFuture<'a, Vec<GithubComment>> {
        Box::pin(async move {
            if let Some(error) = self.error.lock().unwrap().take() {
                return Err(error);
            }
            Ok(self
                .comments
                .lock()
                .unwrap()
                .iter()
                .filter_map(parse_comment)
                .collect())
        })
    }
}

fn issue(number: i64, login: &str, title: &str, body: &str) -> Value {
    json!({
        "number": number,
        "title": title,
        "body": body,
        "html_url": format!("https://github.com/octo/moon/issues/{number}"),
        "user": {"login": login, "type": "User"},
        "created_at": "2026-01-02T03:04:05Z"
    })
}

fn bot_issue(number: i64) -> Value {
    json!({
        "number": number,
        "title": "依赖升级",
        "body": "自动",
        "user": {"login": "dependabot[bot]", "type": "Bot"},
        "created_at": "2026-01-02T03:04:05Z"
    })
}

fn comment(id: i64, issue_number: i64, login: &str, body: &str) -> Value {
    json!({
        "id": id,
        "body": body,
        "html_url": format!("https://github.com/octo/moon/issues/{issue_number}#issuecomment-{id}"),
        "issue_url": format!("https://api.github.com/repos/octo/moon/issues/{issue_number}"),
        "user": {"login": login, "type": "User"},
        "created_at": "2026-01-02T04:00:00Z"
    })
}

async fn create_source(app: &crate::common::TestApp, room_id: i64, body: Value) -> Value {
    let response = post(app, &format!("/api/rooms/{room_id}/sources"), body).await;
    assert_eq!(response.status, StatusCode::CREATED, "{:?}", response.body);
    response.body
}

async fn poll(app: &crate::common::TestApp, source_id: i64) -> Value {
    let response = post_empty(app, &format!("/api/sources/{source_id}/poll")).await;
    assert_eq!(response.status, StatusCode::OK, "{:?}", response.body);
    response.body
}

async fn room_tasks(app: &crate::common::TestApp, room_id: i64) -> Vec<Value> {
    get(app, &format!("/api/rooms/{room_id}/tasks"))
        .await
        .body
        .as_array()
        .cloned()
        .unwrap_or_default()
}

#[tokio::test]
async fn source_crud_masks_token_and_validates() {
    let app = setup().await;
    let room = create_room(&app, "来源房间", &[]).await;
    let room_id = room["id"].as_i64().unwrap();

    let missing_token = post(
        &app,
        &format!("/api/rooms/{room_id}/sources"),
        json!({"name":"上游","repo":"octo/moon"}),
    )
    .await;
    assert_eq!(missing_token.status, StatusCode::BAD_REQUEST);
    let bad_repo = post(
        &app,
        &format!("/api/rooms/{room_id}/sources"),
        json!({"name":"上游","repo":"bad","token":"secret-token"}),
    )
    .await;
    assert_eq!(bad_repo.status, StatusCode::BAD_REQUEST);

    let created = create_source(
        &app,
        room_id,
        json!({
            "name": "上游仓库",
            "repo": "octo/moon",
            "token": "secret-token",
            "pollSecs": 60,
            "mode": "observe",
            "allowlist": ["alice", "*"],
            "rulesText": "登录"
        }),
    )
    .await;
    let source_id = created["id"].as_i64().unwrap();
    assert_eq!(created["config"]["token"], "***");
    assert_eq!(created["mode"], "observe");
    assert!(
        !serde_json::to_string(&created)
            .unwrap()
            .contains("secret-token"),
        "创建响应不得回显令牌"
    );

    let list = get(&app, &format!("/api/rooms/{room_id}/sources")).await;
    assert_eq!(list.status, StatusCode::OK);
    assert_eq!(list.body.as_array().unwrap().len(), 1);
    assert_eq!(list.body[0]["config"]["token"], "***");

    let renamed = patch(
        &app,
        &format!("/api/sources/{source_id}"),
        json!({"name":"新名字","token":"","rulesText":"崩溃"}),
    )
    .await;
    assert_eq!(renamed.status, StatusCode::OK, "{:?}", renamed.body);
    assert_eq!(renamed.body["name"], "新名字");
    assert_eq!(renamed.body["config"]["repo"], "octo/moon");
    assert_eq!(renamed.body["config"]["token"], "***");
    assert_eq!(renamed.body["rulesText"], "崩溃");

    let bad_secs = patch(
        &app,
        &format!("/api/sources/{source_id}"),
        json!({"pollSecs": 59}),
    )
    .await;
    assert_eq!(bad_secs.status, StatusCode::BAD_REQUEST);
    let bad_mode = patch(
        &app,
        &format!("/api/sources/{source_id}"),
        json!({"mode": "sometimes"}),
    )
    .await;
    assert_eq!(bad_mode.status, StatusCode::BAD_REQUEST);

    let removed = delete(&app, &format!("/api/sources/{source_id}")).await;
    assert_eq!(removed.status, StatusCode::OK);
    let list = get(&app, &format!("/api/rooms/{room_id}/sources")).await;
    assert!(list.body.as_array().unwrap().is_empty());
}

#[tokio::test]
async fn observe_gate_matrix_and_idempotent_poll() {
    let app = setup().await;
    let agent = create_agent(&app, "来源成员").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let room = create_room(&app, "观察房间", &[agent_id]).await;
    let room_id = room["id"].as_i64().unwrap();
    let source = create_source(
        &app,
        room_id,
        json!({
            "name": "上游",
            "repo": "octo/moon",
            "token": "token",
            "pollSecs": 60,
            "mode": "observe",
            "allowlist": ["alice"],
            "rulesText": "登录"
        }),
    )
    .await;
    let source_id = source["id"].as_i64().unwrap();

    let fake = Arc::new(FakeGithub::new());
    let mut pr = issue(4, "alice", "登录 PR", "");
    pr["pull_request"] = json!({"url": "x"});
    fake.set_issues(vec![
        issue(1, "alice", "登录崩溃", "复现步骤"),
        issue(2, "bob", "登录失败", "无权限"),
        issue(3, "alice", "优化文档", "无关键词"),
        pr,
        bot_issue(5),
    ]);
    fake.set_comments(vec![
        comment(100, 1, "alice", "登录问题仍在"),
        comment(101, 1, "bob", "补充"),
        comment(102, 2, "alice", "登录相关"),
    ]);
    app.state
        .source_service
        .set_github_client(fake.clone());

    let first = poll(&app, source_id).await;
    assert_eq!(first["report"]["issues"], 3, "{first:?}");
    assert_eq!(first["report"]["comments"], 3);
    assert_eq!(first["report"]["candidates"], 3);
    assert_eq!(first["report"]["ignored"], 3);
    assert_eq!(first["report"]["tasks"], 0);

    let candidates = get(&app, &format!("/api/sources/{source_id}/candidates")).await;
    let candidates = candidates.body.as_array().unwrap();
    assert_eq!(candidates.len(), 3);
    assert!(candidates
        .iter()
        .all(|candidate| candidate["status"] == "pending"));

    let second = poll(&app, source_id).await;
    assert_eq!(second["report"]["issues"], 3);
    assert_eq!(second["report"]["comments"], 3);
    assert_eq!(second["report"]["candidates"], 0);
    assert_eq!(second["report"]["ignored"], 0);
    let candidates = get(&app, &format!("/api/sources/{source_id}/candidates")).await;
    assert_eq!(candidates.body.as_array().unwrap().len(), 3);

    // 速率限制只记录错误，不推进游标、不产生重复触发。
    fake.fail_next(GithubFetchError {
        rate_limited: true,
        message: "GitHub 速率配额耗尽，本轮跳过".to_string(),
    });
    let limited = poll(&app, source_id).await;
    assert_eq!(limited["report"]["rateLimited"], true);
    assert_eq!(limited["source"]["state"]["lastError"], "GitHub 速率配额耗尽，本轮跳过");
    let candidates = get(&app, &format!("/api/sources/{source_id}/candidates")).await;
    assert_eq!(candidates.body.as_array().unwrap().len(), 3);
}

#[tokio::test]
async fn auto_mode_creates_task_and_delivers_comments() {
    let app = setup().await;
    let agent = create_agent(&app, "自动成员").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let room = create_room(&app, "自动房间", &[agent_id]).await;
    let room_id = room["id"].as_i64().unwrap();
    let source = create_source(
        &app,
        room_id,
        json!({
            "name": "上游",
            "repo": "octo/moon",
            "token": "token",
            "pollSecs": 60,
            "mode": "auto",
            "allowlist": ["*"],
            "rulesText": "必须补测试"
        }),
    )
    .await;
    let source_id = source["id"].as_i64().unwrap();

    let fake = Arc::new(FakeGithub::new());
    fake.set_issues(vec![issue(10, "alice", "登录崩溃", "复现步骤，必须补测试")]);
    app.state
        .source_service
        .set_github_client(fake.clone());

    let first = poll(&app, source_id).await;
    assert_eq!(first["report"]["tasks"], 1, "{first:?}");
    let tasks = room_tasks(&app, room_id).await;
    assert_eq!(tasks.len(), 1);
    let task = &tasks[0];
    let task_id = task["id"].as_i64().unwrap();
    assert_eq!(task["title"], "[#10] 登录崩溃");
    assert_eq!(task["sourceKind"], "github");
    assert_eq!(task["sourceRef"], "issue:10");
    assert_eq!(task["sourceActor"], "alice");
    assert!(task["policyVersion"].as_str().unwrap().len() == 64);
    assert_eq!(task["rules"], "必须补测试");
    assert_ne!(task["status"], "backlog");

    fake.set_comments(vec![comment(200, 10, "alice", "补充登录日志，必须补测试")]);
    let second = poll(&app, source_id).await;
    assert_eq!(second["report"]["delivered"], 1, "{second:?}");

    let messages = get(&app, &format!("/api/rooms/{room_id}/messages")).await;
    let notice = messages
        .body
        .as_array()
        .unwrap()
        .iter()
        .find(|message| {
            message["content"]
                .as_str()
                .is_some_and(|text| text.contains("补充登录日志"))
        })
        .expect("评论应先落为系统消息");
    assert_eq!(notice["taskId"], task_id);

    // 执行器运行异步入队：等运行行出现。
    let mut runs = 0_i64;
    for _ in 0..50 {
        runs = sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM agent_runs WHERE task_id = ?")
            .bind(task_id)
            .fetch_one(app.state.db.pool())
            .await
            .unwrap();
        if runs > 0 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert!(runs > 0, "评论必须触发任务执行器运行");

    // 自动模式下孤立评论不建任务、不跑执行器，只记忽略。
    fake.set_comments(vec![
        comment(200, 10, "alice", "补充登录日志，必须补测试"),
        comment(201, 99, "alice", "孤立评论"),
    ]);
    let third = poll(&app, source_id).await;
    assert_eq!(third["report"]["delivered"], 0, "{third:?}");
    assert_eq!(third["report"]["ignored"], 1);
}

#[tokio::test]
async fn auto_without_moderator_falls_back_to_candidate() {
    let app = setup().await;
    let agent = create_agent(&app, "无主持成员").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let room = create_room(&app, "无主持人房间", &[agent_id]).await;
    let room_id = room["id"].as_i64().unwrap();
    sqlx::query("UPDATE rooms SET moderator_agent_id = NULL WHERE id = ?")
        .bind(room_id)
        .execute(app.state.db.pool())
        .await
        .unwrap();
    let source = create_source(
        &app,
        room_id,
        json!({
            "name": "上游",
            "repo": "octo/moon",
            "token": "token",
            "pollSecs": 60,
            "mode": "auto",
            "allowlist": ["*"]
        }),
    )
    .await;
    let source_id = source["id"].as_i64().unwrap();
    let fake = Arc::new(FakeGithub::new());
    fake.set_issues(vec![issue(20, "alice", "登录崩溃", "")]);
    app.state
        .source_service
        .set_github_client(fake.clone());

    let report = poll(&app, source_id).await;
    assert_eq!(report["report"]["tasks"], 0);
    assert_eq!(report["report"]["candidates"], 1);
    assert!(room_tasks(&app, room_id).await.is_empty());

    let candidates = get(&app, &format!("/api/sources/{source_id}/candidates")).await;
    let candidate = &candidates.body.as_array().unwrap()[0];
    assert!(candidate["summary"]
        .as_str()
        .unwrap()
        .contains("房间无主持人"));
}

#[tokio::test]
async fn candidate_accept_creates_task_and_ignore_closes() {
    let app = setup().await;
    let agent = create_agent(&app, "候选成员").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let room = create_room(&app, "候选房间", &[agent_id]).await;
    let room_id = room["id"].as_i64().unwrap();
    let source = create_source(
        &app,
        room_id,
        json!({
            "name": "上游",
            "repo": "octo/moon",
            "token": "token",
            "pollSecs": 60,
            "mode": "observe",
            "allowlist": ["*"],
            "rulesText": "候选规则"
        }),
    )
    .await;
    let source_id = source["id"].as_i64().unwrap();
    let fake = Arc::new(FakeGithub::new());
    fake.set_issues(vec![
        issue(30, "alice", "登录崩溃", "候选规则"),
        issue(31, "alice", "优化文档", "候选规则"),
    ]);
    app.state
        .source_service
        .set_github_client(fake.clone());
    poll(&app, source_id).await;

    let candidates = get(&app, &format!("/api/sources/{source_id}/candidates")).await;
    let candidates = candidates.body.as_array().unwrap();
    assert_eq!(candidates.len(), 2);
    let accept_id = candidates
        .iter()
        .find(|candidate| candidate["title"] == "[#30] 登录崩溃")
        .unwrap()["id"]
        .as_i64()
        .unwrap();
    let ignore_id = candidates
        .iter()
        .find(|candidate| candidate["title"] == "[#31] 优化文档")
        .unwrap()["id"]
        .as_i64()
        .unwrap();

    let accepted = post_empty(&app, &format!("/api/intake-candidates/{accept_id}/accept")).await;
    assert_eq!(accepted.status, StatusCode::OK, "{:?}", accepted.body);
    assert_eq!(accepted.body["candidate"]["status"], "accepted");
    assert!(accepted.body["candidate"]["taskId"].as_i64().is_some());
    let task = &accepted.body["task"];
    assert_eq!(task["sourceRef"], "issue:30");
    assert_eq!(task["sourceKind"], "github");
    assert_eq!(task["rules"], "候选规则");
    assert_ne!(task["status"], "backlog");

    let again = post_empty(&app, &format!("/api/intake-candidates/{accept_id}/accept")).await;
    assert_eq!(again.status, StatusCode::CONFLICT);

    let ignored = post_empty(&app, &format!("/api/intake-candidates/{ignore_id}/ignore")).await;
    assert_eq!(ignored.status, StatusCode::OK, "{:?}", ignored.body);
    assert_eq!(ignored.body["candidate"]["status"], "ignored");

    let candidates = get(&app, &format!("/api/sources/{source_id}/candidates")).await;
    let candidates = candidates.body.as_array().unwrap();
    assert!(candidates
        .iter()
        .all(|candidate| candidate["status"] != "pending"));
}
