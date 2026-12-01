//! 房间聊天编排。
//!
//! 职责边界：
//! - 落库（消息/运行记录）与实时广播的编排顺序在此层确定；
//! - harness 适配器只负责 I/O，存储层只负责持久化，WS hub 只负责投递；
//! - 同一房间的运行通过 `RoomRunQueue` 串行，不同房间可并行。
//!
//! @ 提及规则：只识别房间成员，且必须精确匹配成员名称（大小写敏感）；
//! `@名称` 后需是空白、标点或文本结尾，避免 `@a` 误匹配 `@ab`。
//! 多个提及按在文本中出现的先后顺序依次排队运行。

mod history;
mod turn;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock, Weak};
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use serde::Serialize;
use serde_json::Value;
use tokio::sync::oneshot;

use crate::adapters::{create_adapter, AdapterFactory};
use crate::domain::agent::{Agent, BuiltinAgentRole};
use crate::domain::discussion::DiscussionStatus;
use crate::domain::collaboration::{
    CollaborationAssignment, CollaborationAssignmentStatus, CollaborationBatch,
    CollaborationStatus, CollaborationStopReason, DEFAULT_COLLABORATION_MAX_ROUNDS,
};
use crate::domain::event::RoomEvent;
use crate::domain::interaction::{InteractionDecision, InteractionRequest};
use crate::domain::message::{
    CollaborationMessageRole, DiscussionStance, DiscussionStopVote, Message, MessageCollaboration,
    MessageDiscussion, MessageKind, MessageSenderType, MessageStatus,
};
use crate::domain::room::{Room, RoomReplyMode};
use crate::domain::run::{
    AgentRun, ContextPreview, RunActivity, RunActivityKind, RunChanges, RunDetailResponse,
    RunFailureKind, RunStatus,
};
use crate::domain::run_event::{RunEvent, RunInput};
use crate::error::{AppError, AppResult};
use crate::queue::{
    PersistJobSpec, QueueCancelError, QueueJob, QueueJobInfo, QueueJobKind, QueueJobState,
    QueueSnapshot, RoomRunQueue,
};
use crate::services::agent_profile::{compose_system_prompt, AgentProfileService};
use crate::services::attachments::AttachmentService;
use crate::services::checkpoints::CheckpointService;
use crate::services::worktrees::WorktreeService;
use crate::services::collaborations::{
    build_round_review_instruction, parse_round_review, CollaborationService, ParsedRoundReview,
    RoundReviewMemberResult,
};
use crate::services::context_compaction::{
    compact_transcript, estimate_tokens, CompactionOptions, CompactionResult, LabeledMessage,
    CONTEXT_MAX_MESSAGES,
};
use crate::services::discussion::DiscussionService;
use crate::services::interactions::InteractionHub;
use crate::services::message_artifacts::{
    archive_path, compact_message_line, context_messages, digest_line_chars,
    digest_message_line, ensure_message_artifact, instruction_with_attachments,
    save_message_artifact, ArtifactInput, ARCHIVE_MIN_CHARS, DIGEST_EXCERPT_CHARS,
    DIGEST_MAX_CHARS,
};
use crate::services::moderator::{
    build_delegated_instruction, build_moderator_chat_instruction, extract_moderator_action,
    ChatAssignment, ModeratorChatAction, ModeratorChatExtraction, ModeratorDelegation,
    CONCISE_REPLY_RULE,
};
use crate::services::orchestrator::OrchestratorEngine;
use crate::services::run_activity::{
    format_usage_summary, summarize_tool_payload, RunActivityRegistry,
};
use crate::services::sessions::SessionService;
use crate::services::settings::SettingsService;
use crate::services::tasks::TaskService;
use crate::services::parse_id_label;
use crate::services::run_failure::{classify_app_error, classify_failure};
use crate::store::collaborations::{
    AddCollaborationAssignmentInput, CreateCollaborationBatchInput, FinishCollaborationBatchInput,
    UpdateCollaborationAssignmentInput,
};
use crate::store::messages::{AppendMessageInput, UpdateMessageDiscussionInput, UpdateMessageInput};
use crate::store::queue::PersistedQueueJob;
use crate::store::{AgentStore, MessageStore, RoomStore, RunStore};

/// 流式占位消息落库节流间隔。
const STREAM_FLUSH_INTERVAL_MS: u64 = 60;
/// 运行取消检查间隔；适配器内部使用同一节奏。
const RUN_CANCEL_POLL: Duration = Duration::from_millis(250);
/// 推理片段合并阈值。
const REASONING_CHUNK_CHARS: usize = 600;
/// 阶段总结的最小字符数。
pub const MIN_PROGRESS_CHARS: usize = 20;

pub const STAGE_SUMMARY_RULE: &str = "执行过程中：每完成一个工具阶段，先用 1–2 句中文总结本阶段做了什么、发现了什么、下一步是什么，再继续；这些总结会展示给用户。最终回复只给结论与交付物，不要重复阶段总结。";

const MENTION_TERMINATORS: &str = ",，.。!！?？;；:：、)\\]】}\"'”’";

const RUN_LIST_DEFAULT_LIMIT: usize = 20;
const RUN_LIST_MAX_LIMIT: usize = 100;
/// 发送幂等键的长度上限；键是调用方生成的不透明字符串。
const IDEMPOTENCY_KEY_MAX_CHARS: usize = 128;

pub type BroadcastFn = Arc<dyn Fn(i64, &RoomEvent) + Send + Sync>;

/// 主持人普通聊天运行选项：不流式输出结构化块，终态前解析并剥离。
fn moderator_chat_options(_room: &Room, trigger_message_id: i64) -> RunAgentOptions {
    RunAgentOptions {
        stream: Some(false),
        moderator_chat: true,
        moderator_trigger_message_id: Some(trigger_message_id),
        source_message_id: Some(trigger_message_id),
        ..RunAgentOptions::default()
    }
}

#[derive(Debug, Clone, Copy)]
pub struct DiscussionRef {
    pub discussion_id: i64,
    pub round: i64,
}

/// 讨论消息结构化字段的终态补丁；`Some(None)` 表示显式清空。
#[derive(Debug, Clone, Default)]
pub struct DiscussionMetadataPatch {
    pub stance: Option<Option<DiscussionStance>>,
    pub reply_to_message_id: Option<Option<i64>>,
    pub stop_vote: Option<Option<DiscussionStopVote>>,
    pub stop_reason: Option<Option<String>>,
}

#[derive(Debug, Clone)]
pub struct FinalizedContent {
    pub content: String,
    pub discussion: Option<DiscussionMetadataPatch>,
}

/// 成功输出落库前的纯转换；失败时整次运行按解析失败处理。
pub type FinalizeFn = Arc<dyn Fn(&str) -> AppResult<FinalizedContent> + Send + Sync>;

/// 单次运行的扩展选项。
#[derive(Clone, Default)]
pub struct RunAgentOptions {
    /// `stream=false`：不广播 text_delta，只在终态广播完整消息。
    pub stream: Option<bool>,
    /// 主持人普通聊天：使用专用协议提示词并在终态解析动作。
    pub moderator_chat: bool,
    /// 触发本次主持人运行的用户消息 id；委派批次据此关联。
    pub moderator_trigger_message_id: Option<i64>,
    /// 触发本次运行的任意用户消息 id（聊天与主持人任务写入队列快照）。
    pub source_message_id: Option<i64>,
    /// instruction 已自带完整上下文，避免外层再包房间历史。
    pub skip_room_context: bool,
    /// 是否把工具阶段之间的可见文本拆成 progress 消息；默认 true。
    pub progress: Option<bool>,
    /// 把占位消息与终态写入讨论轮次。
    pub discussion: Option<DiscussionRef>,
    /// 委派批次归属。
    pub collaboration: Option<MessageCollaboration>,
    /// 成功输出落库前的结构化转换。
    pub finalize: Option<FinalizeFn>,
}

/// 运行前解析出的会话状态；`session_id=None` 表示仅预览，不提交水位。
#[derive(Debug, Clone)]
struct SessionHistoryState {
    session_id: Option<i64>,
    has_harness_session: bool,
    last_context_message_id: i64,
    system_prompt_hash: Option<String>,
}

