//! Git 工作区检查点：运行前后用独立 index 与隐藏 ref 保存快照，
//! 并提供运行改动 diff 与按运行回退。
//!
//! 约束：所有 git 调用都使用 `-C <仓库根>` 与独立 `GIT_INDEX_FILE`，
//! 不执行 `git add`/`stash`/`reset`/`checkout <branch>` 等会改动用户
//! HEAD 或暂存区的命令；检查点 ref 位于 `refs/moon/checkpoints/`。

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use crate::domain::run::RunChangeFile;
use crate::error::{AppError, AppResult, ErrorCode};

/// 隐藏 ref 前缀：不出现在分支列表，也不被常规历史浏览展示。
const CHECKPOINT_REF_PREFIX: &str = "refs/moon/checkpoints";

/// 检查点服务：持有数据目录，所有临时 index 与锁文件都落在其下。
#[derive(Debug, Clone)]
pub struct CheckpointService {
    data_dir: PathBuf,
}

impl CheckpointService {
    pub fn new(data_dir: PathBuf) -> Self {
        Self { data_dir }
    }

    /// 工作区所在 Git 仓库根；非 Git 目录或 git 不可用时返回 `None`。
    pub async fn repo_root(&self, workspace: &Path) -> Option<PathBuf> {
        let output = crate::process::command("git")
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

    /// 生成一次快照并写入隐藏 ref，返回 commit SHA。
    ///
    /// `parent` 为空表示运行前快照；运行后快照传入运行前 SHA，形成可追溯链。
    pub async fn snapshot(
        &self,
        workspace: &Path,
        run_id: i64,
        phase: &str,
        parent: Option<&str>,
    ) -> AppResult<String> {
        let root = self.require_repo(workspace).await?;
        let index_dir = self.data_dir.join("checkpoints");
        tokio::fs::create_dir_all(&index_dir)
            .await
            .map_err(|error| AppError::with_source(ErrorCode::InternalError, "无法创建检查点目录", error))?;
        let index_file = index_dir.join(format!("{run_id}-{phase}.index"));
        // 同一运行同阶段重试时必须从空 index 重新构建，避免带入旧条目。
        let _ = tokio::fs::remove_file(&index_file).await;

        let outcome: AppResult<String> = async {
            let index_env = [("GIT_INDEX_FILE", index_file.as_os_str())];
            self.git_with_env(&root, &["add", "-A"], &index_env).await?;
            let tree = self
                .git_with_env(&root, &["write-tree"], &index_env)
                .await?
                .trim()
                .to_string();

            let mut args = vec!["commit-tree", tree.as_str()];
            if let Some(parent) = parent {
                args.push("-p");
                args.push(parent);
            }
            args.push("-m");
            let message = format!("moon checkpoint run={run_id} phase={phase}");
            args.push(message.as_str());
            let commit = self
                .git_with_env(&root, &args, &index_env)
                .await?
                .trim()
                .to_string();

            let ref_name = format!("{CHECKPOINT_REF_PREFIX}/{run_id}/{phase}");
            self.git(&root, &["update-ref", &ref_name, &commit]).await?;
            Ok(commit)
        }
        .await;

        // 临时 index 只在建树时使用；失败路径也要清理，否则失败运行会逐个堆积。
        let _ = tokio::fs::remove_file(&index_file).await;
        outcome
    }

    /// 两个快照之间的文件改动；重命名按删除 + 新增呈现。
    ///
    /// `-z` 输出原始字节路径，避免中文等非 ASCII 路径被转义成八进制串；
    /// `--no-renames` 让重命名稳定呈现为 D + A，与 `RunChangeFile` 契约一致。
    pub async fn diff(
        &self,
        workspace: &Path,
        before: &str,
        after: &str,
    ) -> AppResult<Vec<RunChangeFile>> {
        let root = self.require_repo(workspace).await?;
        let name_status = self
            .git_bytes(
                &root,
                &["diff", "--name-status", "-z", "--no-renames", before, after],
            )
            .await?;
        let numstat = self
            .git_bytes(
                &root,
                &["diff", "--numstat", "-z", "--no-renames", before, after],
            )
            .await?;

        let mut stats: Vec<(Vec<u8>, Option<i64>, Option<i64>, bool)> = Vec::new();
        for chunk in numstat.split(|byte| *byte == 0) {
            if chunk.is_empty() {
                continue;
            }
            let mut parts = chunk.splitn(3, |byte| *byte == b'\t');
            let (Some(insertions), Some(deletions), Some(path)) =
                (parts.next(), parts.next(), parts.next())
            else {
                continue;
            };
            let binary = insertions == b"-" || deletions == b"-";
            let parse = |value: &[u8]| {
                std::str::from_utf8(value)
                    .ok()
                    .and_then(|text| text.parse::<i64>().ok())
            };
            stats.push((
                path.to_vec(),
                if binary { None } else { parse(insertions) },
                if binary { None } else { parse(deletions) },
                binary,
            ));
        }

        let mut files = Vec::new();
        let mut fields = name_status
            .split(|byte| *byte == 0)
            .filter(|field| !field.is_empty());
        while let (Some(status), Some(path)) = (fields.next(), fields.next()) {
            let status = status
                .first()
                .map(|byte| (*byte as char).to_string())
                .unwrap_or_else(|| "M".to_string());
            let (insertions, deletions, binary) = stats
                .iter()
                .find(|(candidate, ..)| candidate.as_slice() == path)
                .map(|(_, insertions, deletions, binary)| {
                    (*insertions, *deletions, *binary)
                })
                .unwrap_or((None, None, false));
            let path_text = String::from_utf8_lossy(path).into_owned();
            let size = if matches!(status.as_str(), "A" | "M") {
                tokio::fs::metadata(root.join(&path_text))
                    .await
                    .ok()
                    .filter(|metadata| metadata.is_file())
                    .map(|metadata| metadata.len())
            } else {
                None
            };
            files.push(RunChangeFile {
                path: path_text,
                status,
                insertions,
                deletions,
                binary,
                size,
            });
        }
        Ok(files)
    }

    /// 把工作区回退到 `before` 快照：还原修改/删除的文件，删除该运行新增的文件。
    ///
    /// 只处理 `before..after` 之间发生的路径，运行之外的未跟踪文件不受影响。
    pub async fn revert(
        &self,
        workspace: &Path,
        before: &str,
        after: &str,
    ) -> AppResult<Vec<String>> {
        let root = self.require_repo(workspace).await?;
        let files = self.diff(&root, before, after).await?;
        let restore: Vec<&str> = files
            .iter()
            .filter(|file| file.status != "A")
            .map(|file| file.path.as_str())
            .collect();
        let remove: Vec<&str> = files
            .iter()
            .filter(|file| file.status == "A")
            .map(|file| file.path.as_str())
            .collect();

        // 先删除运行新增的文件，再还原其余路径。Windows 大小写不敏感文件系统上
        // `Readme.md` → `README.md` 这类重命名会让 A/D 两条路径指向同一目录项：
        // 若先还原再删除，刚写回的 D 文件会被随后的 A 删除一并抹掉。
        for path in &remove {
            let target = root.join(path);
            // 防御性校验：git 输出的相对路径不得越出仓库根。
            if !target.starts_with(&root) {
                return Err(AppError::internal(format!("拒绝删除越界路径：{path}")));
            }
            if let Err(error) = tokio::fs::remove_file(&target).await {
                if error.kind() != std::io::ErrorKind::NotFound {
                    return Err(AppError::with_source(
                        ErrorCode::InternalError,
                        format!("无法删除新增文件：{path}"),
                        error,
                    ));
                }
            }
            remove_empty_parent_dirs(&root.join(path));
        }

        if !restore.is_empty() {
            let index_dir = self.data_dir.join("checkpoints");
            tokio::fs::create_dir_all(&index_dir)
                .await
                .map_err(|error| AppError::with_source(ErrorCode::InternalError, "无法创建检查点目录", error))?;
            let index_file = index_dir.join(format!("revert-{}.index", unique_suffix()));
            let _ = tokio::fs::remove_file(&index_file).await;
            let index_env = [("GIT_INDEX_FILE", index_file.as_os_str())];
            self.git_with_env(&root, &["read-tree", before], &index_env)
                .await?;
            let mut args = vec!["checkout-index", "-f", "--"];
            args.extend(restore.iter().copied());
            self.git_with_env(&root, &args, &index_env).await?;
            let _ = tokio::fs::remove_file(&index_file).await;
        }

        let mut touched: Vec<String> = restore.iter().map(|path| path.to_string()).collect();
        touched.extend(remove.iter().map(|path| path.to_string()));
        Ok(touched)
    }

    async fn require_repo(&self, workspace: &Path) -> AppResult<PathBuf> {
        self.repo_root(workspace)
            .await
            .ok_or_else(|| AppError::constraint("工作区不是 Git 仓库，检查点不可用"))
    }

    async fn git(&self, root: &Path, args: &[&str]) -> AppResult<String> {
        let bytes = self.git_bytes(root, args).await?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }

    async fn git_bytes(&self, root: &Path, args: &[&str]) -> AppResult<Vec<u8>> {
        self.git_bytes_with_env(root, args, &[]).await
    }

    async fn git_with_env(
        &self,
        root: &Path,
        args: &[&str],
        envs: &[(&str, &OsStr)],
    ) -> AppResult<String> {
        let bytes = self.git_bytes_with_env(root, args, envs).await?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }

    async fn git_bytes_with_env(
        &self,
        root: &Path,
        args: &[&str],
        envs: &[(&str, &OsStr)],
    ) -> AppResult<Vec<u8>> {
        let mut command = crate::process::command("git");
        command
            .arg("-C")
            .arg(root)
            .args(args)
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_AUTHOR_NAME", "Moon")
            .env("GIT_AUTHOR_EMAIL", "moon@localhost")
            .env("GIT_COMMITTER_NAME", "Moon")
            .env("GIT_COMMITTER_EMAIL", "moon@localhost");
        for (key, value) in envs {
            command.env(key, value);
        }
        let output = command.output().await.map_err(|error| {
            AppError::with_source(ErrorCode::InternalError, "无法执行 git", error)
        })?;
        if !output.status.success() {
            // stderr 只进日志：对外保持稳定文案，避免泄露仓库内部路径与 git 细节。
            let stderr = String::from_utf8_lossy(&output.stderr);
            tracing::warn!(
                git_status = ?output.status.code(),
                "git 检查点命令失败：{}",
                crate::adapters::truncate_text(stderr.trim(), 300)
            );
            return Err(AppError::internal("git 命令执行失败，检查点不可用"));
        }
        Ok(output.stdout)
    }
}

/// 删除文件后自下而上清理空目录，避免回退后留下空壳。
fn remove_empty_parent_dirs(path: &Path) {
    let Some(mut current) = path.parent() else {
        return;
    };
    while let Some(parent) = current.parent() {
        match std::fs::read_dir(current) {
            Ok(mut entries) => {
                if entries.next().is_some() {
                    return;
                }
            }
            Err(_) => return,
        }
        let _ = std::fs::remove_dir(current);
        current = parent;
    }
}

fn unique_suffix() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or_default()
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

