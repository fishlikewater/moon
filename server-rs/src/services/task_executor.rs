//! 任务执行器：把话题里的人类发言交付给任务执行器运行。
//!
//! 订阅在 `task_thread_subscriptions`；本服务只负责「按任务状态决定是否
//! 交付、选执行器、组装自包含指令并入队」，会话隔离与广播仍由 ChatService
//! 负责。

use std::sync::Arc;

use crate::domain::agent::{Agent, AgentStatus};
use crate::domain::message::{Message, MessageSenderType};
use crate::domain::room::Room;
use crate::domain::source::SourceMode;
use crate::domain::task::{Task, TaskStatus};
use crate::error::AppResult;
use crate::services::chat::{ChatService, RunAgentOptions};
use crate::services::tasks::TaskService;
use crate::store::{MessageStore, RoomStore, SourceStore, TaskStore, WebhookStore};

/// 交付时附带的话题消息条数上限。
const THREAD_CONTEXT_MESSAGES: usize = 10;
/// 单条话题消息进入指令时的字符上限。
const THREAD_MESSAGE_CHARS: usize = 300;

pub struct TaskExecutorService {
    chat: Arc<ChatService>,
    rooms: RoomStore,
    tasks: TaskStore,
    messages: MessageStore,
    sources: SourceStore,
    webhooks: WebhookStore,
    task_service: Arc<TaskService>,
}

impl TaskExecutorService {
    pub fn new(
        chat: Arc<ChatService>,
        rooms: RoomStore,
        tasks: TaskStore,
        messages: MessageStore,
        sources: SourceStore,
        webhooks: WebhookStore,
        task_service: Arc<TaskService>,
    ) -> Self {
        Self {
            chat,
            rooms,
            tasks,
            messages,
            sources,
            webhooks,
            task_service,
        }
    }

    /// 把一条话题内用户消息交付给该话题订阅的任务；返回交付数量。
    ///
    /// `done` 任务先重开；`cancelled`/`backlog` 不交付；`blocked` 保持状态，
    /// 由执行器后续 report 决定去向。
    pub async fn deliver_thread_message(
        &self,
        room: &Room,
        thread_root_id: i64,
        trigger: &Message,
    ) -> AppResult<usize> {
        let subscriptions = self.tasks.subscriptions_for_thread(thread_root_id).await?;
        if subscriptions.is_empty() {
            return Ok(0);
        }
        let members = self.rooms.list_members(room.id).await?;
        let thread = self.messages.list_thread(thread_root_id).await?;
        let mut delivered = 0_usize;
        for subscription in subscriptions {
            let Some(task) = self.tasks.get_by_id(subscription.task_id).await? else {
                continue;
            };
            if task.room_id != room.id {
                continue;
            }
            let task = match task.status {
                TaskStatus::Cancelled | TaskStatus::Backlog => continue,
                TaskStatus::Done => {
                    if let Some(reason) = self.source_revoked_reason(&room, &task).await? {
                        self.chat
                            .post_system_message(
                                room.id,
                                &format!(
                                    "任务 #{}「{}」不会重开：{reason}。请先恢复来源授权，或手工更新任务。",
                                    task.id, task.title
                                ),
                                Some(task.id),
                                None,
                                None,
                            )
                            .await?;
                        continue;
                    }
                    let payload = serde_json::json!({
                        "via": "thread",
                        "threadRootId": thread_root_id,
                        "messageId": trigger.id,
                    });
                    let payload = payload.as_object().cloned().unwrap_or_default();
                    match self
                        .task_service
                        .reopen_from_done(task.id, payload)
                        .await
                    {
                        Ok(task) => task,
                        Err(error) => {
                            tracing::warn!(
                                task_id = task.id,
                                error = %error,
                                "话题消息重开任务失败，跳过交付"
                            );
                            continue;
                        }
                    }
                }
                TaskStatus::InProgress | TaskStatus::Review | TaskStatus::Blocked => task,
            };

            let Some(executor) = self.pick_executor(&room, &task, &members)? else {
                self.chat
                    .post_system_message(
                        room.id,
                        &format!(
                            "任务 #{}「{}」没有可用执行器（指派成员或房间主持人），本话题消息未交付。",
                            task.id, task.title
                        ),
                        Some(task.id),
                        None,
                        None,
                    )
                    .await?;
                continue;
            };
            if executor.status == AgentStatus::Paused {
                self.chat
                    .post_system_message(
                        room.id,
                        &format!(
                            "任务 #{}「{}」的执行器「{}」已暂停，本话题消息未交付。",
                            task.id, task.title, executor.name
                        ),
                        Some(task.id),
                        None,
                        None,
                    )
                    .await?;
                continue;
            }

            let instruction =
                build_thread_instruction(&task, &thread, &members, trigger);
            let chat = Arc::clone(&self.chat);
            let agent = executor.clone();
            let task_id = task.id;
            let room_id = room.id;
            tokio::spawn(async move {
                let mut options = RunAgentOptions::default();
                options.thread_root_id = Some(thread_root_id);
                options.executor_task_id = Some(task_id);
                options.skip_room_context = true;
                options.stream = Some(false);
                options.progress = Some(false);
                if let Err(error) = chat
                    .run_agent_queued(
                        room_id,
                        &agent,
                        &instruction,
                        Some(task_id),
                        options,
                        None,
                    )
                    .await
                {
                    tracing::warn!(
                        task_id,
                        thread_root_id,
                        agent_id = agent.id,
                        error = %error.message,
                        "话题消息交付任务执行器失败"
                    );
                }
            });
            delivered += 1;
        }
        Ok(delivered)
    }

