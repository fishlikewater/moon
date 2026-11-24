//! 运行改动查询与回退接口：available/unavailable、文件状态与 409 语义。

mod common;

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

use axum::http::StatusCode;
use common::{create_agent, create_room, get, post, setup_with_adapter, TestApp};
use moon_server::adapters::{AdapterFactory, EventStream, HarnessAdapter};
use moon_server::domain::agent::{Agent, HarnessKind};
use moon_server::domain::run_event::{RunEvent, RunInput};
use serde_json::{json, Value};

/// 运行中同时改、增、删文件，覆盖三种 diff 状态。
struct MutatingAdapter;

impl HarnessAdapter for MutatingAdapter {
    fn kind(&self) -> HarnessKind {
        HarnessKind::Fake
    }

    fn run(&self, input: RunInput) -> EventStream {
        let root = PathBuf::from(&input.workspace_dir);
        std::fs::write(root.join("a.txt"), "changed\n").unwrap();
        std::fs::write(root.join("agent.txt"), "agent\n").unwrap();
        let _ = std::fs::remove_file(root.join("c.txt"));
        Box::pin(futures_util::stream::iter(vec![Ok(RunEvent::Final(
            "完成".to_string(),
        ))]))
    }
}

fn factory() -> AdapterFactory {
    Arc::new(|_agent: &Agent| Ok(Arc::new(MutatingAdapter) as Arc<dyn HarnessAdapter>))
}

/// 永不结束的运行，用来验证运行中回退会被拒绝。
struct PendingAdapter;

impl HarnessAdapter for PendingAdapter {
    fn kind(&self) -> HarnessKind {
        HarnessKind::Fake
    }

    fn run(&self, _input: RunInput) -> EventStream {
        Box::pin(futures_util::stream::pending::<
            Result<RunEvent, moon_server::error::AppError>,
        >())
    }
}

fn pending_factory() -> AdapterFactory {
    Arc::new(|_agent: &Agent| Ok(Arc::new(PendingAdapter) as Arc<dyn HarnessAdapter>))
}