    fn init_repo(dir: &Path) {
        run_git(dir, &["init", "-q"]);
        // 固定换行策略，避免 Windows 上 autocrlf 把断言变成 CRLF。
        run_git(dir, &["config", "core.autocrlf", "false"]);
        std::fs::write(dir.join("a.txt"), "one\n").unwrap();
        std::fs::write(dir.join("c.txt"), "keep\n").unwrap();
        std::fs::write(dir.join("old.txt"), "rename me\n").unwrap();
        run_git(dir, &["add", "-A"]);
        run_git(dir, &["commit", "-qm", "init"]);
    }

    #[tokio::test]
    async fn snapshot_and_diff_track_modify_add_delete() {
        let temp = tempfile::tempdir().unwrap();
        let repo = temp.path().join("repo");
        std::fs::create_dir(&repo).unwrap();
        init_repo(&repo);
        let service = CheckpointService::new(temp.path().join("data"));

        let before = service.snapshot(&repo, 1, "before", None).await.unwrap();

        std::fs::write(repo.join("a.txt"), "one\ntwo\n").unwrap();
        std::fs::write(repo.join("b.txt"), "new\n").unwrap();
        // 二进制文件：numstat 输出 `-`，断言行数为 null 且标记为 binary。
        std::fs::write(repo.join("b.bin"), [0u8, 1, 2, 3]).unwrap();
        std::fs::remove_file(repo.join("c.txt")).unwrap();
        // 重命名呈现为 D + A，路径按原始字节解析（中文名不被转义）。
        std::fs::rename(repo.join("old.txt"), repo.join("中文-新.txt")).unwrap();

        let after = service
            .snapshot(&repo, 1, "after", Some(&before))
            .await
            .unwrap();
        let files = service.diff(&repo, &before, &after).await.unwrap();

        let by_path = |path: &str| files.iter().find(|file| file.path == path).unwrap();
        let a = by_path("a.txt");
        assert_eq!(a.status, "M");
        assert_eq!(a.insertions, Some(1));
        assert_eq!(a.deletions, Some(0));
        let b = by_path("b.txt");
        assert_eq!(b.status, "A");
        assert_eq!(b.insertions, Some(1));
        let c = by_path("c.txt");
        assert_eq!(c.status, "D");
        let bin = by_path("b.bin");
        assert_eq!(bin.status, "A");
        assert!(bin.binary, "二进制文件应标记 binary");
        assert_eq!(bin.insertions, None);
        assert_eq!(bin.deletions, None);
        assert_eq!(by_path("old.txt").status, "D");
        assert_eq!(by_path("中文-新.txt").status, "A");
        assert!(
            files.iter().all(|file| ["A", "M", "D"].contains(&file.status.as_str())),
            "diff 只应产生 A/M/D：{files:?}"
        );
        assert!(!a.binary && !b.binary && !c.binary);

        // 快照用完的临时 index 不留在数据目录。
        assert!(!temp.path().join("data/checkpoints/1-before.index").exists());
        assert!(!temp.path().join("data/checkpoints/1-after.index").exists());
    }