    /// 把来源评论交付给任务执行器；返回是否真正入队。
    ///
    /// 评论先落为房间系统消息便于审计，再以自包含指令启动一次任务作用域运行；
    /// 没有可用执行器或执行器暂停时只提示、不跑。
    pub async fn deliver_source_comment(
        &self,
        room: &Room,
        task: &Task,
        source_label: &str,
        actor: &str,
        body: &str,
        url: &str,
    ) -> AppResult<bool> {
        let members = self.rooms.list_members(room.id).await?;
        let Some(executor) = self.pick_executor(room, task, &members)? else {
            self.chat
                .post_system_message(
                    room.id,
                    &format!(
                        "任务 #{}「{}」没有可用执行器，来源评论未交付。",
                        task.id, task.title
                    ),
                    Some(task.id),
                    None,
                    None,
                )
                .await?;
            return Ok(false);
        };
        if executor.status == AgentStatus::Paused {
            self.chat
                .post_system_message(
                    room.id,
                    &format!(
                        "任务 #{}「{}」的执行器「{}」已暂停，来源评论未交付。",
                        task.id, task.title, executor.name
                    ),
                    Some(task.id),
                    None,
                    None,
                )
                .await?;
            return Ok(false);
        }

        self.chat
            .post_system_message(
                room.id,
                &format!(
                    "来源评论（{source_label} @{actor}）：{}",
                    excerpt(body)
                ),
                Some(task.id),
                None,
                None,
            )
            .await?;
        let instruction = build_source_instruction(task, source_label, actor, body, url);
        let chat = Arc::clone(&self.chat);
        let agent = executor.clone();
        let task_id = task.id;
        let room_id = room.id;
        tokio::spawn(async move {
            let mut options = RunAgentOptions::default();
            options.executor_task_id = Some(task_id);
            options.skip_room_context = true;
            options.stream = Some(false);
            options.progress = Some(false);
            if let Err(error) = chat
                .run_agent_queued(room_id, &agent, &instruction, Some(task_id), options, None)
                .await
            {
                tracing::warn!(
                    task_id,
                    agent_id = agent.id,
                    error = %error.message,
                    "来源评论交付任务执行器失败"
                );
            }
        });
        Ok(true)
    }