/// 一次运行实际使用的房间历史：最近窗口 + 更早未读摘要。
#[derive(Debug, Clone, Default)]
struct LoadedHistory {
    recent: Vec<Message>,
    older_unread: Vec<Message>,
    snapshot_max: i64,
    session_id: Option<i64>,
    commit_watermark: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HandleUserMessageResult {
    pub user_message: Message,
    /// 同一房间同一幂等键已落库时为 true；此时没有新建消息，也没有重新入队。
    pub idempotent_replay: bool,
}

pub struct ChatServiceOptions {
    pub rooms: RoomStore,
    pub messages: MessageStore,
    pub runs: RunStore,
    pub agents: AgentStore,
    pub queue: Arc<RoomRunQueue>,
    pub broadcast: BroadcastFn,
    pub adapter_factory: Option<AdapterFactory>,
    pub session_service: Option<Arc<SessionService>>,
    pub attachments: Arc<AttachmentService>,
    pub settings: Arc<SettingsService>,
    pub interactions: Arc<InteractionHub>,
    pub checkpoints: Arc<CheckpointService>,
    pub worktrees: Arc<WorktreeService>,
    /// 模型单价快照来源；运行创建时读取一次。
    pub model_prices: crate::store::ModelPriceStore,
    /// 「建议下一提示」生成服务；`None` 表示当前装配不提供。
    pub suggestions: Option<Arc<crate::services::suggestions::SuggestionService>>,
    /// 智能体工作方法与长期记忆。
    pub agent_profiles: Arc<AgentProfileService>,
}

#[derive(Clone)]
pub struct ChatService {
    rooms: RoomStore,
    messages: MessageStore,
    runs: RunStore,
    agents: AgentStore,
    queue: Arc<RoomRunQueue>,
    broadcast: BroadcastFn,
    adapter_factory: AdapterFactory,
    session_service: Option<Arc<SessionService>>,
    attachments: Arc<AttachmentService>,
    settings: Arc<SettingsService>,
    interactions: Arc<InteractionHub>,
    checkpoints: Arc<CheckpointService>,
    worktrees: Arc<WorktreeService>,
    model_prices: crate::store::ModelPriceStore,
    suggestions: Option<Arc<crate::services::suggestions::SuggestionService>>,
    agent_profiles: Arc<AgentProfileService>,
    activity: Arc<RunActivityRegistry>,
    /// 运行中运行的取消标志；运行结束由 RAII guard 移除。
    cancellations: Arc<Mutex<HashMap<i64, Arc<AtomicBool>>>>,
    /// 由 AppState 在构造后注入；避免 ChatService ↔ DiscussionService 的初始化环。
    discussion_service: Arc<RwLock<Option<Weak<DiscussionService>>>>,
    task_service: Arc<RwLock<Option<Weak<TaskService>>>>,
    collaborations: Arc<RwLock<Option<Arc<CollaborationService>>>>,
    orchestrator: Arc<RwLock<Option<Weak<OrchestratorEngine>>>>,
}

/// 运行结束（含提前返回）时移除取消注册。
struct CancelGuard {
    cancellations: Arc<Mutex<HashMap<i64, Arc<AtomicBool>>>>,
    run_id: i64,
}

impl Drop for CancelGuard {
    fn drop(&mut self) {
        self.cancellations
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .remove(&self.run_id);
    }
}

impl ChatService {
    pub fn new(options: ChatServiceOptions) -> Self {
        Self {
            rooms: options.rooms,
            messages: options.messages,
            runs: options.runs,
            agents: options.agents,
            queue: options.queue,
            broadcast: options.broadcast,
            adapter_factory: options.adapter_factory.unwrap_or_else(|| {
                Arc::new(|agent: &Agent| create_adapter(agent.harness))
            }),
            session_service: options.session_service,
            attachments: options.attachments,
            settings: options.settings,
            interactions: options.interactions,
            checkpoints: options.checkpoints,
            worktrees: options.worktrees,
            model_prices: options.model_prices,
            suggestions: options.suggestions,
            agent_profiles: options.agent_profiles,
            activity: Arc::new(RunActivityRegistry::default()),
            cancellations: Arc::new(Mutex::new(HashMap::new())),
            discussion_service: Arc::new(RwLock::new(None)),
            task_service: Arc::new(RwLock::new(None)),
            collaborations: Arc::new(RwLock::new(None)),
            orchestrator: Arc::new(RwLock::new(None)),
        }
    }

    pub fn set_discussion_service(&self, service: Weak<DiscussionService>) {
        *self
            .discussion_service
            .write()
            .unwrap_or_else(|error| error.into_inner()) = Some(service);
    }

    pub fn set_task_service(&self, service: Weak<TaskService>) {
        *self
            .task_service
            .write()
            .unwrap_or_else(|error| error.into_inner()) = Some(service);
    }

    pub fn set_collaboration_service(&self, service: Arc<CollaborationService>) {
        *self
            .collaborations
            .write()
            .unwrap_or_else(|error| error.into_inner()) = Some(service);
    }

    pub fn set_orchestrator(&self, service: Weak<OrchestratorEngine>) {
        *self
            .orchestrator
            .write()
            .unwrap_or_else(|error| error.into_inner()) = Some(service);
    }

    /// 房间消息按 seq 升序返回；房间不存在时 404。
    pub async fn list_messages(&self, raw_room_id: &str) -> AppResult<Vec<Message>> {
        let room_id = parse_id_label(raw_room_id, "房间")?;
        self.require_room(room_id).await?;
        self.messages.list_by_room(room_id).await
    }

    /// 房间是否有排队或运行中的运行；供会话归档/历史清理做拦截。
    pub fn is_room_busy(&self, room_id: i64) -> bool {
        self.queue.is_busy(room_id)
    }

    /// 房间最近运行；默认 20 条，最多 100 条。
    pub async fn list_runs(
        &self,
        raw_room_id: &str,
        raw_limit: Option<&str>,
    ) -> AppResult<Vec<AgentRun>> {
        let room_id = parse_id_label(raw_room_id, "房间")?;
        self.require_room(room_id).await?;
        self.runs
            .list_recent_by_room(room_id, parse_run_limit(raw_limit))
            .await
    }

    /// 所有仍在运行的运行记录；供侧栏读取跨房间运行态。
    pub async fn list_active_runs(&self) -> AppResult<Vec<AgentRun>> {
        self.runs.list_by_status(RunStatus::Running).await
    }

    /// 请求停止运行；非 running 的运行幂等返回当前记录，跨房间/不存在 404。
    pub async fn cancel_run(&self, raw_room_id: &str, raw_run_id: &str) -> AppResult<AgentRun> {
        let room_id = parse_id_label(raw_room_id, "房间")?;
        self.require_room(room_id).await?;
        let run_id = parse_id_label(raw_run_id, "运行")?;
        let Some(run) = self.runs.get_by_id(run_id).await? else {
            return Err(AppError::not_found(format!("运行不存在：{run_id}")));
        };
        if run.room_id != room_id {
            return Err(AppError::not_found(format!("运行不存在：{run_id}")));
        }
        if run.status != RunStatus::Running {
            return Ok(run);
        }
        if let Some(flag) = self
            .cancellations
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .get(&run_id)
        {
            flag.store(true, Ordering::Relaxed);
        }
        Ok(run)
    }

    /// 注册运行取消标志；guard 在运行结束时移除注册，避免表无限增长。
    fn begin_cancel(&self, run_id: i64) -> (Arc<AtomicBool>, CancelGuard) {
        let flag = Arc::new(AtomicBool::new(false));
        self.cancellations
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .insert(run_id, Arc::clone(&flag));
        (
            flag,
            CancelGuard {
                cancellations: Arc::clone(&self.cancellations),
                run_id,
            },
        )
    }

    /// 单次运行详情；跨房间访问与不存在统一返回 404。
    pub async fn get_run_detail(
        &self,
        raw_room_id: &str,
        raw_run_id: &str,
    ) -> AppResult<RunDetailResponse> {
        let room_id = parse_id_label(raw_room_id, "房间")?;
        self.require_room(room_id).await?;
        let run_id = parse_id_label(raw_run_id, "运行")?;
        let Some(run) = self.runs.get_by_id(run_id).await? else {
            return Err(AppError::not_found(format!("运行不存在：{run_id}")));
        };
        if run.room_id != room_id {
            return Err(AppError::not_found(format!("运行不存在：{run_id}")));
        }
        Ok(RunDetailResponse {
            activities: self.activity.list(run_id),
            messages: self.messages.list_by_run(run_id).await?,
            run,
        })
    }

    /// 该运行的文件改动；无检查点或 diff 失败时返回明确不可用状态。
    pub async fn get_run_changes(
        &self,
        raw_room_id: &str,
        raw_run_id: &str,
    ) -> AppResult<RunChanges> {
        let run = self.require_run(raw_room_id, raw_run_id).await?;
        let (Some(before), Some(after)) = (
            run.checkpoint_before.clone(),
            run.checkpoint_after.clone(),
        ) else {
            return Ok(RunChanges::unavailable(
                "该运行没有检查点：工作区不是 Git 仓库，或运行早于检查点功能",
            ));
        };
        let workspace = match self.run_checkpoint_workspace(&run).await {
            Ok(workspace) => workspace,
            Err(error) => return Ok(RunChanges::unavailable(error.message)),
        };
        match self.checkpoints.diff(&workspace, &before, &after).await {
            Ok(files) => Ok(RunChanges {
                availability: "available".to_string(),
                reason: None,
                before: Some(before),
                after: Some(after),
                files,
            }),
            Err(error) => Ok(RunChanges::unavailable(error.message)),
        }
    }

    /// 把工作区回退到运行前快照；只动文件，不改对话与运行记录。
    pub async fn revert_run(
        &self,
        raw_room_id: &str,
        raw_run_id: &str,
    ) -> AppResult<Vec<String>> {
        let run = self.require_run(raw_room_id, raw_run_id).await?;
        if run.status == RunStatus::Running {
            return Err(AppError::constraint("运行进行中，不能回退"));
        }
        let (Some(before), Some(after)) = (
            run.checkpoint_before.clone(),
            run.checkpoint_after.clone(),
        ) else {
            return Err(AppError::constraint("该运行没有可回退的检查点"));
        };
        let workspace = self.run_checkpoint_workspace(&run).await?;
        self.checkpoints.revert(&workspace, &before, &after).await
    }

    /// 检查点所属工作区：优先使用运行当时记录的工作区。
    ///
    /// 任务 worktree 被清理后目录已不存在，此时必须 fail closed，
    /// 不能降级到房间主工作区套用历史快照（会删除/覆盖用户文件）。
    /// v29 之前的运行没有该字段，但那时还没有任务级 worktree，
    /// 因此回退到当前工作区推断是安全的。
    async fn run_checkpoint_workspace(&self, run: &AgentRun) -> AppResult<PathBuf> {
        let Some(path) = run.checkpoint_workspace.as_deref() else {
            return self.run_workspace(run).await;
        };
        let workspace = PathBuf::from(path);
        if tokio::fs::metadata(&workspace)
            .await
            .map(|metadata| metadata.is_dir())
            .unwrap_or(false)
        {
            Ok(workspace)
        } else {
            Err(AppError::constraint(
                "运行工作区已不可用（任务 worktree 可能已清理），无法读取或回退改动",
            ))
        }
    }