    #[tokio::test]
    async fn snapshot_does_not_touch_user_index_or_head() {
        let temp = tempfile::tempdir().unwrap();
        let repo = temp.path().join("repo");
        std::fs::create_dir(&repo).unwrap();
        init_repo(&repo);
        let service = CheckpointService::new(temp.path().join("data"));

        std::fs::write(repo.join("a.txt"), "staged\n").unwrap();
        run_git(&repo, &["add", "a.txt"]);
        std::fs::write(repo.join("c.txt"), "unstaged\n").unwrap();

        let status_before = std::process::Command::new("git")
            .arg("-C")
            .arg(&repo)
            .args(["status", "--porcelain"])
            .output()
            .unwrap();
        let head_before = std::process::Command::new("git")
            .arg("-C")
            .arg(&repo)
            .args(["rev-parse", "HEAD"])
            .output()
            .unwrap();

        let _ = service.snapshot(&repo, 2, "before", None).await.unwrap();

        let status_after = std::process::Command::new("git")
            .arg("-C")
            .arg(&repo)
            .args(["status", "--porcelain"])
            .output()
            .unwrap();
        let head_after = std::process::Command::new("git")
            .arg("-C")
            .arg(&repo)
            .args(["rev-parse", "HEAD"])
            .output()
            .unwrap();

        assert_eq!(status_before.stdout, status_after.stdout, "用户暂存区被改动");
        assert_eq!(head_before.stdout, head_after.stdout, "用户 HEAD 被改动");
    }