    /// 来源授权复核：外部通道被删除或关闭后，不再由话题消息重开任务。
    ///
    /// 返回 `None` 表示授权有效；`Some(reason)` 表示已失效，应拒绝重开并提示。
    async fn source_revoked_reason(&self, room: &Room, task: &Task) -> AppResult<Option<String>> {
        let Some(kind) = task.source_kind.as_deref() else {
            return Ok(None);
        };
        match kind {
            "webhook" => {
                let hook = match task
                    .source_ref
                    .as_deref()
                    .and_then(|raw| raw.parse::<i64>().ok())
                {
                    Some(id) => self.webhooks.get_by_id(id).await?,
                    None => None,
                };
                let authorized = hook.is_some_and(|hook| hook.room_id == room.id);
                Ok((!authorized).then(|| "来源 webhook 已删除".to_string()))
            }
            "github" => {
                let authorized = self
                    .sources
                    .list_by_room(room.id)
                    .await?
                    .iter()
                    .any(|source| source.kind == "github" && source.mode != SourceMode::Off);
                Ok((!authorized).then(|| "GitHub 来源已删除或已关闭".to_string()))
            }
            _ => Ok(None),
        }
    }

    /// 执行器：任务指派成员优先，否则房间主持人；都必须仍是房间成员。
    fn pick_executor(        &self,
        room: &Room,
        task: &Task,
        members: &[Agent],
    ) -> AppResult<Option<Agent>> {
        if let Some(assignee_id) = task.assignee_agent_id {
            if let Some(agent) = members.iter().find(|member| member.id == assignee_id) {
                return Ok(Some(agent.clone()));
            }
        }
        let Some(moderator_id) = room.moderator_agent_id else {
            return Ok(None);
        };
        Ok(members
            .iter()
            .find(|member| member.id == moderator_id)
            .cloned())
    }
}

fn build_thread_instruction(
    task: &Task,
    thread: &[Message],
    members: &[Agent],
    trigger: &Message,
) -> String {
    let mut lines = vec![format!("【任务执行】#{} {}", task.id, task.title)];
    if let Some(plan) = &task.plan {
        lines.push(format!("目标：{}", plan.goal));
        if !plan.acceptance_criteria.is_empty() {
            lines.push(format!("验收标准：{}", plan.acceptance_criteria.join("；")));
        }
        if !plan.verification.is_empty() {
            lines.push(format!("验证方式：{}", plan.verification.join("；")));
        }
        if !plan.scope.is_empty() {
            lines.push(format!("范围：{}", plan.scope.join("、")));
        }
    } else if !task.description.trim().is_empty() {
        lines.push(format!("说明：{}", task.description.trim()));
    }
    if !task.rules.trim().is_empty() {
        lines.push(format!("任务规则：{}", task.rules.trim()));
    }
    lines.push(format!("当前状态：{}", task.status.as_str()));

    lines.push("【话题最近消息】".to_string());
    let start = thread.len().saturating_sub(THREAD_CONTEXT_MESSAGES);
    for message in &thread[start..] {
        lines.push(format!(
            "#{} {}：{}",
            message.seq,
            sender_label(message, members),
            excerpt(&message.content)
        ));
    }
    lines.push("【本轮触发】".to_string());
    lines.push(format!(
        "#{} {}：{}",
        trigger.seq,
        sender_label(trigger, members),
        excerpt(&trigger.content)
    ));
    lines.push(
        "请在本话题内回复处理结果；进展、等待、受阻与可验收状态用 moon report 汇报，需要人决定时用 moon ask。"
            .to_string(),
    );
    lines.join("\n")
}

/// 来源评论的指令：任务上下文 + 完整评论 + 汇报要求。
fn build_source_instruction(
    task: &Task,
    source_label: &str,
    actor: &str,
    body: &str,
    url: &str,
) -> String {
    let mut lines = vec![format!("【任务执行】#{} {}", task.id, task.title)];
    if let Some(plan) = &task.plan {
        lines.push(format!("目标：{}", plan.goal));
        if !plan.acceptance_criteria.is_empty() {
            lines.push(format!("验收标准：{}", plan.acceptance_criteria.join("；")));
        }
    }
    if !task.description.trim().is_empty() {
        lines.push(format!("说明：{}", task.description.trim()));
    }
    if !task.rules.trim().is_empty() {
        lines.push(format!("任务规则：{}", task.rules.trim()));
    }
    lines.push(format!("当前状态：{}", task.status.as_str()));
    lines.push(format!("【来源评论】{source_label} @{actor}"));
    lines.push(body.trim().to_string());
    if !url.trim().is_empty() {
        lines.push(format!("链接：{url}"));
    }
    lines.push(
        "请处理该评论；进展、等待、受阻与可验收状态用 moon report 汇报，需要人决定时用 moon ask。"
            .to_string(),
    );
    lines.join("\n")
}

