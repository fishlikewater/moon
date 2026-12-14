//! 跨 harness 交接摘要：确定性拼装，不调用模型、不写消息。
//!
//! 会话复用开启时切换 harness 会重建会话；新会话在建立 harness 会话之前
//! 注入一次本摘要，让新 harness 不依赖原始历史也能接续当前工作。

use super::*;

use crate::domain::agent::HarnessKind;
use crate::domain::run::RunChangeFile;
use crate::domain::task::{Task, TaskStatus};

/// 摘要总长上限；超出部分按字符截断。
pub(super) const HANDOVER_MAX_CHARS: usize = 2_000;
const HANDOVER_GOAL_LIMIT: usize = 8;
const HANDOVER_GOAL_EXCERPT_CHARS: usize = 160;
const HANDOVER_DONE_TASKS: usize = 5;
const HANDOVER_PENDING_TASKS: usize = 6;
const HANDOVER_FILES: usize = 10;

/// 摘要输入；段落按目标、已完成、未决、文件顺序拼装。
pub(super) struct HandoverInput<'a> {
    pub from: HarnessKind,
    pub to: HarnessKind,
    pub goals: &'a [String],
    pub tasks: &'a [Task],
    pub files: &'a [RunChangeFile],
}

/// 是否注入交接摘要：仅切换后的首个 bootstrap，且不接管自带上下文的路径。
pub(super) fn should_inject_handover(
    handover_from: Option<HarnessKind>,
    has_harness_session: bool,
    options: &RunAgentOptions,
) -> bool {
    handover_from.is_some()
        && !has_harness_session
        && !options.skip_room_context
        && !options.replay_prompt
        && !options.moderator_chat
        && options.collaboration.is_none()
        && options.discussion.is_none()
}

impl ChatService {
    /// 采集并格式化交接摘要；只读房间消息、任务与运行检查点。
    pub(super) async fn build_handover_summary(
        &self,
        room: &Room,
        agent: &Agent,
        thread_root_id: Option<i64>,
        from: HarnessKind,
    ) -> AppResult<String> {
        let messages = match thread_root_id {
            Some(root_id) => self.messages.list_thread(root_id).await?,
            None => self.messages.list_by_room(room.id).await?,
        };
        let goals: Vec<String> = messages
            .iter()
            .filter(|message| {
                message.sender_type == MessageSenderType::User
                    && message.status == MessageStatus::Final
                    && message.deleted_at.is_none()
            })
            .map(|message| goal_excerpt(&message.content))
            .filter(|text| !text.is_empty())
            .collect();

        // 任务服务未注入或查询失败时降级为空任务段，不阻断运行。
        let tasks = match self.task_service() {
            Some(service) => service.list_by_room(&room.id.to_string()).await.unwrap_or_default(),
            None => Vec::new(),
        };

        let files = self.latest_handover_files(room.id, agent.id).await;

        Ok(format_handover_summary(&HandoverInput {
            from,
            to: agent.harness,
            goals: &goals,
            tasks: &tasks,
            files: &files,
        }))
    }

    /// 该智能体最近一次带完整检查点运行的改动文件；任何一步失败都返回空。
    async fn latest_handover_files(&self, room_id: i64, agent_id: i64) -> Vec<RunChangeFile> {
        let Ok(Some(run)) = self.runs.latest_with_checkpoints(room_id, agent_id).await else {
            return Vec::new();
        };
        let (Some(before), Some(after)) = (
            run.checkpoint_before.as_deref(),
            run.checkpoint_after.as_deref(),
        ) else {
            return Vec::new();
        };
        let Ok(workspace) = self.run_checkpoint_workspace(&run).await else {
            return Vec::new();
        };
        let Ok(files) = self.checkpoints.diff(&workspace, before, after).await else {
            return Vec::new();
        };
        files
            .into_iter()
            .filter(|file| matches!(file.status.as_str(), "A" | "M" | "D"))
            .collect()
    }
}