    #[tokio::test]
    async fn revert_restores_files_and_removes_new() {
        let temp = tempfile::tempdir().unwrap();
        let repo = temp.path().join("repo");
        std::fs::create_dir(&repo).unwrap();
        init_repo(&repo);
        let service = CheckpointService::new(temp.path().join("data"));

        let before = service.snapshot(&repo, 3, "before", None).await.unwrap();
        std::fs::write(repo.join("a.txt"), "changed\n").unwrap();
        std::fs::create_dir(repo.join("nested")).unwrap();
        std::fs::write(repo.join("nested/b.txt"), "new\n").unwrap();
        std::fs::remove_file(repo.join("c.txt")).unwrap();
        std::fs::rename(repo.join("old.txt"), repo.join("中文-新.txt")).unwrap();
        let after = service.snapshot(&repo, 3, "after", Some(&before)).await.unwrap();

        let touched = service.revert(&repo, &before, &after).await.unwrap();

        assert_eq!(
            std::fs::read_to_string(repo.join("a.txt")).unwrap(),
            "one\n",
            "修改的文件应还原"
        );
        assert!(repo.join("c.txt").exists(), "删除的文件应还原");
        assert!(!repo.join("nested/b.txt").exists(), "新增文件应删除");
        assert_eq!(
            std::fs::read_to_string(repo.join("old.txt")).unwrap(),
            "rename me\n",
            "重命名的原文件应还原"
        );
        assert!(!repo.join("中文-新.txt").exists(), "重命名后的文件应删除");
        assert!(touched.contains(&"a.txt".to_string()));
        assert!(touched.contains(&"nested/b.txt".to_string()));
        assert!(touched.contains(&"中文-新.txt".to_string()));

        let head = std::process::Command::new("git")
            .arg("-C")
            .arg(&repo)
            .args(["rev-parse", "HEAD"])
            .output()
            .unwrap();
        let head_text = String::from_utf8_lossy(&head.stdout);
        let log = std::process::Command::new("git")
            .arg("-C")
            .arg(&repo)
            .args(["log", "--oneline", "-1"])
            .output()
            .unwrap();
        assert!(
            String::from_utf8_lossy(&log.stdout).contains("init"),
            "回退不应产生提交；HEAD={head_text}"
        );
    }