fn sender_label(message: &Message, members: &[Agent]) -> String {    match message.sender_type {
        MessageSenderType::User => "用户".to_string(),
        MessageSenderType::System => "系统".to_string(),
        MessageSenderType::Agent => message
            .sender_agent_id
            .and_then(|id| members.iter().find(|member| member.id == id))
            .map(|member| member.name.clone())
            .unwrap_or_else(|| "成员".to_string()),
    }
}

fn excerpt(content: &str) -> String {
    let text = content.split_whitespace().collect::<Vec<_>>().join(" ");
    let chars: Vec<char> = text.chars().collect();
    if chars.len() > THREAD_MESSAGE_CHARS {
        format!(
            "{}…",
            chars[..THREAD_MESSAGE_CHARS].iter().collect::<String>()
        )
    } else {
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::task::{TaskPlan, TaskPriority};

    fn task() -> Task {
        Task {
            id: 7,
            room_id: 1,
            title: "修复登录".to_string(),
            description: String::new(),
            status: TaskStatus::Review,
            priority: TaskPriority::Normal,
            assignee_agent_id: None,
            due_at: None,
            scheduled_at: None,
            plan: Some(TaskPlan {
                goal: "登录稳定".to_string(),
                acceptance_criteria: vec!["错误率 < 1%".to_string()],
                verification: vec!["cargo test".to_string()],
                scope: vec!["server-rs".to_string()],
            }),
            created_by_agent_id: None,
            created_at: 0,
            updated_at: 0,
            worktree_path: None,
            worktree_branch: None,
            source_kind: None,
            source_ref: None,
            source_actor: None,
            policy_version: None,
            rules: "必须补测试".to_string(),
        }
    }

    fn message(id: i64, seq: i64, sender: MessageSenderType, content: &str) -> Message {
        Message {
            id,
            room_id: 1,
            seq,
            sender_type: sender,
            sender_agent_id: None,
            status: crate::domain::message::MessageStatus::Final,
            kind: crate::domain::message::MessageKind::Reply,
            run_id: None,
            content: content.to_string(),
            task_id: None,
            reply_to_message_id: None,
            discussion: None,
            collaboration: None,
            attachments: Vec::new(),
            reactions: Vec::new(),
            thread_root_id: None,
            deleted_at: None,
            thread_reply_count: 0,
            created_at: 0,
            run_started_at: None,
        }
    }

    #[test]
    fn instruction_includes_plan_thread_and_trigger() {
        let trigger = message(3, 3, MessageSenderType::User, "这里还要补测试");
        let thread = vec![
            message(1, 1, MessageSenderType::User, "开始"),
            message(2, 2, MessageSenderType::System, "系统提示"),
        ];
        let instruction = build_thread_instruction(&task(), &thread, &[], &trigger);

        assert!(instruction.contains("【任务执行】#7 修复登录"));
        assert!(instruction.contains("目标：登录稳定"));
        assert!(instruction.contains("验收标准：错误率 < 1%"));
        assert!(instruction.contains("任务规则：必须补测试"));
        assert!(instruction.contains("【话题最近消息】"));
        assert!(instruction.contains("#1 用户：开始"));
        assert!(instruction.contains("【本轮触发】"));
        assert!(instruction.contains("#3 用户：这里还要补测试"));
        assert!(instruction.contains("moon report"));
    }

    #[test]
    fn excerpt_truncates_long_messages() {
        let long = "长".repeat(THREAD_MESSAGE_CHARS + 10);
        let text = excerpt(&long);
        assert_eq!(text.chars().count(), THREAD_MESSAGE_CHARS + 1);
        assert!(text.ends_with('…'));
    }
}