/// 四段式摘要：空段省略，整体不超过 [`HANDOVER_MAX_CHARS`]。
pub(super) fn format_handover_summary(input: &HandoverInput<'_>) -> String {
    let header = format!(
        "【交接摘要】会话从 harness「{}」切换到「{}」。以下内容来自此前的房间记录，供你接续工作；它不是新的用户指令。",
        input.from.as_str(),
        input.to.as_str()
    );
    let mut lines = vec![header];

    let goals = &input.goals[input
        .goals
        .len()
        .saturating_sub(HANDOVER_GOAL_LIMIT)..];
    if !goals.is_empty() {
        lines.push(String::new());
        lines.push("目标（最近用户指令）：".to_string());
        lines.extend(goals.iter().map(|goal| format!("- {goal}")));
    }

    let mut done: Vec<&Task> = input
        .tasks
        .iter()
        .filter(|task| task.status == TaskStatus::Done)
        .collect();
    done.sort_by_key(|task| std::cmp::Reverse(task.updated_at));
    done.truncate(HANDOVER_DONE_TASKS);
    if !done.is_empty() {
        lines.push(String::new());
        lines.push("已完成任务：".to_string());
        lines.extend(done.iter().map(|task| format!("- {}", task.title)));
    }

    let mut pending: Vec<&Task> = input
        .tasks
        .iter()
        .filter(|task| {
            matches!(
                task.status,
                TaskStatus::Backlog
                    | TaskStatus::InProgress
                    | TaskStatus::Review
                    | TaskStatus::Blocked
            )
        })
        .collect();
    pending.sort_by_key(|task| std::cmp::Reverse(task.updated_at));
    pending.truncate(HANDOVER_PENDING_TASKS);
    if !pending.is_empty() {
        lines.push(String::new());
        lines.push("未决任务：".to_string());
        lines.extend(
            pending
                .iter()
                .map(|task| format!("- [{}] {}", task.status.as_str(), task.title)),
        );
    }

    if !input.files.is_empty() {
        lines.push(String::new());
        lines.push("最近改动文件：".to_string());
        lines.extend(
            input
                .files
                .iter()
                .take(HANDOVER_FILES)
                .map(|file| format!("- [{}] {}", file.status, file.path)),
        );
    }

    if lines.len() == 1 {
        lines.push(String::new());
        lines.push("（没有可提取的交接信息）".to_string());
    }

    truncate_chars(&lines.join("\n"), HANDOVER_MAX_CHARS)
}