    /// 创建运行检查点并写回运行记录；失败只 warn，不影响运行本身。
    async fn checkpoint_snapshot(
        &self,
        workspace: &std::path::Path,
        run_id: i64,
        phase: &str,
        parent: Option<&str>,
    ) -> Option<String> {
        let sha = match self
            .checkpoints
            .snapshot(workspace, run_id, phase, parent)
            .await
        {
            Ok(sha) => sha,
            Err(error) => {
                tracing::warn!(
                    run_id,
                    phase,
                    error = error.message,
                    "创建运行检查点失败"
                );
                return None;
            }
        };
        let write = if phase == "before" {
            self.runs.set_checkpoints(run_id, Some(&sha), None).await
        } else {
            self.runs.set_checkpoints(run_id, None, Some(&sha)).await
        };
        if let Err(error) = write {
            tracing::warn!(
                run_id,
                phase,
                error = error.message,
                "写入运行检查点失败"
            );
        }
        // 记录快照所属工作区：worktree 清理后回退必须 fail closed，
        // 不能把 worktree 的快照套到房间主工作区。
        if let Err(error) = self
            .runs
            .set_checkpoint_workspace(run_id, &workspace.to_string_lossy())
            .await
        {
            tracing::warn!(
                run_id,
                phase,
                error = error.message,
                "写入检查点工作区失败"
            );
        }
        Some(sha)
    }

    /// 解析运行并校验它属于该房间；跨房间与不存在统一 404。
    async fn require_run(&self, raw_room_id: &str, raw_run_id: &str) -> AppResult<AgentRun> {
        let room_id = parse_id_label(raw_room_id, "房间")?;
        self.require_room(room_id).await?;
        let run_id = parse_id_label(raw_run_id, "运行")?;
        let Some(run) = self.runs.get_by_id(run_id).await? else {
            return Err(AppError::not_found(format!("运行不存在：{run_id}")));
        };
        if run.room_id != room_id {
            return Err(AppError::not_found(format!("运行不存在：{run_id}")));
        }
        Ok(run)
    }

    /// 运行实际使用的主工作区：任务 worktree 优先，其次智能体独立目录，最后房间主工作区。
    async fn run_workspace(&self, run: &AgentRun) -> AppResult<std::path::PathBuf> {
        let room = self.require_room(run.room_id).await?;
        if let Some(task_id) = run.task_id {
            if let Some(worktree) = self.task_worktree(&room, task_id).await {
                return Ok(worktree);
            }
        }
        let agent_workspace = match self.agents.get_by_id(run.agent_id).await? {
            Some(agent) => match agent.workspace_dir.as_deref() {
                Some(dir)
                    if tokio::fs::metadata(dir)
                        .await
                        .map(|metadata| metadata.is_dir())
                        .unwrap_or(false) =>
                {
                    Some(dir.to_string())
                }
                _ => None,
            },
            None => None,
        };
        Ok(std::path::PathBuf::from(
            agent_workspace.unwrap_or_else(|| room.workspace_dir.clone()),
        ))
    }

    /// 任务 worktree 仅当目录存在且仍注册在房间仓库时可用。
    ///
    /// 目录残留但未注册（创建中断、注册被手工移除）时返回 `None`，
    /// 调用方降级到智能体/房间工作区，避免运行写进无法合并的孤儿目录。
    async fn task_worktree(&self, room: &Room, task_id: i64) -> Option<PathBuf> {
        let path = self.worktrees.path_for(task_id);
        let exists = tokio::fs::metadata(&path)
            .await
            .map(|metadata| metadata.is_dir())
            .unwrap_or(false);
        if !exists {
            return None;
        }
        match self
            .worktrees
            .is_registered(Path::new(&room.workspace_dir), task_id)
            .await
        {
            Ok(true) => Some(path),
            Ok(false) => {
                tracing::warn!(task_id, "任务 worktree 目录存在但未注册，回退原工作区");
                None
            }
            Err(error) => {
                tracing::warn!(
                    task_id,
                    error = error.message,
                    "任务 worktree 注册状态不可用，回退原工作区"
                );
                None
            }
        }
    }

    /// 处理用户发言：落库 → 广播 → 解析 @提及 → 依次排入房间队列。
    pub async fn handle_user_message(
        self: &Arc<Self>,
        raw_room_id: &str,
        body: Value,
    ) -> AppResult<HandleUserMessageResult> {
        let room_id = parse_id_label(raw_room_id, "房间")?;
        let room = self.require_room(room_id).await?;
        let content = body
            .get("content")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let attachment_ids = parse_attachment_ids(body.get("attachmentIds"))?;
        if content.trim().is_empty() && attachment_ids.is_empty() {
            return Err(AppError::validation(
                "content 与 attachmentIds 至少一个非空",
            ));
        }
        let reply_to_id = parse_reply_to_id(body.get("replyToId"))?;
        let idempotency_key = parse_idempotency_key(body.get("idempotencyKey"))?;
        // 命中已有键时直接重放：不再校验回复目标与附件，避免重试因中间
        // 状态变化（目标消息被清理等）被误判为新请求。
        if let Some(key) = idempotency_key.as_deref() {
            if let Some(existing) = self
                .messages
                .find_by_idempotency_key(room_id, key)
                .await?
            {
                return replayed_message_result(existing, &content, reply_to_id);
            }
        }
        let reply_target = if let Some(id) = reply_to_id {
            match self.messages.get_by_id(id).await? {
                Some(message) if message.room_id == room_id => Some(message),
                _ => return Err(AppError::validation("被回复的消息不存在")),
            }
        } else {
            None
        };
        self.attachments
            .validate_for_message(room_id, &attachment_ids)
            .await?;
        // 成员查询前移到插入之前：插入成功后只剩广播与入队，缩小
        // 「消息已落库但运行没排上」的失败窗口，也让幂等重放直接短路。
        let members = self.rooms.list_members(room_id).await?;

        let (user_message, created) = self
            .messages
            .append_with_attachments_once(
                AppendMessageInput::final_message(
                    room_id,
                    MessageSenderType::User,
                    None,
                    content.clone(),
                )
                .with_reply_to(reply_to_id),
                &attachment_ids,
                idempotency_key.as_deref(),
            )
            .await?;
        if !created {
            // 并发同键时由事务内查重兜底；payload 变化属于客户端误用。
            return replayed_message_result(user_message, &content, reply_to_id);
        }
        self.broadcast(room_id, RoomEvent::MessageFinal {
            room_id,
            message: user_message.clone(),
        });

        let mentions = parse_mentions(&content, &members);
        // 附件路径与回复引用进入本次指令，会话复用模式下同样携带。
        let instruction_content = match reply_target.as_ref() {
            Some(target) => {
                let sender_label = match target.sender_agent_id {
                    Some(agent_id) => members
                        .iter()
                        .find(|member| member.id == agent_id)
                        .map(|member| member.name.as_str())
                        .unwrap_or("成员"),
                    None => match target.sender_type {
                        MessageSenderType::User => "我",
                        MessageSenderType::System => "系统",
                        MessageSenderType::Agent => "成员",
                    },
                };
                reply_context(&content, target, sender_label)
            }
            None => content.clone(),
        };
        let instruction =
            instruction_with_attachments(&instruction_content, &user_message.attachments);

        if !mentions.is_empty() {
            for agent in mentions {
                // 逐个入队：同一房间 FIFO 串行，多个被提及智能体按提及顺序运行。
                // 显式 @ 内置主持人时也允许其使用讨论/任务协议。
                let options = if agent.builtin_role == Some(BuiltinAgentRole::Moderator) {
                    moderator_chat_options(&room, user_message.id)
                } else {
                    RunAgentOptions {
                        source_message_id: Some(user_message.id),
                        ..RunAgentOptions::default()
                    }
                };
                self.enqueue_run(room.clone(), agent, instruction.clone(), options);
            }
            return Ok(HandleUserMessageResult {
                user_message,
                idempotent_replay: false,
            });
        }

        // 直聊房间只有一个成员：无 @ 消息直接路由给它，一个回复周期即结束。
        if room.room_type == crate::domain::room::RoomType::Direct {
            if let Some(agent) = members.first() {
                self.enqueue_run(
                    room.clone(),
                    agent.clone(),
                    instruction.clone(),
                    RunAgentOptions {
                        source_message_id: Some(user_message.id),
                        ..RunAgentOptions::default()
                    },
                );
            }
            return Ok(HandleUserMessageResult {
                user_message,
                idempotent_replay: false,
            });
        }

        if room.reply_mode != RoomReplyMode::Moderator {
            return Ok(HandleUserMessageResult {
                user_message,
                idempotent_replay: false,
            });
        }

        // 失败讨论的「继续」快路径：复用同一 discussion 从断点续跑，
        // 不再交给主持人重新规划（否则会从第 1 轮重开整场讨论）。
        if is_resume_intent(&content) {
            if let Some(service) = self.discussion_service() {
                if let Some(latest) = service.get_latest(&room.id.to_string()).await? {
                    if latest.status == DiscussionStatus::Failed {
                        match service
                            .resume(&room.id.to_string(), &latest.id.to_string())
                            .await
                        {
                            Ok(_) => {
                                return Ok(HandleUserMessageResult {
                                    user_message,
                                    idempotent_replay: false,
                                });
                            }
                            Err(error) => {
                                self.post_system_message(
                                    room.id,
                                    &format!("继续讨论失败：{}", error.message),
                                    None,
                                    None,
                                    None,
                                )
                                .await?;
                            }
                        }
                    }
                }
            }
        }

        let Some(moderator) = members
            .iter()
            .find(|member| member.builtin_role == Some(BuiltinAgentRole::Moderator))
        else {
            self.post_system_message(
                room.id,
                "该房间未配置内置主持人，无法自动接管消息",
                None,
                None,
                None,
            )
            .await?;
            return Ok(HandleUserMessageResult {
                user_message,
                idempotent_replay: false,
            });
        };

        self.enqueue_run(
            room.clone(),
            moderator.clone(),
            instruction,
            moderator_chat_options(&room, user_message.id),
        );
        Ok(HandleUserMessageResult {
            user_message,
            idempotent_replay: false,
        })
    }