    #[tokio::test]
    async fn revert_restores_case_only_rename() {
        let temp = tempfile::tempdir().unwrap();
        let repo = temp.path().join("repo");
        std::fs::create_dir(&repo).unwrap();
        init_repo(&repo);
        let service = CheckpointService::new(temp.path().join("data"));

        std::fs::write(repo.join("Readme.md"), "case\n").unwrap();
        let before = service.snapshot(&repo, 5, "before", None).await.unwrap();

        // 两步改名兼容 Windows 大小写不敏感文件系统。
        std::fs::rename(repo.join("Readme.md"), repo.join("readme.tmp")).unwrap();
        std::fs::rename(repo.join("readme.tmp"), repo.join("README.md")).unwrap();
        let after = service
            .snapshot(&repo, 5, "after", Some(&before))
            .await
            .unwrap();

        let files = service.diff(&repo, &before, &after).await.unwrap();
        let status = |path: &str| {
            files
                .iter()
                .find(|file| file.path == path)
                .unwrap_or_else(|| panic!("缺少 {path}：{files:?}"))
                .status
                .clone()
        };
        assert_eq!(status("Readme.md"), "D");
        assert_eq!(status("README.md"), "A");

        service.revert(&repo, &before, &after).await.unwrap();

        // 大小写不敏感文件系统上两者是同一目录项，必须按真实文件名断言：
        // 先删 A 再还原 D，结束后只应存在 before 中的写法与内容。
        let names: std::collections::BTreeSet<String> = std::fs::read_dir(&repo)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert!(names.contains("Readme.md"), "还原后应存在 Readme.md：{names:?}");
        assert!(!names.contains("README.md"), "新增写法应被删除：{names:?}");
        assert_eq!(
            std::fs::read_to_string(repo.join("Readme.md")).unwrap(),
            "case\n"
        );
    }

    #[tokio::test]
    async fn non_git_workspace_is_unavailable() {
        let temp = tempfile::tempdir().unwrap();
        let service = CheckpointService::new(temp.path().join("data"));
        let workspace = temp.path().join("plain");
        std::fs::create_dir(&workspace).unwrap();

        assert!(service.repo_root(&workspace).await.is_none());
        assert!(service.snapshot(&workspace, 4, "before", None).await.is_err());
    }
}