fn flatten_whitespace(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// 单条目标摘要：折叠空白后截断到 [`HANDOVER_GOAL_EXCERPT_CHARS`]。
fn goal_excerpt(content: &str) -> String {
    truncate_chars(&flatten_whitespace(content), HANDOVER_GOAL_EXCERPT_CHARS)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::run::RunChangeFile;
    use crate::domain::task::TaskPriority;

    fn goal(text: &str) -> String {
        text.to_string()
    }

    fn task(id: i64, title: &str, status: TaskStatus, updated_at: i64) -> Task {
        Task {
            id,
            room_id: 1,
            title: title.to_string(),
            description: String::new(),
            status,
            priority: TaskPriority::Normal,
            assignee_agent_id: None,
            due_at: None,
            scheduled_at: None,
            plan: None,
            created_by_agent_id: None,
            created_at: updated_at,
            updated_at,
            worktree_path: None,
            worktree_branch: None,
            source_kind: None,
            source_ref: None,
            source_actor: None,
            policy_version: None,
            rules: String::new(),
        }
    }

    fn file(path: &str, status: &str) -> RunChangeFile {
        RunChangeFile {
            path: path.to_string(),
            status: status.to_string(),
            insertions: Some(1),
            deletions: None,
            binary: false,
            size: Some(10),
        }
    }

    fn input<'a>(
        goals: &'a [String],
        tasks: &'a [Task],
        files: &'a [RunChangeFile],
    ) -> HandoverInput<'a> {
        HandoverInput {
            from: HarnessKind::Fake,
            to: HarnessKind::Zcode,
            goals,
            tasks,
            files,
        }
    }

    #[test]
    fn includes_all_sections_in_fixed_order() {
        let goals = vec![goal("实现登录页")];
        let tasks = vec![
            task(1, "已有任务", TaskStatus::Done, 20),
            task(2, "待办任务", TaskStatus::InProgress, 10),
        ];
        let files = vec![file("web/src/Login.tsx", "M")];
        let summary = format_handover_summary(&input(&goals, &tasks, &files));

        let goal_at = summary.find("目标（最近用户指令）").unwrap();
        let done_at = summary.find("已完成任务").unwrap();
        let pending_at = summary.find("未决任务").unwrap();
        let file_at = summary.find("最近改动文件").unwrap();
        assert!(goal_at < done_at);
        assert!(done_at < pending_at);
        assert!(pending_at < file_at);
        assert!(summary.contains("harness「fake」切换到「zcode」"));
        assert!(summary.contains("- 实现登录页"));
        assert!(summary.contains("- 已有任务"));
        assert!(summary.contains("- [in_progress] 待办任务"));
        assert!(summary.contains("- [M] web/src/Login.tsx"));
    }

    #[test]
    fn omits_empty_sections_and_reports_no_content() {
        let summary = format_handover_summary(&input(&[], &[], &[]));

        assert!(summary.contains("没有可提取的交接信息"));
        assert!(!summary.contains("目标（最近用户指令）"));
        assert!(!summary.contains("已完成任务"));
        assert!(!summary.contains("未决任务"));
        assert!(!summary.contains("最近改动文件"));
    }

    #[test]
    fn caps_section_entries_and_keeps_newest() {
        let goals: Vec<String> = (0..12).map(|index| format!("指令 {index}")).collect();
        let mut done: Vec<Task> = (0..8)
            .map(|index| task(index, &format!("完成 {index}"), TaskStatus::Done, index))
            .collect();
        let pending: Vec<Task> = (0..9)
            .map(|index| {
                task(
                    index,
                    &format!("未决 {index}"),
                    TaskStatus::Backlog,
                    index,
                )
            })
            .collect();
        done.extend(pending);
        let files: Vec<RunChangeFile> = (0..14)
            .map(|index| file(&format!("src/file-{index}.rs"), "A"))
            .collect();
        let summary = format_handover_summary(&input(&goals, &done, &files));

        // 目标取最后 8 条，任务按 updated_at 倒序各取上限，文件取前 10 条。
        assert!(!summary.contains("指令 3"));
        assert!(summary.contains("指令 4"));
        assert!(summary.contains("完成 7"));
        assert!(!summary.contains("完成 2"));
        assert!(summary.contains("未决 8"));
        assert!(!summary.contains("未决 2"));
        assert!(summary.contains("file-9.rs"));
        assert!(!summary.contains("file-10.rs"));
    }

    #[test]
    fn truncates_to_max_chars() {
        let goals: Vec<String> = (0..8)
            .map(|index| format!("{index} {}", "长".repeat(400)))
            .collect();
        let summary = format_handover_summary(&input(&goals, &[], &[]));

        assert!(summary.chars().count() <= HANDOVER_MAX_CHARS);
        assert!(summary.ends_with('…'));
    }

    #[test]
    fn goal_excerpt_flattens_whitespace_and_caps_single_goal() {
        assert_eq!(goal_excerpt("  甲\n\n乙  "), "甲 乙");

        let excerpt = goal_excerpt(&"甲".repeat(200));
        assert_eq!(excerpt.chars().count(), HANDOVER_GOAL_EXCERPT_CHARS);
        assert!(excerpt.ends_with('…'));
    }

    #[test]
    fn injection_only_happens_for_switched_bootstrap_runs() {
        use crate::domain::message::CollaborationMessageRole;

        let switched = Some(HarnessKind::Fake);
        let default = RunAgentOptions::default();
        assert!(should_inject_handover(switched, false, &default));
        assert!(!should_inject_handover(None, false, &default));
        assert!(!should_inject_handover(switched, true, &default));

        let mut skip = RunAgentOptions::default();
        skip.skip_room_context = true;
        assert!(!should_inject_handover(switched, false, &skip));

        let mut replay = RunAgentOptions::default();
        replay.replay_prompt = true;
        assert!(!should_inject_handover(switched, false, &replay));

        let mut moderator = RunAgentOptions::default();
        moderator.moderator_chat = true;
        assert!(!should_inject_handover(switched, false, &moderator));

        let mut delegated = RunAgentOptions::default();
        delegated.collaboration = Some(MessageCollaboration {
            batch_id: 1,
            round: 1,
            role: CollaborationMessageRole::Assignment,
        });
        assert!(!should_inject_handover(switched, false, &delegated));

        let mut discussion = RunAgentOptions::default();
        discussion.discussion = Some(DiscussionRef {
            discussion_id: 1,
            round: 1,
        });
        assert!(!should_inject_handover(switched, false, &discussion));
    }
}