    /// 入队一次运行；运行创建前的异常也留痕，不静默丢弃。
    /// 队列取消返回 `Ok(None)`，属于用户主动撤回，不记失败日志。
    fn enqueue_run(
        self: &Arc<Self>,
        room: Room,
        agent: Agent,
        instruction: String,
        options: RunAgentOptions,
    ) {
        // 在 spawn 前同步预留 ticket：同一消息处理函数内多次入队、以及
        // 连续的 HTTP 发言都按观察顺序排队，不受 tokio 调度顺序影响。
        let ticket = self.queue.reserve(room.id);
        let service = Arc::clone(self);
        tokio::spawn(async move {
            match service
                .run_agent_queued(
                    room.id,
                    &agent,
                    &instruction,
                    None,
                    options,
                    Some(ticket),
                )
                .await
            {
                Ok(_) => {}
                Err(error) => {
                    tracing::error!(
                        event = "agent_run_failed",
                        room_id = room.id,
                        agent_id = agent.id,
                        error = %error.message,
                        "agent run failed before completion"
                    );
                }
            }
        });
    }

    /// 在房间串行队列中执行一次运行；排队阶段被取消时返回 `Ok(None)`。
    pub async fn run_agent_queued(
        &self,
        room_id: i64,
        agent: &Agent,
        instruction: &str,
        task_id: Option<i64>,
        options: RunAgentOptions,
        ticket: Option<u64>,
    ) -> AppResult<Option<AgentRun>> {
        // 指令槽允许排队期间编辑；运行闭包在真正开跑时读取最新值。
        let instruction_slot = Arc::new(Mutex::new(instruction.to_string()));
        let mut info = queue_job_info(agent, task_id, &options, Some(instruction_slot.clone()));
        info.ticket = ticket;
        let message_id = info.message_id;
        // 只有用户消息触发的聊天/主持人任务可跨重启恢复；讨论/委派/任务
        // 由各自编排状态机的启动恢复负责。
        if info.kind.is_persistable() && self.queue.store().is_some() {
            return Ok(self
                .queue
                .enqueue_managed_persisted(
                    room_id,
                    info,
                    PersistJobSpec {
                        row_id: None,
                        instruction: instruction.to_string(),
                        moderator_trigger_message_id: options.moderator_trigger_message_id,
                        message_id,
                    },
                    || async {
                        let instruction = instruction_slot
                            .lock()
                            .unwrap_or_else(|error| error.into_inner())
                            .clone();
                        self.run_agent(room_id, agent, &instruction, task_id, &options)
                            .await
                    },
                )
                .await?
                .transpose()?);
        }
        Ok(self
            .queue
            .enqueue_managed(room_id, info, || async {
                let instruction = instruction_slot
                    .lock()
                    .unwrap_or_else(|error| error.into_inner())
                    .clone();
                self.run_agent(room_id, agent, &instruction, task_id, &options)
                    .await
            })
            .await
            .transpose()?)
    }

    /// 队列出队后再检查一次前置条件（如讨论仍运行），不满足则跳过本次运行。
    pub async fn run_agent_queued_checked<G, FutG>(
        &self,
        room_id: i64,
        agent: &Agent,
        instruction: &str,
        task_id: Option<i64>,
        options: RunAgentOptions,
        ticket: Option<u64>,
        should_run: G,
    ) -> AppResult<Option<AgentRun>>
    where
        G: Fn() -> FutG,
        FutG: std::future::Future<Output = bool>,
    {
        let instruction_slot = Arc::new(Mutex::new(instruction.to_string()));
        let mut info = queue_job_info(agent, task_id, &options, Some(instruction_slot.clone()));
        info.ticket = ticket;
        Ok(self
            .queue
            .enqueue_managed_when(
                room_id,
                info,
                should_run,
                || async {
                    let instruction = instruction_slot
                        .lock()
                        .unwrap_or_else(|error| error.into_inner())
                        .clone();
                    self.run_agent(room_id, agent, &instruction, task_id, &options)
                        .await
                },
            )
            .await
            .transpose()?)
    }

    /// 编辑排队中的用户消息：同步消息正文、内存指令与持久化行。
    ///
    /// 只允许纯文本用户消息；带附件或回复引用的消息会让指令与上下文
    /// 不再一致，因此直接拒绝。
    pub async fn update_queued_message(
        &self,
        room_id: i64,
        job_id: u64,
        content: &str,
    ) -> AppResult<QueueJob> {
        if content.trim().is_empty() {
            return Err(AppError::validation("content 不能为空"));
        }
        let job = self
            .queue
            .job(room_id, job_id)
            .ok_or_else(|| AppError::not_found(format!("队列任务不存在：{job_id}")))?;
        if job.state == QueueJobState::Running {
            return Err(AppError::constraint("该任务已开始运行，不能编辑"));
        }
        if !matches!(job.kind, QueueJobKind::Chat | QueueJobKind::Moderator) {
            return Err(AppError::validation("只有聊天/主持人任务支持编辑"));
        }
        let message_id = job
            .message_id
            .ok_or_else(|| AppError::validation("该队列任务没有关联的用户消息"))?;
        let message = self
            .messages
            .get_by_id(message_id)
            .await?
            .ok_or_else(|| AppError::validation("关联的用户消息不存在"))?;
        if message.room_id != room_id || message.sender_type != MessageSenderType::User {
            return Err(AppError::validation("只能编辑当前房间的用户消息"));
        }
        if !message.attachments.is_empty() {
            return Err(AppError::validation("带附件的消息不支持编辑"));
        }
        if message.reply_to_message_id.is_some() {
            return Err(AppError::validation("回复引用消息不支持编辑"));
        }
        if message.status != MessageStatus::Final {
            return Err(AppError::validation("消息尚未完成，不能编辑"));
        }

        let previous = message.content.clone();
        if self
            .messages
            .update_content(message_id, content)
            .await?
            .is_none()
        {
            return Err(AppError::not_found("关联的用户消息不存在"));
        }
        let persist_row = match self.queue.update_instruction(room_id, job_id, content) {
            Ok(row) => row,
            Err(error) => {
                // 校验后任务已开跑/被取消：把消息正文回滚，避免半更新。
                if let Err(rollback) = self.messages.update_content(message_id, &previous).await {
                    tracing::warn!(
                        event = "queue_edit_rollback_failed",
                        message_id,
                        error = %rollback.message,
                        "queue edit rollback failed"
                    );
                }
                return Err(match error {
                    QueueCancelError::NotFound => {
                        AppError::not_found(format!("队列任务不存在：{job_id}"))
                    }
                    QueueCancelError::Running => {
                        AppError::constraint("该任务已开始运行，不能编辑")
                    }
                    QueueCancelError::NotCancelable => {
                        AppError::validation("只有聊天/主持人任务支持编辑")
                    }
                });
            }
        };
        if let (Some(store), Some(row_id)) = (self.queue.store(), persist_row) {
            if let Err(error) = store.update_instruction(row_id, content).await {
                // 三层一致性优先：回滚内存指令与消息正文，避免重启后按旧指令恢复。
                let _ = self.queue.update_instruction(room_id, job_id, &previous);
                if let Err(rollback) = self.messages.update_content(message_id, &previous).await {
                    tracing::warn!(
                        event = "queue_edit_rollback_failed",
                        message_id,
                        error = %rollback.message,
                        "queue edit rollback failed"
                    );
                }
                tracing::warn!(
                    event = "queue_persist_update_failed",
                    row_id,
                    error = %error.message,
                    "queue instruction update failed"
                );
                return Err(AppError::internal("更新排队消息失败"));
            }
        }
        self.queue
            .job(room_id, job_id)
            .ok_or_else(|| AppError::not_found(format!("队列任务不存在：{job_id}")))
    }

    /// 把排队中的聊天/主持人任务移到队首，返回最新队列快照。
    pub async fn promote_queued_job(
        &self,
        room_id: i64,
        job_id: u64,
    ) -> AppResult<QueueSnapshot> {
        match self.queue.promote(room_id, job_id).await {
            Ok(()) => Ok(self.queue.snapshot(room_id)),
            Err(QueueCancelError::NotFound) => {
                Err(AppError::not_found(format!("队列任务不存在：{job_id}")))
            }
            Err(QueueCancelError::Running) => {
                Err(AppError::constraint("该任务已开始运行，不能插队"))
            }
            Err(QueueCancelError::NotCancelable) => {
                Err(AppError::validation("只有聊天/主持人任务支持插队"))
            }
        }
    }

