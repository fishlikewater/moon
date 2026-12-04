//! 任务级 worktree：启动创建、运行隔离、合并/清理接口与非 Git 降级。


use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

use axum::http::StatusCode;
use crate::common::{create_agent, get, patch, post, setup_with_adapter, TestApp};
use moon_server::adapters::{AdapterFactory, EventStream, HarnessAdapter};
use moon_server::domain::agent::{Agent, HarnessKind};
use moon_server::domain::run::RunStatus;
use moon_server::domain::run_event::{RunEvent, RunInput};
use moon_server::services::chat::RunAgentOptions;
use serde_json::{json, Value};

/// 运行向工作区写文件，用来证明运行 cwd 是任务 worktree。
struct WritingAdapter;

impl HarnessAdapter for WritingAdapter {
    fn kind(&self) -> HarnessKind {
        HarnessKind::Fake
    }

    fn run(&self, input: RunInput) -> EventStream {
        let root = PathBuf::from(&input.workspace_dir);
        std::fs::write(root.join("task-output.txt"), "from task\n").unwrap();
        Box::pin(futures_util::stream::iter(vec![Ok(RunEvent::Final(
            "完成".to_string(),
        ))]))
    }
}

fn factory() -> AdapterFactory {
    Arc::new(|_agent: &Agent| Ok(Arc::new(WritingAdapter) as Arc<dyn HarnessAdapter>))
}

fn run_git(dir: &Path, args: &[&str]) {
    let status = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_AUTHOR_NAME", "Moon Test")
        .env("GIT_AUTHOR_EMAIL", "moon-test@localhost")
        .env("GIT_COMMITTER_NAME", "Moon Test")
        .env("GIT_COMMITTER_EMAIL", "moon-test@localhost")
        .status()
        .expect("git 应可执行");
    assert!(status.success(), "git {args:?} 失败");
}