fn run_git(dir: &Path, args: &[&str]) {
    let output = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .expect("git 应可执行");
    assert!(
        output.status.success(),
        "git {args:?} 失败：{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn init_repo(dir: &Path) {
    run_git(dir, &["init", "-q"]);
    run_git(dir, &["config", "core.autocrlf", "false"]);
    run_git(dir, &["config", "user.name", "Moon Test"]);
    run_git(dir, &["config", "user.email", "moon-test@localhost"]);
    std::fs::write(dir.join("a.txt"), "one\n").unwrap();
    std::fs::write(dir.join("c.txt"), "keep\n").unwrap();
    run_git(dir, &["add", "-A"]);
    run_git(dir, &["commit", "-qm", "init"]);
}

async fn create_room_at(app: &TestApp, name: &str, workspace: &Path, agent_id: i64) -> i64 {
    let response = post(
        app,
        "/api/rooms",
        json!({
            "name": name,
            "workspaceDir": workspace.to_string_lossy(),
            "memberIds": [agent_id],
            "permissionMode": "auto",
        }),
    )
    .await;
    assert_eq!(
        response.status,
        StatusCode::CREATED,
        "create room failed: {:?}",
        response.body
    );
    response.body["id"].as_i64().unwrap()
}

async fn send_and_wait(app: &TestApp, room_id: i64, member: &str) -> Value {
    let accepted = post(
        app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": format!("@{member} 请修改工作区") }),
    )
    .await;
    assert_eq!(accepted.status, StatusCode::ACCEPTED, "{:?}", accepted.body);
    for _ in 0..400 {
        let runs = get(app, &format!("/api/rooms/{room_id}/runs?limit=1")).await;
        if let Some(run) = runs.body.as_array().and_then(|items| items.first()) {
            if run["status"] != "running" {
                return run.clone();
            }
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("等待运行结束超时");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn changes_lists_files_and_revert_restores_worktree() {
    let app = setup_with_adapter(Some(factory())).await;
    let repo = app.dir.path().join("git-repo");
    std::fs::create_dir(&repo).unwrap();
    init_repo(&repo);

    let agent = create_agent(&app, "改动成员").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let room_id = create_room_at(&app, "改动房", &repo, agent_id).await;
    let run = send_and_wait(&app, room_id, "改动成员").await;
    assert_eq!(run["status"], "succeeded", "{run:?}");
    let run_id = run["id"].as_i64().unwrap();

    let changes = get(
        &app,
        &format!("/api/rooms/{room_id}/runs/{run_id}/changes"),
    )
    .await;
    assert_eq!(changes.status, StatusCode::OK, "{:?}", changes.body);
    assert_eq!(changes.body["availability"], "available", "{:?}", changes.body);
    assert!(changes.body["before"].as_str().is_some());
    assert!(changes.body["after"].as_str().is_some());
    let files = changes.body["files"].as_array().cloned().unwrap_or_default();
    let find = |path: &str| {
        files
            .iter()
            .find(|file| file["path"] == path)
            .unwrap_or_else(|| panic!("缺少文件 {path}：{files:?}"))
    };
    assert_eq!(find("a.txt")["status"], "M");
    assert_eq!(find("agent.txt")["status"], "A");
    assert_eq!(find("c.txt")["status"], "D");
    assert_eq!(find("agent.txt")["insertions"], 1);

    let reverted = post(
        &app,
        &format!("/api/rooms/{room_id}/runs/{run_id}/revert"),
        json!({}),
    )
    .await;
    assert_eq!(reverted.status, StatusCode::OK, "{:?}", reverted.body);
    let paths: Vec<&str> = reverted.body["reverted"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(paths.contains(&"a.txt"));
    assert!(paths.contains(&"agent.txt"));
    assert!(paths.contains(&"c.txt"));

    assert_eq!(
        std::fs::read_to_string(repo.join("a.txt")).unwrap(),
        "one\n",
        "修改的文件应还原"
    );
    assert!(repo.join("c.txt").exists(), "删除的文件应还原");
    assert!(!repo.join("agent.txt").exists(), "新增文件应删除");

    // 快照不随回退改变：再次查询仍是同一份运行改动。
    let again = get(
        &app,
        &format!("/api/rooms/{room_id}/runs/{run_id}/changes"),
    )
    .await;
    assert_eq!(again.body["availability"], "available");
    assert_eq!(again.body["files"].as_array().unwrap().len(), files.len());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn non_git_run_reports_unavailable_and_rejects_revert() {
    let app = setup_with_adapter(Some(factory())).await;
    let agent = create_agent(&app, "普通成员").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let room = create_room(&app, "普通房", &[agent_id]).await;
    let room_id = room["id"].as_i64().unwrap();
    let run = send_and_wait(&app, room_id, "普通成员").await;
    let run_id = run["id"].as_i64().unwrap();

    let changes = get(
        &app,
        &format!("/api/rooms/{room_id}/runs/{run_id}/changes"),
    )
    .await;
    assert_eq!(changes.status, StatusCode::OK);
    assert_eq!(changes.body["availability"], "unavailable");
    assert!(
        changes.body["reason"].as_str().unwrap_or_default().contains("检查点"),
        "{:?}",
        changes.body
    );

    let reverted = post(
        &app,
        &format!("/api/rooms/{room_id}/runs/{run_id}/revert"),
        json!({}),
    )
    .await;
    assert_eq!(reverted.status, StatusCode::CONFLICT, "{:?}", reverted.body);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn running_run_rejects_revert() {
    let app = setup_with_adapter(Some(pending_factory())).await;
    let repo = app.dir.path().join("git-repo");
    std::fs::create_dir(&repo).unwrap();
    init_repo(&repo);
    let agent = create_agent(&app, "挂起成员").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let room_id = create_room_at(&app, "挂起房", &repo, agent_id).await;

    let accepted = post(
        &app,
        &format!("/api/rooms/{room_id}/messages"),
        json!({ "content": "@挂起成员 开始" }),
    )
    .await;
    assert_eq!(accepted.status, StatusCode::ACCEPTED, "{:?}", accepted.body);

    let mut running = None;
    for _ in 0..200 {
        let runs = get(&app, &format!("/api/rooms/{room_id}/runs?limit=1")).await;
        if let Some(run) = runs.body.as_array().and_then(|items| items.first()) {
            if run["status"] == "running" {
                running = Some(run["id"].as_i64().unwrap());
                break;
            }
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let run_id = running.expect("运行应进入 running");

    let reverted = post(
        &app,
        &format!("/api/rooms/{room_id}/runs/{run_id}/revert"),
        json!({}),
    )
    .await;
    assert_eq!(reverted.status, StatusCode::CONFLICT, "{:?}", reverted.body);
}