    /// 启动恢复：把上次进程退出时仍未开跑的聊天/主持人任务重新入队。
    ///
    /// 行按 id 升序恢复；每个房间的驱动任务等待上一行登记进房间锁等待
    /// 队列后再派发下一行，保证恢复顺序不受 tokio 调度顺序影响。运行中的
    /// 任务不在此表内，仍由 `recover_interrupted` 标记为中断。
    pub async fn restore_persisted_queue(self: &Arc<Self>) -> AppResult<()> {
        let Some(store) = self.queue.store() else {
            return Ok(());
        };
        let rows = store.list_pending().await?;
        if rows.is_empty() {
            return Ok(());
        }
        let mut by_room: BTreeMap<i64, Vec<PersistedQueueJob>> = BTreeMap::new();
        for row in rows {
            by_room.entry(row.room_id).or_default().push(row);
        }
        for (_, rows) in by_room {
            let service = self.clone();
            tokio::spawn(async move {
                for row in rows {
                    let row_id = row.id;
                    let (waiting, registered) = oneshot::channel();
                    let worker = service.clone();
                    tokio::spawn(async move {
                        if let Err(error) = worker.restore_queue_job(row, waiting).await {
                            tracing::error!(
                                event = "queue_restore_failed",
                                row_id,
                                error = %error.message,
                                "queue restore failed"
                            );
                        }
                    });
                    // 行已失效时 sender 被丢弃，接收端立即返回 Err。
                    match tokio::time::timeout(Duration::from_secs(2), registered).await {
                        Ok(Ok(())) => {}
                        Ok(Err(_)) => {}
                        Err(_) => tracing::warn!(
                            event = "queue_restore_registration_timeout",
                            row_id,
                            "queue restore registration timed out"
                        ),
                    }
                }
            });
        }
        Ok(())
    }

    /// 重建单条恢复任务；房间/智能体缺失、成员已移除或类型不可恢复时清行。
    async fn restore_queue_job(
        &self,
        row: PersistedQueueJob,
        waiting: oneshot::Sender<()>,
    ) -> AppResult<()> {
        let Some(room) = self.rooms.get_by_id(row.room_id).await? else {
            return self.delete_restored_row(row.id).await;
        };
        let Some(agent) = self.agents.get_by_id(row.agent_id).await? else {
            return self.delete_restored_row(row.id).await;
        };
        let Some(kind) = QueueJobKind::parse(&row.kind) else {
            return self.delete_restored_row(row.id).await;
        };
        if !kind.is_persistable() || !room.member_ids.contains(&agent.id) {
            return self.delete_restored_row(row.id).await;
        }

        let options = if kind == QueueJobKind::Moderator {
            RunAgentOptions {
                stream: Some(false),
                moderator_chat: true,
                moderator_trigger_message_id: row.moderator_trigger_message_id,
                source_message_id: row.message_id,
                ..RunAgentOptions::default()
            }
        } else {
            RunAgentOptions {
                source_message_id: row.message_id,
                ..RunAgentOptions::default()
            }
        };
        let info = QueueJobInfo {
            agent_id: Some(agent.id),
            label: row.label.clone(),
            kind,
            cancelable: true,
            message_id: row.message_id,
            instruction: Some(Arc::new(Mutex::new(row.instruction.clone()))),
            ticket: None,
        };
        let instruction_slot = info.instruction.clone().expect("恢复任务必须有指令槽");
        self.queue
            .enqueue_managed_restored(
                row.room_id,
                info,
                PersistJobSpec {
                    row_id: Some(row.id),
                    instruction: row.instruction.clone(),
                    moderator_trigger_message_id: row.moderator_trigger_message_id,
                    message_id: row.message_id,
                },
                waiting,
                || async {
                    let instruction = instruction_slot
                        .lock()
                        .unwrap_or_else(|error| error.into_inner())
                        .clone();
                    self.run_agent(row.room_id, &agent, &instruction, None, &options)
                        .await
                },
            )
            .await?;
        Ok(())
    }

    async fn delete_restored_row(&self, row_id: i64) -> AppResult<()> {
        if let Some(store) = self.queue.store() {
            if let Err(error) = store.delete(row_id).await {
                tracing::warn!(
                    event = "queue_restore_cleanup_failed",
                    row_id,
                    error = %error.message,
                    "queue restore cleanup failed"
                );
            }
        }
        Ok(())
    }

    /// 只读判断该成员是否有可续接的 harness 会话。
    ///
    /// 讨论/裁决在构建提示词前调用：会话已持有上一轮上下文时，只需发送
    /// 增量指令；未开启复用或尚无会话 ID 时仍发送完整提示词。
    pub async fn has_resumable_session(&self, room_id: i64, agent: &Agent) -> AppResult<bool> {
        match &self.session_service {
            Some(service) => service.has_resumable_session(room_id, agent).await,
            None => Ok(false),
        }
    }

    /// 主持人回复落定后的协议动作：提示、讨论、任务或委派。
    async fn run_moderator_actions(
        &self,
        room: &Room,
        moderator: &Agent,
        extraction: ModeratorChatExtraction,
        trigger_message_id: Option<i64>,
    ) -> AppResult<()> {
        for note in &extraction.notes {
            self.post_system_message(room.id, &format!("主持人提示：{note}"), None, None, None)
                .await?;
        }

        match extraction.action {
            ModeratorChatAction::None => {}
            ModeratorChatAction::Delegate(delegation) => {
                let Some(trigger_message_id) = trigger_message_id else {
                    self.post_system_message(
                        room.id,
                        "主持人委派未执行：缺少触发消息。",
                        None,
                        None,
                        None,
                    )
                    .await?;
                    return Ok(());
                };
                self.start_collaboration(room, moderator, trigger_message_id, delegation)
                    .await?;
            }
            ModeratorChatAction::Discussion(draft) => {
                let Some(service) = self.discussion_service() else {
                    self.post_system_message(
                        room.id,
                        "主持人发起讨论失败：讨论处理器未配置",
                        None,
                        None,
                        None,
                    )
                    .await?;
                    return Ok(());
                };
                match service.start(room, moderator, draft).await {
                    Ok(discussion) => service.start_loop(discussion.id),
                    Err(error) => {
                        self.post_system_message(
                            room.id,
                            &format!("主持人发起讨论失败：{}", error.message),
                            None,
                            None,
                            None,
                        )
                        .await?;
                    }
                }
            }
            ModeratorChatAction::Task(draft) => {
                let Some(service) = self.task_service() else {
                    self.post_system_message(
                        room.id,
                        "主持人创建任务失败：任务处理器未配置",
                        None,
                        None,
                        None,
                    )
                    .await?;
                    return Ok(());
                };
                let created = service
                    .create_from_moderator(
                        room.id,
                        moderator.id,
                        crate::services::tasks::ModeratorTaskInput {
                            title: draft.title,
                            description: Some(draft.description),
                            plan: draft.plan,
                        },
                    )
                    .await;
                match created {
                    Ok(task) => {
                        if draft.auto_start {
                            if let Err(error) =
                                service.activate(&task.id.to_string()).await
                            {
                                self.post_system_message(
                                    room.id,
                                    &format!("主持人创建任务失败：{}", error.message),
                                    Some(task.id),
                                    None,
                                    None,
                                )
                                .await?;
                                return Ok(());
                            }
                            if let Some(engine) = self.orchestrator() {
                                engine.start(task.id);
                            }
                        }
                        self.post_system_message(
                            room.id,
                            &format!(
                                "主持人已创建任务 #{}{}",
                                task.id,
                                if draft.auto_start {
                                    " 并启动编排"
                                } else {
                                    "，等待人工启动编排"
                                }
                            ),
                            Some(task.id),
                            None,
                            None,
                        )
                        .await?;
                    }
                    Err(error) => {
                        self.post_system_message(
                            room.id,
                            &format!("主持人创建任务失败：{}", error.message),
                            None,
                            None,
                            None,
                        )
                        .await?;
                    }
                }
            }
        }
        Ok(())
    }

    /// 主持人委派：创建持久化批次并启动第一轮成员运行。
    async fn start_collaboration(
        &self,
        room: &Room,
        moderator: &Agent,
        user_message_id: i64,
        delegation: ModeratorDelegation,
    ) -> AppResult<()> {
        let Some(service) = self.collaborations() else {
            self.post_system_message(
                room.id,
                "主持人委派未执行：服务端未配置委派批次服务。",
                None,
                None,
                None,
            )
            .await?;
            return Ok(());
        };

        if service.store.has_running_for_room(room.id).await? {
            self.post_system_message(
                room.id,
                "已有进行中的委派批次，本次委派未执行。请等待当前批次结束或先停止它。",
                None,
                None,
                None,
            )
            .await?;
            return Ok(());
        }

        let members = self.rooms.list_members(room.id).await?;
        let batch = service
            .store
            .create_batch(CreateCollaborationBatchInput {
                room_id: room.id,
                moderator_agent_id: moderator.id,
                user_message_id,
                max_rounds: DEFAULT_COLLABORATION_MAX_ROUNDS,
            })
            .await?;

        let mut assignments = Vec::new();
        for item in delegation.assignments {
            if !members.iter().any(|member| member.id == item.agent_id) {
                self.post_system_message(
                    room.id,
                    &format!(
                        "主持人委派已跳过：智能体 #{} 已不在房间中",
                        item.agent_id
                    ),
                    None,
                    None,
                    Some(MessageCollaboration {
                        batch_id: batch.id,
                        round: 1,
                        role: CollaborationMessageRole::System,
                    }),
                )
                .await?;
                continue;
            }
            assignments.push(
                service
                    .store
                    .add_assignment(AddCollaborationAssignmentInput {
                        batch_id: batch.id,
                        round: 1,
                        agent_id: item.agent_id,
                        instruction: item.instruction,
                    })
                    .await?,
            );
        }

        if assignments.is_empty() {
            if let Some(failed) = service
                .store
                .finish(
                    batch.id,
                    FinishCollaborationBatchInput {
                        status: CollaborationStatus::Failed,
                        stop_reason: CollaborationStopReason::InternalError,
                        summary: Some("没有可执行的成员指派。".to_string()),
                    },
                )
                .await?
            {
                service.broadcast_batch(&failed);
                self.post_system_message(
                    room.id,
                    "主持人委派未执行：没有可执行的成员。",
                    None,
                    None,
                    Some(MessageCollaboration {
                        batch_id: batch.id,
                        round: 1,
                        role: CollaborationMessageRole::System,
                    }),
                )
                .await?;
            }
            return Ok(());
        }

        if let Some(created) = service.store.get_by_id(batch.id).await? {
            service.broadcast_batch(&created);
        }
        self.spawn_collaboration_round(
            room.clone(),
            moderator.clone(),
            batch.id,
            assignments,
            delegation.summary,
        );
        Ok(())
    }

