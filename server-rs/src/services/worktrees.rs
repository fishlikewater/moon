//! 任务级 Git worktree：为任务提供独立工作副本，并支持合并与清理。
//!
//! 约束：只调用系统 git；worktree 目录固定在数据目录 `worktrees/task-<id>`，
//! 分支固定为 `moon/task-<id>`；合并要求主工作区干净，冲突时回滚合并；
//! 不推送远端，也不自动解决冲突。

use std::path::{Path, PathBuf};

use tokio::process::Command;

use crate::error::{AppError, AppResult, ErrorCode};

/// 任务 worktree 的创建结果；`created=false` 表示复用已注册的 worktree。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreeInfo {
    pub path: String,
    pub branch: String,
    pub created: bool,
}

/// 任务 worktree 的当前状态，用于任务详情展示。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeStatus {
    pub path: String,
    pub branch: String,
    pub exists: bool,
    pub dirty: bool,
}

/// 合并结果；冲突由调用方映射为 409。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MergeOutcome {
    Merged,
    Conflict,
}

#[derive(Debug, Clone)]
pub struct WorktreeService {
    data_dir: PathBuf,
}

impl WorktreeService {
    pub fn new(data_dir: PathBuf) -> Self {
        Self { data_dir }
    }

    /// 任务的 worktree 目录；固定布局，不信任外部传入的路径。
    pub fn path_for(&self, task_id: i64) -> PathBuf {
        self.data_dir.join("worktrees").join(format!("task-{task_id}"))
    }

    /// 分支名固定，任务 id 唯一，避免与用户分支冲突。
    pub fn branch_for(task_id: i64) -> String {
        format!("moon/task-{task_id}")
    }

    /// 创建或复用任务 worktree。
    ///
    /// 已有注册的 worktree 直接复用；目录存在但未注册（例如被手工删除注册）
    /// 视为脏状态报错，不覆盖用户文件。
    pub async fn create_or_reuse(&self, workspace: &Path, task_id: i64) -> AppResult<WorktreeInfo> {
        let root = self.require_repo(workspace).await?;
        let branch = Self::branch_for(task_id);
        let path = self.path_for(task_id);
        if self.registered(&root, &path).await? {
            return Ok(WorktreeInfo {
                path: path.to_string_lossy().into_owned(),
                branch,
                created: false,
            });
        }
        if tokio::fs::metadata(&path).await.is_ok() {
            return Err(AppError::constraint(format!(
                "任务工作目录已存在但未注册为 worktree：{}",
                path.display()
            )));
        }
        if let Some(parent) = path.parent() {
            tokio::fs::create_dir_all(parent)
                .await
                .map_err(|error| {
                    AppError::with_source(
                        ErrorCode::InternalError,
                        "无法创建任务 worktree 目录",
                        error,
                    )
                })?;
        }
        let path_text = path.to_string_lossy().into_owned();
        if self.branch_exists(&root, &branch).await? {
            self.git(&root, &["worktree", "add", &path_text, &branch])
                .await?;
        } else {
            self.git(&root, &["worktree", "add", "-b", &branch, &path_text, "HEAD"])
                .await?;
        }
        Ok(WorktreeInfo {
            path: path_text,
            branch,
            created: true,
        })
    }

    /// 查询任务 worktree 状态；未注册或目录缺失时 `exists=false`。
    pub async fn status(
        &self,
        workspace: &Path,
        task_id: i64,
    ) -> AppResult<WorktreeStatus> {
        let root = self.require_repo(workspace).await?;
        let path = self.path_for(task_id);
        let exists = self.registered(&root, &path).await?;
        let dirty = if exists {
            !self
                .git(&path, &["status", "--porcelain"])
                .await?
                .trim()
                .is_empty()
        } else {
            false
        };
        Ok(WorktreeStatus {
            path: path.to_string_lossy().into_owned(),
            branch: Self::branch_for(task_id),
            exists,
            dirty,
        })
    }