fn init_repo(dir: &Path) {
    run_git(dir, &["init", "-q"]);
    run_git(dir, &["config", "core.autocrlf", "false"]);
    std::fs::write(dir.join("app.txt"), "base\n").unwrap();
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

async fn create_task_at(app: &TestApp, room_id: i64) -> i64 {
    let response = post(
        app,
        &format!("/api/rooms/{room_id}/tasks"),
        json!({ "title": "隔离任务" }),
    )
    .await;
    assert_eq!(
        response.status,
        StatusCode::CREATED,
        "create task failed: {:?}",
        response.body
    );
    response.body["id"].as_i64().unwrap()
}

async fn find_agent(app: &TestApp, agent_id: i64) -> Agent {
    app.state
        .agent_service
        .list()
        .await
        .unwrap()
        .into_iter()
        .find(|agent| agent.id == agent_id)
        .unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn activation_creates_worktree_and_runs_use_it() {
    let app = setup_with_adapter(Some(factory())).await;
    let repo = app.dir.path().join("git-repo");
    std::fs::create_dir(&repo).unwrap();
    init_repo(&repo);

    let agent = create_agent(&app, "任务执行者").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let room_id = create_room_at(&app, "worktree 房", &repo, agent_id).await;
    let task_id = create_task_at(&app, room_id).await;

    let (task, started) = app
        .state
        .task_service
        .activate(&task_id.to_string())
        .await
        .unwrap();
    assert!(started);
    let worktree = PathBuf::from(task.worktree_path.clone().expect("应创建 worktree"));
    assert!(worktree.is_dir(), "worktree 目录应存在");
    assert_eq!(
        task.worktree_branch.as_deref(),
        Some(format!("moon/task-{task_id}").as_str())
    );

    let member = find_agent(&app, agent_id).await;
    let run = app
        .state
        .chat
        .run_agent_queued(
            room_id,
            &member,
            "写文件",
            Some(task_id),
            RunAgentOptions::default(),
            None,
        )
        .await
        .unwrap()
        .expect("队列应执行运行");
    assert_eq!(run.status, RunStatus::Succeeded, "{:?}", run.error);
    assert!(
        worktree.join("task-output.txt").exists(),
        "运行应写入任务 worktree"
    );
    assert!(
        !repo.join("task-output.txt").exists(),
        "主工作区不应出现任务产物"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn merge_and_cleanup_endpoints() {
    let app = setup_with_adapter(Some(factory())).await;
    let repo = app.dir.path().join("git-repo");
    std::fs::create_dir(&repo).unwrap();
    init_repo(&repo);

    let agent = create_agent(&app, "合并成员").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let room_id = create_room_at(&app, "合并房", &repo, agent_id).await;
    let task_id = create_task_at(&app, room_id).await;
    let (task, _) = app
        .state
        .task_service
        .activate(&task_id.to_string())
        .await
        .unwrap();
    let worktree = PathBuf::from(task.worktree_path.unwrap());

    let status = get(&app, &format!("/api/tasks/{task_id}/worktree")).await;
    assert_eq!(status.status, StatusCode::OK, "{:?}", status.body);
    assert_eq!(status.body["exists"], true);
    assert_eq!(status.body["dirty"], false);

    std::fs::write(worktree.join("feature.txt"), "feature\n").unwrap();
    run_git(&worktree, &["add", "-A"]);
    run_git(&worktree, &["commit", "-qm", "feature"]);

    // 运行中的任务不允许合并与清理。
    let blocked = post(
        &app,
        &format!("/api/tasks/{task_id}/worktree/merge"),
        json!({}),
    )
    .await;
    assert_eq!(blocked.status, StatusCode::CONFLICT, "{:?}", blocked.body);
    let blocked_cleanup =
        crate::common::delete(&app, &format!("/api/tasks/{task_id}/worktree")).await;
    assert_eq!(
        blocked_cleanup.status,
        StatusCode::CONFLICT,
        "{:?}",
        blocked_cleanup.body
    );
    assert!(worktree.exists(), "运行中清理被拒后 worktree 应保留");
    run_git(
        &repo,
        &[
            "rev-parse",
            "--verify",
            &format!("refs/heads/moon/task-{task_id}"),
        ],
    );

    let reviewed = patch(
        &app,
        &format!("/api/tasks/{task_id}/status"),
        json!({ "status": "review" }),
    )
    .await;
    assert_eq!(reviewed.status, StatusCode::OK, "{:?}", reviewed.body);

    let merged = post(
        &app,
        &format!("/api/tasks/{task_id}/worktree/merge"),
        json!({}),
    )
    .await;
    assert_eq!(merged.status, StatusCode::OK, "{:?}", merged.body);
    assert_eq!(
        std::fs::read_to_string(repo.join("feature.txt")).unwrap(),
        "feature\n"
    );

    let cleanup = crate::common::delete(&app, &format!("/api/tasks/{task_id}/worktree")).await;
    assert_eq!(cleanup.status, StatusCode::OK, "{:?}", cleanup.body);
    assert!(!worktree.exists(), "清理后 worktree 目录应消失");
    assert_eq!(
        std::fs::read_to_string(repo.join("feature.txt")).unwrap(),
        "feature\n",
        "清理不应删除主工作区文件"
    );
    assert!(repo.join(".git").exists(), "清理不应删除用户仓库");
    let after = get(&app, &format!("/api/tasks/{task_id}/worktree")).await;
    assert_eq!(after.body["exists"], false);
    let tasks = get(&app, &format!("/api/rooms/{room_id}/tasks")).await;
    let listed = tasks
        .body
        .as_array()
        .unwrap()
        .iter()
        .find(|task| task["id"] == task_id)
        .unwrap();
    assert!(listed["worktreePath"].is_null());
    assert!(listed["worktreeBranch"].is_null());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn merge_conflict_keeps_main_unchanged() {
    let app = setup_with_adapter(Some(factory())).await;
    let repo = app.dir.path().join("git-repo");
    std::fs::create_dir(&repo).unwrap();
    init_repo(&repo);

    let agent = create_agent(&app, "冲突成员").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let room_id = create_room_at(&app, "冲突房", &repo, agent_id).await;

    // B 先基于 init 建分支，A 后建；A 先合并，B 再合并必然冲突。
    let task_b = create_task_at(&app, room_id).await;
    let (b, _) = app
        .state
        .task_service
        .activate(&task_b.to_string())
        .await
        .unwrap();
    let worktree_b = PathBuf::from(b.worktree_path.unwrap());
    std::fs::write(worktree_b.join("app.txt"), "branch-b\n").unwrap();
    run_git(&worktree_b, &["add", "-A"]);
    run_git(&worktree_b, &["commit", "-qm", "b change"]);

    let task_a = create_task_at(&app, room_id).await;
    let (a, _) = app
        .state
        .task_service
        .activate(&task_a.to_string())
        .await
        .unwrap();
    let worktree_a = PathBuf::from(a.worktree_path.unwrap());
    std::fs::write(worktree_a.join("app.txt"), "branch-a\n").unwrap();
    run_git(&worktree_a, &["add", "-A"]);
    run_git(&worktree_a, &["commit", "-qm", "a change"]);

    for task_id in [task_a, task_b] {
        let reviewed = patch(
            &app,
            &format!("/api/tasks/{task_id}/status"),
            json!({ "status": "review" }),
        )
        .await;
        assert_eq!(reviewed.status, StatusCode::OK, "{:?}", reviewed.body);
    }

    let merged = post(
        &app,
        &format!("/api/tasks/{task_a}/worktree/merge"),
        json!({}),
    )
    .await;
    assert_eq!(merged.status, StatusCode::OK, "{:?}", merged.body);
    let head_after_a = std::fs::read_to_string(repo.join(".git/HEAD")).unwrap();

    let conflict = post(
        &app,
        &format!("/api/tasks/{task_b}/worktree/merge"),
        json!({}),
    )
    .await;
    assert_eq!(conflict.status, StatusCode::CONFLICT, "{:?}", conflict.body);
    assert_eq!(
        std::fs::read_to_string(repo.join(".git/HEAD")).unwrap(),
        head_after_a,
        "冲突后主分支不应移动"
    );
    assert_eq!(
        std::fs::read_to_string(repo.join("app.txt")).unwrap(),
        "branch-a\n",
        "冲突后主工作区应保持 A 的结果"
    );
    assert_eq!(
        std::fs::read_to_string(worktree_b.join("app.txt")).unwrap(),
        "branch-b\n",
        "冲突后失败一方的 worktree 应保持原样"
    );
    assert!(
        worktree_b.join(".git").is_file(),
        "冲突回滚不应移除 worktree 注册"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn checkpoints_and_revert_stay_inside_task_worktree() {
    let app = setup_with_adapter(Some(factory())).await;
    let repo = app.dir.path().join("git-repo");
    std::fs::create_dir(&repo).unwrap();
    init_repo(&repo);

    let agent = create_agent(&app, "检查点成员").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let room_id = create_room_at(&app, "检查点房", &repo, agent_id).await;
    let task_id = create_task_at(&app, room_id).await;
    let (task, _) = app
        .state
        .task_service
        .activate(&task_id.to_string())
        .await
        .unwrap();
    let worktree = PathBuf::from(task.worktree_path.unwrap());

    let member = find_agent(&app, agent_id).await;
    let run = app
        .state
        .chat
        .run_agent_queued(
            room_id,
            &member,
            "写文件",
            Some(task_id),
            RunAgentOptions::default(),
            None,
        )
        .await
        .unwrap()
        .expect("队列应执行运行");
    assert_eq!(run.status, RunStatus::Succeeded, "{:?}", run.error);
    let before = run.checkpoint_before.clone().expect("应有运行前快照");
    let after = run.checkpoint_after.clone().expect("应有运行后快照");
    assert_ne!(before, after);

    // 快照 ref 落在共享仓库：主工作区与 worktree 都能解析同一个 ref。
    run_git(
        &repo,
        &[
            "rev-parse",
            "--verify",
            &format!("refs/moon/checkpoints/{}/before", run.id),
        ],
    );
    run_git(
        &worktree,
        &[
            "rev-parse",
            "--verify",
            &format!("refs/moon/checkpoints/{}/after", run.id),
        ],
    );

    let reverted = post(
        &app,
        &format!("/api/rooms/{room_id}/runs/{}/revert", run.id),
        json!({}),
    )
    .await;
    assert_eq!(reverted.status, StatusCode::OK, "{:?}", reverted.body);
    assert!(
        !worktree.join("task-output.txt").exists(),
        "回退应删除 worktree 内新增文件"
    );
    assert_eq!(
        std::fs::read_to_string(repo.join("app.txt")).unwrap(),
        "base\n",
        "主工作区不应被 worktree 回退改动"
    );
    assert!(
        !repo.join("task-output.txt").exists(),
        "主工作区不应出现任务产物"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn leftover_unregistered_worktree_degrades_and_cleans_up() {
    let app = setup_with_adapter(Some(factory())).await;
    let repo = app.dir.path().join("git-repo");
    std::fs::create_dir(&repo).unwrap();
    init_repo(&repo);

    let agent = create_agent(&app, "残留成员").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let room_id = create_room_at(&app, "残留房", &repo, agent_id).await;
    let task_id = create_task_at(&app, room_id).await;

    // 模拟创建中断：目录存在但没有注册为 worktree。
    let leftover = app
        .dir
        .path()
        .join("sessions")
        .join("worktrees")
        .join(format!("task-{task_id}"));
    std::fs::create_dir_all(&leftover).unwrap();
    std::fs::write(leftover.join("stale.txt"), "stale\n").unwrap();

    let (task, started) = app
        .state
        .task_service
        .activate(&task_id.to_string())
        .await
        .unwrap();
    assert!(started);
    assert!(
        task.worktree_path.is_none(),
        "创建失败的任务不应持久化 worktree"
    );

    // 运行必须降级到房间主工作区，而不是写进未注册的残留目录。
    let member = find_agent(&app, agent_id).await;
    let run = app
        .state
        .chat
        .run_agent_queued(
            room_id,
            &member,
            "写文件",
            Some(task_id),
            RunAgentOptions::default(),
            None,
        )
        .await
        .unwrap()
        .expect("队列应执行运行");
    assert_eq!(run.status, RunStatus::Succeeded, "{:?}", run.error);
    assert!(
        repo.join("task-output.txt").exists(),
        "运行应降级到房间主工作区"
    );
    assert!(
        !leftover.join("task-output.txt").exists(),
        "运行不应写进未注册的残留目录"
    );

    // 清理不应 500：残留目录被隔离保留，任务字段与界面恢复可用。
    let reviewed = patch(
        &app,
        &format!("/api/tasks/{task_id}/status"),
        json!({ "status": "review" }),
    )
    .await;
    assert_eq!(reviewed.status, StatusCode::OK, "{:?}", reviewed.body);
    let cleanup = crate::common::delete(&app, &format!("/api/tasks/{task_id}/worktree")).await;
    assert_eq!(cleanup.status, StatusCode::OK, "{:?}", cleanup.body);
    assert!(!leftover.exists(), "残留目录应被移走");
    assert!(
        app.dir.path().join("sessions/worktrees/.orphan").is_dir(),
        "残留目录应隔离在 .orphan 下而不是直接删除"
    );
    assert_eq!(
        std::fs::read_to_string(repo.join("app.txt")).unwrap(),
        "base\n",
        "清理不应改动主工作区"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn revert_after_worktree_cleanup_fails_closed() {
    let app = setup_with_adapter(Some(factory())).await;
    let repo = app.dir.path().join("git-repo");
    std::fs::create_dir(&repo).unwrap();
    init_repo(&repo);

    let agent = create_agent(&app, "回退成员").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let room_id = create_room_at(&app, "回退房", &repo, agent_id).await;
    let task_id = create_task_at(&app, room_id).await;
    let (task, _) = app
        .state
        .task_service
        .activate(&task_id.to_string())
        .await
        .unwrap();
    let worktree = PathBuf::from(task.worktree_path.unwrap());

    let member = find_agent(&app, agent_id).await;
    let run = app
        .state
        .chat
        .run_agent_queued(
            room_id,
            &member,
            "写文件",
            Some(task_id),
            RunAgentOptions::default(),
            None,
        )
        .await
        .unwrap()
        .expect("队列应执行运行");
    assert_eq!(run.status, RunStatus::Succeeded, "{:?}", run.error);
    assert!(worktree.join("task-output.txt").exists());

    // 清理前先转 review（运行中清理返回 409）；未提交的任务产物随 worktree 丢弃。
    let reviewed = patch(
        &app,
        &format!("/api/tasks/{task_id}/status"),
        json!({ "status": "review" }),
    )
    .await;
    assert_eq!(reviewed.status, StatusCode::OK, "{:?}", reviewed.body);
    let cleanup = crate::common::delete(&app, &format!("/api/tasks/{task_id}/worktree")).await;
    assert_eq!(cleanup.status, StatusCode::OK, "{:?}", cleanup.body);
    assert!(!worktree.exists());

    // 用户在主工作区写了同名文件；历史运行的回退不得触碰主工作区。
    std::fs::write(repo.join("task-output.txt"), "user data
").unwrap();
    let reverted = post(
        &app,
        &format!("/api/rooms/{room_id}/runs/{}/revert", run.id),
        json!({}),
    )
    .await;
    assert_eq!(reverted.status, StatusCode::CONFLICT, "{:?}", reverted.body);
    assert_eq!(
        std::fs::read_to_string(repo.join("task-output.txt")).unwrap(),
        "user data
",
        "worktree 清理后回退必须 fail closed，不能删除主工作区文件"
    );

    let changes = get(
        &app,
        &format!("/api/rooms/{room_id}/runs/{}/changes", run.id),
    )
    .await;
    assert_eq!(changes.status, StatusCode::OK, "{:?}", changes.body);
    assert_eq!(changes.body["availability"], "unavailable");
    assert!(
        changes.body["reason"]
            .as_str()
            .unwrap_or("")
            .contains("工作区已不可用"),
        "{:?}",
        changes.body
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn non_git_room_degrades_without_worktree() {
    let app = setup_with_adapter(Some(factory())).await;
    let agent = create_agent(&app, "普通成员").await;
    let agent_id = agent["id"].as_i64().unwrap();
    let room = crate::common::create_room(&app, "普通房", &[agent_id]).await;
    let room_id = room["id"].as_i64().unwrap();
    let task_id = create_task_at(&app, room_id).await;

    let (task, started) = app
        .state
        .task_service
        .activate(&task_id.to_string())
        .await
        .unwrap();
    assert!(started, "非 Git 房间仍应能启动任务");
    assert!(task.worktree_path.is_none());
    assert!(task.worktree_branch.is_none());

    let status: Value = get(&app, &format!("/api/tasks/{task_id}/worktree"))
        .await
        .body;
    assert_eq!(status["exists"], false);
}