    fn spawn_collaboration_round(
        &self,
        room: Room,
        moderator: Agent,
        batch_id: i64,
        assignments: Vec<CollaborationAssignment>,
        summary: String,
    ) {
        let chat = self.clone();
        tokio::spawn(async move {
            if let Err(error) = chat
                .run_collaboration_round(room, moderator, batch_id, assignments, summary)
                .await
            {
                let _ = chat
                    .fail_batch(batch_id, CollaborationStopReason::InternalError, &error.message)
                    .await;
            }
        });
    }

    async fn run_collaboration_round(
        &self,
        room: Room,
        moderator: Agent,
        batch_id: i64,
        assignments: Vec<CollaborationAssignment>,
        summary: String,
    ) -> AppResult<()> {
        let Some(service) = self.collaborations() else {
            return Ok(());
        };
        let members = self.rooms.list_members(room.id).await?;

        for assignment in assignments {
            let Some(member) = members.iter().find(|member| member.id == assignment.agent_id) else {
                service
                    .store
                    .update_assignment(
                        assignment.id,
                        UpdateCollaborationAssignmentInput {
                            status: Some(CollaborationAssignmentStatus::Skipped),
                            error: Some(Some("成员已不在房间".to_string())),
                            finished_at: Some(Some(crate::domain::now_ms())),
                            ..UpdateCollaborationAssignmentInput::default()
                        },
                    )
                    .await?;
                continue;
            };

            // 先标记 running，让批次卡片在运行期间可见。
            if let Some(updated) = service
                .store
                .update_assignment(
                    assignment.id,
                    UpdateCollaborationAssignmentInput {
                        status: Some(CollaborationAssignmentStatus::Running),
                        ..UpdateCollaborationAssignmentInput::default()
                    },
                )
                .await?
            {
                let _ = updated;
                if let Some(batch) = service.store.get_by_id(batch_id).await? {
                    service.broadcast_batch(&batch);
                }
            }

            let instruction = build_delegated_instruction(
                &ChatAssignment {
                    agent_id: assignment.agent_id,
                    instruction: assignment.instruction.clone(),
                },
                &summary,
            );
            let options = RunAgentOptions {
                collaboration: Some(MessageCollaboration {
                    batch_id,
                    round: assignment.round,
                    role: CollaborationMessageRole::Assignment,
                }),
                ..RunAgentOptions::default()
            };
            let guard_store = service.store.clone();
            let run = self
                .run_agent_queued_checked(
                    room.id,
                    member,
                    &instruction,
                    None,
                    options,
                    None,
                    move || {
                        let store = guard_store.clone();
                        async move {
                            matches!(
                                store.get_by_id(batch_id).await,
                                Ok(Some(current))
                                    if current.status == CollaborationStatus::Running
                                        && !current.stop_requested
                            )
                        }
                    },
                )
                .await;

            let now = crate::domain::now_ms();
            let patch = match run {
                Ok(None) => UpdateCollaborationAssignmentInput {
                    status: Some(CollaborationAssignmentStatus::Skipped),
                    error: Some(Some("批次已停止".to_string())),
                    finished_at: Some(Some(now)),
                    ..UpdateCollaborationAssignmentInput::default()
                },
                Ok(Some(run)) => {
                    let message_id = self.last_reply_message_id(run.id).await?;
                    if run.status == RunStatus::Succeeded {
                        UpdateCollaborationAssignmentInput {
                            status: Some(CollaborationAssignmentStatus::Succeeded),
                            run_id: Some(Some(run.id)),
                            message_id: Some(message_id),
                            finished_at: Some(Some(now)),
                            ..UpdateCollaborationAssignmentInput::default()
                        }
                    } else {
                        UpdateCollaborationAssignmentInput {
                            status: Some(CollaborationAssignmentStatus::Failed),
                            run_id: Some(Some(run.id)),
                            message_id: Some(message_id),
                            error: Some(Some(
                                run.error.unwrap_or_else(|| "运行失败".to_string()),
                            )),
                            finished_at: Some(Some(now)),
                            ..UpdateCollaborationAssignmentInput::default()
                        }
                    }
                }
                Err(error) => UpdateCollaborationAssignmentInput {
                    status: Some(CollaborationAssignmentStatus::Failed),
                    error: Some(Some(error.message)),
                    finished_at: Some(Some(now)),
                    ..UpdateCollaborationAssignmentInput::default()
                },
            };
            service.store.update_assignment(assignment.id, patch).await?;
            if let Some(batch) = service.store.get_by_id(batch_id).await? {
                service.broadcast_batch(&batch);
            }
        }

        self.on_round_settled(batch_id, moderator).await
    }

    async fn last_reply_message_id(&self, run_id: i64) -> AppResult<Option<i64>> {
        Ok(self
            .messages
            .list_by_run(run_id)
            .await?
            .into_iter()
            .rev()
            .find(|message| message.kind == MessageKind::Reply)
            .map(|message| message.id))
    }

    async fn on_round_settled(&self, batch_id: i64, moderator: Agent) -> AppResult<()> {
        let Some(service) = self.collaborations() else {
            return Ok(());
        };
        let Some(batch) = service.store.get_by_id(batch_id).await? else {
            return Ok(());
        };
        if batch.status != CollaborationStatus::Running {
            return Ok(());
        }
        if batch.stop_requested {
            self.finish_batch_stopped(&batch).await?;
            return Ok(());
        }
        self.schedule_review(batch_id, moderator).await
    }

    async fn schedule_review(&self, batch_id: i64, moderator: Agent) -> AppResult<()> {
        let Some(service) = self.collaborations() else {
            return Ok(());
        };
        let Some(batch) = service.store.get_by_id(batch_id).await? else {
            return Ok(());
        };
        if batch.status != CollaborationStatus::Running {
            return Ok(());
        }
        if batch.stop_requested {
            self.finish_batch_stopped(&batch).await?;
            return Ok(());
        }
        if !service
            .store
            .claim_review(batch.id, batch.current_round)
            .await?
        {
            return Ok(());
        }

        let Some(room) = self.rooms.get_by_id(batch.room_id).await? else {
            self.fail_batch(
                batch.id,
                CollaborationStopReason::InternalError,
                "委派批次所在房间已不存在。",
            )
            .await?;
            return Ok(());
        };

        let results = self.build_round_review_results(&batch).await?;
        let user_request = self
            .messages
            .get_by_id(batch.user_message_id)
            .await?
            .map(|message| message.content)
            .unwrap_or_default();
        let members = self.rooms.list_members(room.id).await?;
        let instruction = build_round_review_instruction(
            &room,
            &moderator,
            &members,
            &batch,
            &user_request,
            &results,
        );

        let parsed: Arc<Mutex<Option<ParsedRoundReview>>> = Arc::new(Mutex::new(None));
        let slot = parsed.clone();
        let moderator_for_parse = moderator.clone();
        let members_for_parse = members.clone();
        let batch_for_parse = batch.clone();
        let finalize: FinalizeFn = Arc::new(move |raw| {
            let review = parse_round_review(
                raw,
                &moderator_for_parse,
                &members_for_parse,
                batch_for_parse.current_round,
                batch_for_parse.max_rounds,
            );
            let content = review.review.summary.clone();
            *slot.lock().unwrap_or_else(|error| error.into_inner()) = Some(review);
            Ok(FinalizedContent {
                content,
                discussion: None,
            })
        });

        let options = RunAgentOptions {
            stream: Some(false),
            skip_room_context: true,
            collaboration: Some(MessageCollaboration {
                batch_id: batch.id,
                round: batch.current_round,
                role: CollaborationMessageRole::Summary,
            }),
            finalize: Some(finalize),
            ..RunAgentOptions::default()
        };
        let guard_store = service.store.clone();
        let run = self
            .run_agent_queued_checked(room.id, &moderator, &instruction, None, options, None, move || {
                let store = guard_store.clone();
                async move {
                    matches!(
                        store.get_by_id(batch_id).await,
                        Ok(Some(current)) if current.status == CollaborationStatus::Running
                    )
                }
            })
            .await?;

        let Some(run) = run else {
            if let Some(current) = service.store.get_by_id(batch_id).await? {
                if current.status == CollaborationStatus::Running && current.stop_requested {
                    self.finish_batch_stopped(&current).await?;
                }
            }
            return Ok(());
        };

        if let Some(updated) = service.store.set_review_run_id(batch_id, run.id).await? {
            service.broadcast_batch(&updated);
        }

        if run.status != RunStatus::Succeeded {
            self.fail_batch(
                batch_id,
                CollaborationStopReason::ModeratorFailed,
                "主持人复核运行失败，委派批次已终止。",
            )
            .await?;
            return Ok(());
        }

        let Some(parsed_review) = parsed.lock().unwrap_or_else(|error| error.into_inner()).take()
        else {
            self.fail_batch(
                batch_id,
                CollaborationStopReason::ModeratorFailed,
                "主持人复核输出无法解析，委派批次已终止。",
            )
            .await?;
            return Ok(());
        };
        for note in &parsed_review.notes {
            self.post_batch_system_message(&batch, &format!("主持人提示：{note}"))
                .await?;
        }
        self.apply_round_review(batch_id, moderator, parsed_review)
            .await
    }