    /// 把任务分支合并回主工作区当前分支。
    ///
    /// 主工作区有未提交改动时拒绝合并（避免冲突标记污染用户文件）；
    /// 合并失败时执行 `git merge --abort`，冲突返回 `Conflict`。
    pub async fn merge(&self, workspace: &Path, task_id: i64) -> AppResult<MergeOutcome> {
        let root = self.require_repo(workspace).await?;
        let branch = Self::branch_for(task_id);
        if !self.branch_exists(&root, &branch).await? {
            return Err(AppError::constraint("任务分支不存在，无法合并"));
        }
        if !self
            .git(&root, &["status", "--porcelain"])
            .await?
            .trim()
            .is_empty()
        {
            return Err(AppError::constraint("主工作区有未提交改动，不能合并任务分支"));
        }
        let message = format!("moon: merge task {task_id}");
        let outcome = self
            .git_allow_failure(&root, &["merge", "--no-ff", &branch, "-m", &message])
            .await?;
        match outcome {
            Ok(_) => Ok(MergeOutcome::Merged),
            Err(stderr) => {
                let _ = self
                    .git_allow_failure(&root, &["merge", "--abort"])
                    .await;
                let lower = stderr.to_lowercase();
                if lower.contains("conflict") || lower.contains("automatic merge failed") {
                    Ok(MergeOutcome::Conflict)
                } else {
                    tracing::warn!(
                        task_id,
                        "合并任务分支失败：{}",
                        crate::adapters::truncate_text(stderr.trim(), 300)
                    );
                    Err(AppError::internal("合并任务分支失败"))
                }
            }
        }
    }

    /// 清理任务 worktree 与分支；不存在时幂等成功。
    ///
    /// 只删除服务自己管理的目录与 `moon/task-<id>` 分支，不触碰用户分支或主工作区。
    /// 目录存在但未注册（注册被手工移除或创建中断）时整体移到 `.orphan/`，
    /// 不直接删除，避免误删用户放进该目录的文件。
    pub async fn remove(&self, workspace: &Path, task_id: i64) -> AppResult<()> {
        let root = self.require_repo(workspace).await?;
        let path = self.path_for(task_id);
        let branch = Self::branch_for(task_id);
        if tokio::fs::metadata(&path).await.is_ok() {
            if self.registered(&root, &path).await? {
                let outcome = self
                    .git_allow_failure(
                        &root,
                        &["worktree", "remove", "--force", &path.to_string_lossy()],
                    )
                    .await?;
                if let Err(stderr) = outcome {
                    tracing::warn!(
                        task_id,
                        "移除任务 worktree 失败：{}",
                        crate::adapters::truncate_text(stderr.trim(), 300)
                    );
                    return Err(AppError::internal("移除任务 worktree 失败"));
                }
            } else {
                self.isolate_leftover(task_id, &path).await?;
            }
        }
        let _ = self
            .git_allow_failure(&root, &["worktree", "prune"])
            .await;
        let _ = self
            .git_allow_failure(&root, &["branch", "-D", &branch])
            .await;
        remove_empty_parent_dirs(&self.data_dir.join("worktrees"), &path);
        Ok(())
    }

