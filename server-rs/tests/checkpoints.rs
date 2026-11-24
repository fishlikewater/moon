//! 运行检查点接线：Git 工作区在运行前后落库隐藏 ref，非 Git 工作区降级。
//!
//! 假适配器只写一个文件，用来证明 before/after 快照确实覆盖了运行产生的改动。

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

struct WritingAdapter;

impl HarnessAdapter for WritingAdapter {
    fn kind(&self) -> HarnessKind {
        HarnessKind::Fake
    }

    fn run(&self, input: RunInput) -> EventStream {
        let root = PathBuf::from(&input.workspace_dir);
        std::fs::write(root.join("agent.txt"), "agent\n").unwrap();
        Box::pin(futures_util::stream::iter(vec![Ok(RunEvent::Final(
            "完成".to_string(),
        ))]))
    }
}

fn factory() -> AdapterFactory {
    Arc::new(|_agent: &Agent| Ok(Arc::new(WritingAdapter) as Arc<dyn HarnessAdapter>))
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

fn git_stdout(dir: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .expect("git 应可执行");
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

fn init_repo(dir: &Path) {
    run_git(dir, &["init", "-q"]);
    run_git(dir, &["config", "core.autocrlf", "false"]);
    run_git(dir, &["config", "user.name", "Moon Test"]);
    run_git(dir, &["config", "user.email", "moon-test@localhost"]);
    std::fs::write(dir.join("a.txt"), "one\n").unwrap();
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
async fn run_creates_before_and_after_snapshots() {
    let app = setup_with_adapter(Some(factory())).await;
    let repo = app.dir.path().join("git-repo");
    std::fs::create_dir(&repo).unwrap();
    init_repo(&repo);
    let head_before = git_stdout(&repo, &["rev-parse", "HEAD"]);

    let agent = create_agent(&app, "检查点成员").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let room_id = create_room_at(&app, "检查点房", &repo, agent_id).await;

    let run = send_and_wait(&app, room_id, "检查点成员").await;
    assert_eq!(run["status"], "succeeded", "{run:?}");
    let run_id = run["id"].as_i64().unwrap();
    let before = run["checkpointBefore"]
        .as_str()
        .expect("运行前检查点应落库")
        .to_string();
    let after = run["checkpointAfter"]
        .as_str()
        .expect("运行后检查点应落库")
        .to_string();
    assert_ne!(before, after, "运行产生了改动，前后快照必须不同");

    let before_ref = git_stdout(
        &repo,
        &["rev-parse", &format!("refs/moon/checkpoints/{run_id}/before")],
    );
    let after_ref = git_stdout(
        &repo,
        &["rev-parse", &format!("refs/moon/checkpoints/{run_id}/after")],
    );
    assert_eq!(before_ref, before);
    assert_eq!(after_ref, after);
    assert_eq!(
        git_stdout(&repo, &["rev-parse", "HEAD"]),
        head_before,
        "检查点不应改动用户 HEAD"
    );
    assert!(repo.join("agent.txt").exists(), "假适配器应写入文件");
    let tree = git_stdout(&repo, &["ls-tree", "--name-only", &after]);
    assert!(
        tree.lines().any(|line| line == "agent.txt"),
        "运行后快照应包含运行产生的文件：{tree}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn non_git_run_completes_without_snapshots() {
    let app = setup_with_adapter(Some(factory())).await;
    let agent = create_agent(&app, "普通成员").await;
    let agent_id = agent["id"].as_i64().unwrap();
    // 默认房间使用临时目录作工作区，它不在任何 Git 仓库内。
    let room = create_room(&app, "普通房", &[agent_id]).await;
    let room_id = room["id"].as_i64().unwrap();

    let run = send_and_wait(&app, room_id, "普通成员").await;
    assert_eq!(run["status"], "succeeded", "{run:?}");
    assert!(run["checkpointBefore"].is_null(), "{run:?}");
    assert!(run["checkpointAfter"].is_null(), "{run:?}");
}