    async fn build_round_review_results(
        &self,
        batch: &CollaborationBatch,
    ) -> AppResult<Vec<RoundReviewMemberResult>> {
        let mut results = Vec::new();
        for assignment in batch
            .assignments
            .iter()
            .filter(|assignment| assignment.round == batch.current_round)
        {
            let member = self.agents.get_by_id(assignment.agent_id).await?;
            let output = match assignment.message_id {
                Some(message_id) => self
                    .messages
                    .get_by_id(message_id)
                    .await?
                    .map(|message| message.content)
                    .unwrap_or_default(),
                None => String::new(),
            };
            results.push(RoundReviewMemberResult {
                agent_id: assignment.agent_id,
                name: member
                    .map(|member| member.name)
                    .unwrap_or_else(|| format!("智能体#{}", assignment.agent_id)),
                status: assignment.status,
                instruction: assignment.instruction.clone(),
                output,
                error: assignment.error.clone(),
            });
        }
        Ok(results)
    }

    async fn apply_round_review(
        &self,
        batch_id: i64,
        moderator: Agent,
        parsed: ParsedRoundReview,
    ) -> AppResult<()> {
        let Some(service) = self.collaborations() else {
            return Ok(());
        };
        let Some(batch) = service.store.get_by_id(batch_id).await? else {
            return Ok(());
        };
        if batch.status != CollaborationStatus::Running {
            return Ok(());
        }
        if batch.stop_requested {
            self.finish_batch_stopped(&batch).await?;
            return Ok(());
        }

        if parsed.review.decision == "stop" {
            if let Some(finished) = service
                .store
                .finish(
                    batch_id,
                    FinishCollaborationBatchInput {
                        status: CollaborationStatus::Completed,
                        stop_reason: parsed
                            .stop_reason
                            .unwrap_or(CollaborationStopReason::ModeratorStop),
                        summary: Some(parsed.review.summary),
                    },
                )
                .await?
            {
                service.broadcast_batch(&finished);
            }
            return Ok(());
        }

        if batch.current_round >= batch.max_rounds {
            if let Some(finished) = service
                .store
                .finish(
                    batch_id,
                    FinishCollaborationBatchInput {
                        status: CollaborationStatus::Completed,
                        stop_reason: CollaborationStopReason::MaxRounds,
                        summary: Some(parsed.review.summary),
                    },
                )
                .await?
            {
                service.broadcast_batch(&finished);
            }
            return Ok(());
        }

        let Some(room) = self.rooms.get_by_id(batch.room_id).await? else {
            self.fail_batch(
                batch_id,
                CollaborationStopReason::InternalError,
                "委派批次所在房间已不存在。",
            )
            .await?;
            return Ok(());
        };

        let next_round = batch.current_round + 1;
        // 下一轮成员通过增量看到本轮全文；这里再补一条精简的轮次结论，
        // 不新增逐发言主持人调用。
        let round_summary: String = parsed.review.summary.chars().take(2_000).collect();
        let mut next_assignments = Vec::new();
        for item in parsed.review.next_assignments {
            next_assignments.push(
                service
                    .store
                    .add_assignment(AddCollaborationAssignmentInput {
                        batch_id,
                        round: next_round,
                        agent_id: item.agent_id,
                        instruction: item.instruction,
                    })
                    .await?,
            );
        }
        service.store.advance_round(batch_id, next_round).await?;
        if let Some(advanced) = service.store.get_by_id(batch_id).await? {
            service.broadcast_batch(&advanced);
        }
        self.spawn_collaboration_round(room, moderator, batch_id, next_assignments, round_summary);
        Ok(())
    }

    async fn finish_batch_stopped(&self, batch: &CollaborationBatch) -> AppResult<()> {
        let Some(service) = self.collaborations() else {
            return Ok(());
        };
        let Some(finished) = service
            .store
            .finish(
                batch.id,
                FinishCollaborationBatchInput {
                    status: CollaborationStatus::Stopped,
                    stop_reason: CollaborationStopReason::UserStop,
                    summary: Some("用户停止了委派批次。".to_string()),
                },
            )
            .await?
        else {
            return Ok(());
        };
        service.broadcast_batch(&finished);
        self.post_batch_system_message(&finished, "主持人委派已停止。")
            .await
            .map(|_| ())
    }

    async fn fail_batch(
        &self,
        batch_id: i64,
        reason: CollaborationStopReason,
        message: &str,
    ) -> AppResult<()> {
        let Some(service) = self.collaborations() else {
            return Ok(());
        };
        let Some(finished) = service
            .store
            .finish(
                batch_id,
                FinishCollaborationBatchInput {
                    status: CollaborationStatus::Failed,
                    stop_reason: reason,
                    summary: Some(message.to_string()),
                },
            )
            .await?
        else {
            return Ok(());
        };
        service.broadcast_batch(&finished);
        self.post_batch_system_message(&finished, message)
            .await
            .map(|_| ())
    }

    async fn post_batch_system_message(
        &self,
        batch: &CollaborationBatch,
        content: &str,
    ) -> AppResult<Message> {
        self.post_system_message(
            batch.room_id,
            content,
            None,
            None,
            Some(MessageCollaboration {
                batch_id: batch.id,
                round: batch.current_round,
                role: CollaborationMessageRole::System,
            }),
        )
        .await
    }

    fn collaborations(&self) -> Option<Arc<CollaborationService>> {
        self.collaborations
            .read()
            .unwrap_or_else(|error| error.into_inner())
            .clone()
    }

    fn orchestrator(&self) -> Option<Arc<OrchestratorEngine>> {
        self.orchestrator
            .read()
            .unwrap_or_else(|error| error.into_inner())
            .as_ref()
            .and_then(Weak::upgrade)
    }

    fn discussion_service(&self) -> Option<Arc<DiscussionService>> {
        self.discussion_service
            .read()
            .unwrap_or_else(|error| error.into_inner())
            .as_ref()
            .and_then(Weak::upgrade)
    }

    fn task_service(&self) -> Option<Arc<TaskService>> {
        self.task_service
            .read()
            .unwrap_or_else(|error| error.into_inner())
            .as_ref()
            .and_then(Weak::upgrade)
    }

    /// 系统消息与聊天共用落库/广播路径。
    pub async fn post_system_message(
        &self,
        room_id: i64,
        content: &str,
        task_id: Option<i64>,
        discussion: Option<MessageDiscussion>,
        collaboration: Option<MessageCollaboration>,
    ) -> AppResult<Message> {
        self.require_room(room_id).await?;
        let message = self
            .messages
            .append(
                AppendMessageInput::final_message(
                    room_id,
                    MessageSenderType::System,
                    None,
                    content,
                )
                .with_task(task_id)
                .with_discussion(discussion)
                .with_collaboration(collaboration),
            )
            .await?;
        self.broadcast(room_id, RoomEvent::MessageFinal {
            room_id,
            message: message.clone(),
        });
        Ok(message)
    }

    fn broadcast(&self, room_id: i64, event: RoomEvent) {
        (self.broadcast)(room_id, &event);
    }

    fn record_activity(
        &self,
        room_id: i64,
        run_id: i64,
        kind: RunActivityKind,
        title: &str,
        detail: Option<&str>,
    ) {
        let activity = self.activity.record(run_id, kind, title, detail);
        self.broadcast(room_id, RoomEvent::RunActivity {
            room_id,
            activity,
        });
    }

    async fn require_room(&self, room_id: i64) -> AppResult<Room> {
        self.rooms
            .get_by_id(room_id)
            .await?
            .ok_or_else(|| AppError::not_found(format!("房间不存在：{room_id}")))
    }

}

/// 根据运行选项推导队列展示信息；普通聊天与主持人可取消，其余不可取消。
fn queue_job_info(
    agent: &Agent,
    task_id: Option<i64>,
    options: &RunAgentOptions,
    instruction: Option<Arc<Mutex<String>>>,
) -> QueueJobInfo {
    let kind = if options.discussion.is_some() {
        QueueJobKind::Discussion
    } else if options.collaboration.is_some() {
        QueueJobKind::Collaboration
    } else if task_id.is_some() {
        QueueJobKind::Task
    } else if options.moderator_chat {
        QueueJobKind::Moderator
    } else {
        QueueJobKind::Chat
    };
    let editable = matches!(kind, QueueJobKind::Chat | QueueJobKind::Moderator);
    QueueJobInfo {
        agent_id: Some(agent.id),
        label: agent.name.clone(),
        kind,
        cancelable: editable,
        message_id: editable.then_some(options.source_message_id).flatten(),
        instruction: editable.then_some(instruction).flatten(),
        ticket: None,
    }
}

/// 解析消息附件 id：缺省为空；只接受正整数数组。
fn parse_attachment_ids(value: Option<&Value>) -> AppResult<Vec<i64>> {
    match value {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(items)) => items
            .iter()
            .map(|item| {
                crate::services::as_positive_id(item)
                    .ok_or_else(|| AppError::validation("attachmentIds 必须是正整数数组"))
            })
            .collect(),
        Some(_) => Err(AppError::validation("attachmentIds 必须是正整数数组")),
    }
}

/// 解析普通消息的回复目标；缺省与 null 都表示不回复。
fn parse_reply_to_id(value: Option<&Value>) -> AppResult<Option<i64>> {
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(item) => crate::services::as_positive_id(item)
            .map(Some)
            .ok_or_else(|| AppError::validation("replyToId 必须是正整数")),
    }
}