    /// 未注册的残留目录移到 `.orphan/`，保留文件供用户找回。
    async fn isolate_leftover(&self, task_id: i64, path: &Path) -> AppResult<()> {
        let orphan_dir = self.data_dir.join("worktrees").join(".orphan");
        tokio::fs::create_dir_all(&orphan_dir)
            .await
            .map_err(|error| {
                AppError::with_source(
                    ErrorCode::InternalError,
                    "无法创建 worktree 隔离目录",
                    error,
                )
            })?;
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_millis())
            .unwrap_or(0);
        let target = orphan_dir.join(format!("task-{task_id}-{stamp}"));
        tokio::fs::rename(path, &target).await.map_err(|error| {
            AppError::with_source(
                ErrorCode::InternalError,
                "无法移动未注册的任务 worktree 残留目录",
                error,
            )
        })?;
        tracing::warn!(
            task_id,
            orphan = %target.display(),
            "任务 worktree 目录未注册，已移到隔离目录"
        );
        Ok(())
    }

    /// 任务 worktree 是否注册在房间仓库；目录存在但未注册视为不可用。
    pub async fn is_registered(&self, workspace: &Path, task_id: i64) -> AppResult<bool> {
        let root = self.require_repo(workspace).await?;
        self.registered(&root, &self.path_for(task_id)).await
    }

    async fn registered(&self, root: &Path, path: &Path) -> AppResult<bool> {
        let Ok(target) = std::fs::canonicalize(path) else {
            return Ok(false);
        };
        let output = self.git(root, &["worktree", "list", "--porcelain"]).await?;
        for line in output.lines() {
            let Some(entry) = line.strip_prefix("worktree ") else {
                continue;
            };
            if let Ok(candidate) = std::fs::canonicalize(entry) {
                if candidate == target {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    async fn branch_exists(&self, root: &Path, branch: &str) -> AppResult<bool> {
        let outcome = self
            .git_allow_failure(root, &["rev-parse", "--verify", &format!("refs/heads/{branch}")])
            .await?;
        Ok(outcome.is_ok())
    }

    async fn require_repo(&self, workspace: &Path) -> AppResult<PathBuf> {
        self.repo_root(workspace)
            .await
            .ok_or_else(|| AppError::constraint("工作区不是 Git 仓库，任务 worktree 不可用"))
    }

    /// 工作区所在 Git 仓库根；非 Git 或 git 不可用时返回 `None`。
    async fn repo_root(&self, workspace: &Path) -> Option<PathBuf> {
        let output = Command::new("git")
            .arg("-C")
            .arg(workspace)
            .args(["rev-parse", "--show-toplevel"])
            .env("GIT_TERMINAL_PROMPT", "0")
            .output()
            .await
            .ok()?;
        if !output.status.success() {
            return None;
        }
        let root = String::from_utf8_lossy(&output.stdout).trim().to_string();
        if root.is_empty() {
            None
        } else {
            Some(PathBuf::from(root))
        }
    }

    async fn git(&self, root: &Path, args: &[&str]) -> AppResult<String> {
        match self.git_allow_failure(root, args).await? {
            Ok(stdout) => Ok(stdout),
            Err(stderr) => {
                tracing::warn!(
                    "git worktree 命令失败：{}",
                    crate::adapters::truncate_text(stderr.trim(), 300)
                );
                Err(AppError::internal("git 命令执行失败，任务 worktree 不可用"))
            }
        }
    }

    /// 执行 git，失败时把 stderr 返回给调用方（用于区分合并冲突）。
    async fn git_allow_failure(&self, root: &Path, args: &[&str]) -> AppResult<Result<String, String>> {
        let mut command = Command::new("git");
        command
            .arg("-C")
            .arg(root)
            .args(args)
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_AUTHOR_NAME", "Moon")
            .env("GIT_AUTHOR_EMAIL", "moon@localhost")
            .env("GIT_COMMITTER_NAME", "Moon")
            .env("GIT_COMMITTER_EMAIL", "moon@localhost");
        let output = command
            .output()
            .await
            .map_err(|error| AppError::with_source(ErrorCode::InternalError, "无法执行 git", error))?;
        if output.status.success() {
            Ok(Ok(String::from_utf8_lossy(&output.stdout).into_owned()))
        } else {
            // merge 冲突的说明可能写在 stdout（Auto-merging / CONFLICT），
            // 失败文本合并两路输出，供调用方区分冲突与其它错误。
            let stdout = String::from_utf8_lossy(&output.stdout);
            let stderr = String::from_utf8_lossy(&output.stderr);
            Ok(Err(format!("{stdout}{stderr}")))
        }
    }
}

/// 删除 worktree 后自下而上清理空目录，避免数据目录里留下空壳。
///
/// 只清理 `base` 之下的目录，不越过 `base`（worktrees 根），
/// 避免误删数据目录或更上层的空目录。
fn remove_empty_parent_dirs(base: &Path, path: &Path) {
    let Some(mut current) = path.parent() else {
        return;
    };
    if !current.starts_with(base) {
        return;
    }
    while current != base {
        match std::fs::read_dir(current) {
            Ok(mut entries) => {
                if entries.next().is_some() {
                    return;
                }
            }
            Err(_) => return,
        }
        let _ = std::fs::remove_dir(current);
        match current.parent() {
            Some(parent) if parent.starts_with(base) => current = parent,
            _ => return,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command as StdCommand;

    fn run_git(dir: &Path, args: &[&str]) {
        let status = StdCommand::new("git")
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

    fn git_stdout(dir: &Path, args: &[&str]) -> String {
        let output = StdCommand::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .output()
            .expect("git 应可执行");
        assert!(output.status.success(), "git {args:?} 失败");
        String::from_utf8_lossy(&output.stdout).into_owned()
    }

    fn init_repo(dir: &Path) {
        run_git(dir, &["init", "-q"]);
        run_git(dir, &["config", "core.autocrlf", "false"]);
        std::fs::write(dir.join("app.txt"), "base\n").unwrap();
        run_git(dir, &["add", "-A"]);
        run_git(dir, &["commit", "-qm", "init"]);
    }

    #[tokio::test]
    async fn create_reuses_existing_worktree_without_touching_main() {
        let temp = tempfile::tempdir().unwrap();
        let repo = temp.path().join("repo");
        std::fs::create_dir(&repo).unwrap();
        init_repo(&repo);
        let service = WorktreeService::new(temp.path().join("data"));

        let head_before = git_stdout(&repo, &["rev-parse", "HEAD"]);
        let status_before = git_stdout(&repo, &["status", "--porcelain"]);

        let first = service.create_or_reuse(&repo, 1).await.unwrap();
        assert!(first.created);
        assert_eq!(first.branch, "moon/task-1");
        assert!(Path::new(&first.path).is_dir());

        let second = service.create_or_reuse(&repo, 1).await.unwrap();
        assert!(!second.created);
        assert_eq!(second.path, first.path);

        assert_eq!(git_stdout(&repo, &["rev-parse", "HEAD"]), head_before);
        assert_eq!(git_stdout(&repo, &["status", "--porcelain"]), status_before);
    }

    #[tokio::test]
    async fn worktrees_are_isolated_between_tasks() {
        let temp = tempfile::tempdir().unwrap();
        let repo = temp.path().join("repo");
        std::fs::create_dir(&repo).unwrap();
        init_repo(&repo);
        let service = WorktreeService::new(temp.path().join("data"));

        let one = service.create_or_reuse(&repo, 1).await.unwrap();
        let two = service.create_or_reuse(&repo, 2).await.unwrap();
        std::fs::write(Path::new(&one.path).join("only-one.txt"), "1\n").unwrap();

        assert!(!Path::new(&two.path).join("only-one.txt").exists());
        assert!(!repo.join("only-one.txt").exists());
    }

    #[tokio::test]
    async fn merge_brings_commits_and_conflict_keeps_main_clean() {
        let temp = tempfile::tempdir().unwrap();
        let repo = temp.path().join("repo");
        std::fs::create_dir(&repo).unwrap();
        init_repo(&repo);
        let service = WorktreeService::new(temp.path().join("data"));

        let info = service.create_or_reuse(&repo, 7).await.unwrap();
        let worktree = PathBuf::from(&info.path);
        std::fs::write(worktree.join("app.txt"), "feature\n").unwrap();
        run_git(&worktree, &["add", "-A"]);
        run_git(&worktree, &["commit", "-qm", "feature"]);

        let merged = service.merge(&repo, 7).await.unwrap();
        assert_eq!(merged, MergeOutcome::Merged);
        assert_eq!(std::fs::read_to_string(repo.join("app.txt")).unwrap(), "feature\n");

        // 冲突：主分支与任务分支同时改同一文件 → 返回 Conflict 且主分支 HEAD 不变。
        let info = service.create_or_reuse(&repo, 8).await.unwrap();
        let branch_worktree = PathBuf::from(&info.path);
        std::fs::write(branch_worktree.join("app.txt"), "task\n").unwrap();
        run_git(&branch_worktree, &["add", "-A"]);
        run_git(&branch_worktree, &["commit", "-qm", "task change"]);
        std::fs::write(repo.join("app.txt"), "main\n").unwrap();
        run_git(&repo, &["add", "-A"]);
        run_git(&repo, &["commit", "-qm", "main change"]);
        let head_before = git_stdout(&repo, &["rev-parse", "HEAD"]);

        let conflict = service.merge(&repo, 8).await.unwrap();
        assert_eq!(conflict, MergeOutcome::Conflict);
        assert_eq!(git_stdout(&repo, &["rev-parse", "HEAD"]), head_before);
        assert_eq!(git_stdout(&repo, &["status", "--porcelain"]), "");
        assert_eq!(std::fs::read_to_string(repo.join("app.txt")).unwrap(), "main\n");
    }

    #[tokio::test]
    async fn merge_rejects_dirty_main_worktree() {
        let temp = tempfile::tempdir().unwrap();
        let repo = temp.path().join("repo");
        std::fs::create_dir(&repo).unwrap();
        init_repo(&repo);
        let service = WorktreeService::new(temp.path().join("data"));
        service.create_or_reuse(&repo, 3).await.unwrap();
        std::fs::write(repo.join("dirty.txt"), "dirty\n").unwrap();

        let error = service.merge(&repo, 3).await.unwrap_err();
        assert!(error.message.contains("未提交"));
    }

    #[tokio::test]
    async fn remove_cleans_worktree_and_branch_but_keeps_main() {
        let temp = tempfile::tempdir().unwrap();
        let repo = temp.path().join("repo");
        std::fs::create_dir(&repo).unwrap();
        init_repo(&repo);
        let service = WorktreeService::new(temp.path().join("data"));
        let info = service.create_or_reuse(&repo, 4).await.unwrap();
        std::fs::write(Path::new(&info.path).join("leftover.txt"), "x\n").unwrap();

        service.remove(&repo, 4).await.unwrap();
        assert!(!Path::new(&info.path).exists());
        assert!(!git_stdout(&repo, &["branch", "--list", "moon/task-4"]).contains("moon/task-4"));
        assert!(repo.join("app.txt").exists());

        // 幂等：再次清理不报错。
        service.remove(&repo, 4).await.unwrap();
    }

    #[tokio::test]
    async fn remove_isolates_unregistered_leftover_instead_of_failing() {
        let temp = tempfile::tempdir().unwrap();
        let repo = temp.path().join("repo");
        std::fs::create_dir(&repo).unwrap();
        init_repo(&repo);
        let data_dir = temp.path().join("data");
        let service = WorktreeService::new(data_dir.clone());
        let leftover = service.path_for(9);
        std::fs::create_dir_all(&leftover).unwrap();
        std::fs::write(leftover.join("user-notes.txt"), "keep me\n").unwrap();

        service.remove(&repo, 9).await.unwrap();

        assert!(!leftover.exists(), "残留 worktree 目录应移走");
        let mut orphans = std::fs::read_dir(data_dir.join("worktrees").join(".orphan"))
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect::<Vec<_>>();
        assert_eq!(orphans.len(), 1);
        let orphan = orphans.pop().unwrap();
        assert_eq!(
            std::fs::read_to_string(orphan.join("user-notes.txt")).unwrap(),
            "keep me\n",
            "隔离目录应保留文件，不删除用户数据"
        );
        assert!(data_dir.is_dir(), "清理不应越过数据目录删除上层目录");
        assert!(repo.join("app.txt").exists());
        // 未注册目录不涉及分支，清理仍是幂等的。
        service.remove(&repo, 9).await.unwrap();
    }

    #[tokio::test]
    async fn is_registered_reports_registration_state() {
        let temp = tempfile::tempdir().unwrap();
        let repo = temp.path().join("repo");
        std::fs::create_dir(&repo).unwrap();
        init_repo(&repo);
        let service = WorktreeService::new(temp.path().join("data"));

        assert!(!service.is_registered(&repo, 10).await.unwrap());
        let info = service.create_or_reuse(&repo, 10).await.unwrap();
        assert!(service.is_registered(&repo, 10).await.unwrap());
        run_git(&repo, &["worktree", "remove", "--force", &info.path]);
        assert!(
            !service.is_registered(&repo, 10).await.unwrap(),
            "注册移除后应视为未注册，运行层据此降级"
        );

        let plain = temp.path().join("plain");
        std::fs::create_dir(&plain).unwrap();
        assert!(service.is_registered(&plain, 10).await.is_err());
    }

    #[tokio::test]
    async fn non_git_workspace_is_rejected() {
        let temp = tempfile::tempdir().unwrap();
        let plain = temp.path().join("plain");
        std::fs::create_dir(&plain).unwrap();
        let service = WorktreeService::new(temp.path().join("data"));

        let error = service.create_or_reuse(&plain, 5).await.unwrap_err();
        assert!(error.message.contains("不是 Git 仓库"));
    }

    #[tokio::test]
    async fn status_reports_dirty_worktree() {
        let temp = tempfile::tempdir().unwrap();
        let repo = temp.path().join("repo");
        std::fs::create_dir(&repo).unwrap();
        init_repo(&repo);
        let service = WorktreeService::new(temp.path().join("data"));
        let info = service.create_or_reuse(&repo, 6).await.unwrap();

        let clean = service.status(&repo, 6).await.unwrap();
        assert!(clean.exists);
        assert!(!clean.dirty);

        std::fs::write(Path::new(&info.path).join("app.txt"), "dirty\n").unwrap();
        let dirty = service.status(&repo, 6).await.unwrap();
        assert!(dirty.exists);
        assert!(dirty.dirty);
        assert_eq!(dirty.branch, "moon/task-6");
    }
}