/// 解析发送幂等键：缺省与 null 表示不启用；显式传入时必须是
/// 去首尾空白后 1–128 字符的字符串。
fn parse_idempotency_key(value: Option<&Value>) -> AppResult<Option<String>> {
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(raw)) => {
            let key = raw.trim();
            if key.is_empty() {
                return Err(AppError::validation(
                    "idempotencyKey 必须是非空字符串",
                ));
            }
            if key.chars().count() > IDEMPOTENCY_KEY_MAX_CHARS {
                return Err(AppError::validation(format!(
                    "idempotencyKey 不能超过 {IDEMPOTENCY_KEY_MAX_CHARS} 字符"
                )));
            }
            Ok(Some(key.to_string()))
        }
        Some(_) => Err(AppError::validation("idempotencyKey 必须是非空字符串")),
    }
}

/// 幂等重放的统一返回：同键必须对应同一条消息，payload 变化返回 409。
fn replayed_message_result(
    existing: Message,
    content: &str,
    reply_to_id: Option<i64>,
) -> AppResult<HandleUserMessageResult> {
    if existing.content != content || existing.reply_to_message_id != reply_to_id {
        return Err(AppError::constraint(
            "idempotencyKey 已用于另一条不同的消息",
        ));
    }
    Ok(HandleUserMessageResult {
        user_message: existing,
        idempotent_replay: true,
    })
}

/// 审批结果的展示文案：优先使用所选选项的标签。
fn interaction_decision_label(
    request: Option<&InteractionRequest>,
    decision: &InteractionDecision,
) -> String {
    match decision {
        InteractionDecision::Selected { option_id } => {
            let label = request
                .and_then(|request| {
                    request
                        .options
                        .iter()
                        .find(|option| &option.id == option_id)
                })
                .map(|option| option.label.as_str());
            match label {
                Some(label) => format!("已选择：{label}"),
                None => format!("已选择：{option_id}"),
            }
        }
        InteractionDecision::Cancelled => "已取消（超时或运行结束）".to_string(),
        InteractionDecision::Declined => "已拒绝".to_string(),
    }
}

/// 按字符数截断，避免把多字节字符切成非法 UTF-8。
fn truncate_chars(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text.to_string();
    }
    let keep = limit.saturating_sub(1);
    let mut truncated: String = text.chars().take(keep).collect();
    truncated.push('…');
    truncated
}

/// 把被回复消息压成一行引用，作为本轮指令的上下文前缀。
fn reply_context(content: &str, target: &Message, sender_label: &str) -> String {
    let flattened = target.content.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chars = flattened.chars();
    let snippet: String = chars.by_ref().take(120).collect();
    let ellipsis = if chars.next().is_some() { "…" } else { "" };
    format!("（回复 {sender_label}：{snippet}{ellipsis}）\n{content}")
}

/// 解析消息中的 @提及，只返回房间成员，按文本出现顺序去重。
pub fn parse_mentions(content: &str, members: &[Agent]) -> Vec<Agent> {
    if members.is_empty() || !content.contains('@') {
        return Vec::new();
    }

    let mut names: Vec<(&str, &Agent)> = members
        .iter()
        .map(|member| (member.name.as_str(), member))
        .collect();
    // 长名称优先，避免短名称成为长名称的前缀时抢占匹配。
    names.sort_by(|left, right| right.0.chars().count().cmp(&left.0.chars().count()));

    let mut seen = HashSet::new();
    let mut mentioned = Vec::new();
    let mut offset = 0_usize;
    while offset < content.len() {
        let Some(character) = content[offset..].chars().next() else {
            break;
        };
        if character != '@' {
            offset += character.len_utf8();
            continue;
        }

        let rest_start = offset + character.len_utf8();
        let rest = &content[rest_start..];
        let matched = names.iter().find(|(name, _)| {
            rest.starts_with(*name) && is_mention_boundary(&rest[name.len()..])
        });
        let Some((name, agent)) = matched else {
            offset = rest_start;
            continue;
        };

        if seen.insert(agent.id) {
            mentioned.push((*agent).clone());
        }
        offset = rest_start + name.len();
    }
    mentioned
}

fn is_mention_boundary(rest: &str) -> bool {
    match rest.chars().next() {
        None => true,
        Some(character) => {
            character.is_whitespace() || MENTION_TERMINATORS.contains(character)
        }
    }
}

/// 用户是否在请求「继续刚才中断的事」。
///
/// 只接受短指令本身，避免「继续优化接口」这类新请求误触发续跑。
fn is_resume_intent(content: &str) -> bool {
    matches!(
        content.trim().to_lowercase().as_str(),
        "继续"
            | "继续吧"
            | "继续讨论"
            | "接着"
            | "接着来"
            | "接着继续"
            | "重试"
            | "重试一下"
            | "continue"
    )
}

fn parse_run_limit(raw: Option<&str>) -> i64 {
    let Some(text) = raw else {
        return RUN_LIST_DEFAULT_LIMIT as i64;
    };
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return RUN_LIST_DEFAULT_LIMIT as i64;
    }
    match text.parse::<i64>() {
        Ok(value) if value > 0 => value.min(RUN_LIST_MAX_LIMIT as i64),
        _ => RUN_LIST_DEFAULT_LIMIT as i64,
    }
}

fn apply_message_update(
    existing: &Message,
    content: &str,
    status: MessageStatus,
    kind: MessageKind,
) -> Message {
    Message {
        content: content.to_string(),
        status,
        kind,
        ..existing.clone()
    }
}

/// 会话投递判断使用的稳定短 hash；只比较相等性，不做密码学用途。
fn hash_text(value: &str) -> String {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    value.hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}

/// 运行活动快照类型在 chat 内部通过 registry 产出；此别名避免调用方误用。
pub type ChatRunActivity = RunActivity;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::agent::HarnessKind;

    fn agent(id: i64, name: &str) -> Agent {
        Agent {
            id,
            name: name.to_string(),
            persona: String::new(),
            harness: HarnessKind::Fake,
            model_config: None,
            builtin_role: None,
            custom_harness_id: None,
            workspace_dir: None,
            created_at: 0,
        }
    }

    #[test]
    fn parses_mentions_longest_first_and_deduped() {
        let members = vec![agent(1, "a"), agent(2, "ab"), agent(3, "小明")];
        assert_eq!(
            parse_mentions("@ab 与 @a 和 @小明，再来一次 @a", &members)
                .iter()
                .map(|value| value.id)
                .collect::<Vec<_>>(),
            vec![2, 1, 3]
        );
        assert!(parse_mentions("@abc", &members).is_empty());
        assert!(parse_mentions("邮箱 a@b.com", &members).is_empty());
    }

    #[test]
    fn mention_boundaries_include_punctuation_and_end() {
        let members = vec![agent(1, "小明")];
        assert_eq!(parse_mentions("@小明", &members).len(), 1);
        assert_eq!(parse_mentions("@小明。", &members).len(), 1);
        assert_eq!(parse_mentions("@小明abc", &members).len(), 0);
    }

    #[test]
    fn parses_run_limits() {
        assert_eq!(parse_run_limit(None), 20);
        assert_eq!(parse_run_limit(Some("abc")), 20);
        assert_eq!(parse_run_limit(Some("0")), 20);
        assert_eq!(parse_run_limit(Some("7")), 7);
        assert_eq!(parse_run_limit(Some("999")), 100);
    }

    #[test]
    fn resume_intent_only_matches_short_continuations() {
        for text in ["继续", " 继续吧 ", "继续讨论", "接着", "重试", "Continue"] {
            assert!(is_resume_intent(text), "应命中：{text}");
        }
        for text in ["继续优化接口", "继续讨论一下团购券接口", "重试一下数据库", "新的请求"] {
            assert!(!is_resume_intent(text), "不应命中：{text}");
        }
    }

    fn reply_target(content: &str) -> Message {
        Message {
            id: 7,
            room_id: 1,
            seq: 3,
            sender_type: MessageSenderType::Agent,
            sender_agent_id: Some(2),
            status: MessageStatus::Final,
            kind: MessageKind::Reply,
            run_id: None,
            content: content.to_string(),
            task_id: None,
            reply_to_message_id: None,
            discussion: None,
            collaboration: None,
            attachments: Vec::new(),
            reactions: Vec::new(),
            created_at: 0,
        }
    }

    #[test]
    fn reply_context_flattens_and_truncates_reference() {
        let target = reply_target(&format!("第一行\n\n  第二行 {}", "长".repeat(130)));
        let instruction = reply_context("请解释这里", &target, "小明");
        assert!(instruction.starts_with("（回复 小明：第一行 第二行 "));
        assert!(instruction.ends_with("…）\n请解释这里"));
        let quote_line = instruction.lines().next().unwrap();
        let snippet = quote_line
            .strip_prefix("（回复 小明：")
            .unwrap()
            .strip_suffix("）")
            .unwrap();
        // 120 字摘要 + 一个省略号。
        assert_eq!(snippet.chars().count(), 121);
    }

    #[test]
    fn reply_context_keeps_short_reference_unchanged() {
        let instruction = reply_context("继续", &reply_target("原消息"), "我");
        assert_eq!(instruction, "（回复 我：原消息）\n继续");
    }

    #[test]
    fn parse_reply_to_id_accepts_only_positive_integers() {
        assert_eq!(parse_reply_to_id(None).unwrap(), None);
        assert_eq!(parse_reply_to_id(Some(&Value::Null)).unwrap(), None);
        assert_eq!(
            parse_reply_to_id(Some(&serde_json::json!(12))).unwrap(),
            Some(12)
        );
        assert!(parse_reply_to_id(Some(&serde_json::json!(0))).is_err());
        assert!(parse_reply_to_id(Some(&serde_json::json!(-1))).is_err());
        assert!(parse_reply_to_id(Some(&serde_json::json!(1.5))).is_err());
        assert!(parse_reply_to_id(Some(&serde_json::json!("12"))).is_err());
    }
}
