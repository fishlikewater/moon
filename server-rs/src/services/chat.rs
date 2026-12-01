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

    /// 执行一次智能体运行。
    ///
    /// 调用方负责用 `RoomRunQueue` 保证同房间串行；本方法只负责单次运行的
    /// 持久化、流式广播与失败可见化，不吞掉失败。
    pub async fn run_agent(
        &self,
        room_id: i64,
        agent: &Agent,
        instruction: &str,
        task_id: Option<i64>,
        options: &RunAgentOptions,
    ) -> AppResult<AgentRun> {
        let room = self.require_room(room_id).await?;

        // 复用会话时 harness 侧已持有对话上下文，只补它尚未看过的房间增量；
        // 首次复用（尚无 harness 会话 ID）先注入一次最近历史作为 bootstrap。
        let run_session = match &self.session_service {
            Some(service) => service.resolve_run_session(room_id, agent).await?,
            None => None,
        };
        let session_state = run_session.as_ref().map(|session| SessionHistoryState {
            session_id: Some(session.id),
            has_harness_session: session.context.harness_session_id.is_some(),
            last_context_message_id: session.context.last_context_message_id,
            system_prompt_hash: session.context.system_prompt_hash.clone(),
        });
        let loaded = self
            .load_history(room_id, agent, session_state.as_ref(), options.skip_room_context)
            .await?;
        let system_prompt = if options.skip_room_context {
            None
        } else {
            let profile = if agent.builtin_role.is_some() {
                self.agent_profiles.empty(agent.id)
            } else {
                self.agent_profiles.load(agent.id).await?
            };
            Some(compose_system_prompt(&room, agent, &profile))
        };
        let system_prompt_hash = system_prompt.as_deref().map(hash_text);
        let system_prompt_delivered = match (&system_prompt_hash, session_state.as_ref()) {
            (Some(hash), Some(session)) => {
                session.system_prompt_hash.as_deref() == Some(hash.as_str())
            }
            _ => false,
        };
        let prompt = self
            .build_prompt(
                &room,
                agent,
                &loaded.recent,
                &loaded.older_unread,
                instruction,
                options,
            )
            .await?;
        let streaming = options.stream.unwrap_or(true);
        let discussion = options.discussion.map(|reference| MessageDiscussion {
            discussion_id: reference.discussion_id,
            round: reference.round,
            stance: None,
            reply_to_message_id: None,
            stop_vote: None,
            stop_reason: None,
        });
        let collaboration = options.collaboration.clone();

        let model_id = agent
            .model_config
            .as_ref()
            .and_then(|config| config.get("model"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|model| !model.is_empty())
            .map(str::to_string);
        let model_price_micros = match &model_id {
            Some(model) => match self.model_prices.get(model).await {
                Ok(price) => price.map(|price| price.price_per_million_micros),
                Err(error) => {
                    // 单价只影响成本展示，读取失败不能阻塞运行。
                    tracing::warn!(
                        event = "model_price_lookup_failed",
                        model_id = %model,
                        error = %error.message
                    );
                    None
                }
            },
            None => None,
        };
        let run = self
            .runs
            .create(crate::store::runs::CreateRunInput {
                room_id,
                agent_id: agent.id,
                task_id,
                prompt: prompt.clone(),
                model_id,
                model_price_micros,
            })
            .await?;
        let (cancel_flag, _cancel_guard) = self.begin_cancel(run.id);
        let placeholder = self
            .messages
            .append(AppendMessageInput {
                room_id,
                sender_type: MessageSenderType::Agent,
                sender_agent_id: Some(agent.id),
                content: String::new(),
                status: MessageStatus::Streaming,
                kind: MessageKind::Reply,
                run_id: Some(run.id),
                task_id,
                reply_to_message_id: None,
                discussion: discussion.clone(),
                collaboration: collaboration.clone(),
            })
            .await?;

        let started_at = Instant::now();
        tracing::info!(
            event = "agent_run_started",
            room_id,
            agent_id = agent.id,
            run_id = run.id,
            message_id = placeholder.id,
            "agent run started"
        );
        self.broadcast(room_id, RoomEvent::RunStarted {
            room_id,
            run_id: run.id,
            agent_id: agent.id,
            message_id: placeholder.id,
            message: placeholder.clone(),
        });

        let mut current_message = placeholder;
        let mut writer = StreamingWriter::new(
            &self.messages,
            &self.broadcast,
            room_id,
            current_message.id,
        );
        let progress_enabled = options.progress.unwrap_or(!options.moderator_chat);

        let mut segment = String::new();
        let mut progress_count = 0_usize;
        let mut shown_progress = String::new();
        let mut final_text: Option<String> = None;
        let mut failure: Option<(RunFailureKind, String)> = None;
        let mut reasoning_buffer = String::new();
        let mut tool_names: HashMap<String, String> = HashMap::new();
        let mut seen_tool_calls: HashSet<String> = HashSet::new();

        let flush_reasoning = |buffer: &mut String| {
            let text = buffer.trim();
            if text.is_empty() {
                buffer.clear();
                return;
            }
            let detail = text.to_string();
            buffer.clear();
            let activity = self.activity.record(
                run.id,
                RunActivityKind::Reasoning,
                "思考",
                Some(&detail),
            );
            self.broadcast(room_id, RoomEvent::RunActivity {
                room_id,
                activity,
            });
        };

        // 检查点在适配器分支内确定工作区，流结束后仍要用同一路径。
        let mut checkpoint_workspace: Option<std::path::PathBuf> = None;
        let mut checkpoint_before: Option<String> = None;
        let adapter = (self.adapter_factory)(agent);
        let mut cancelled = false;
        match adapter {
            Err(error) => {
                failure = Some((classify_app_error(&error), error.message));
            }
            Ok(adapter) => {
                let members = self.rooms.list_members(room_id).await?;
                let agent_workspace = match agent.workspace_dir.as_deref() {
                    Some(dir) => match tokio::fs::metadata(dir).await {
                        Ok(metadata) if metadata.is_dir() => Some(dir.to_string()),
                        _ => {
                            tracing::warn!(dir, "智能体工作区不可用，回退房间主工作区");
                            None
                        }
                    },
                    None => None,
                };
                let task_workspace = match task_id {
                    Some(task_id) => self
                        .task_worktree(&room, task_id)
                        .await
                        .map(|path| path.to_string_lossy().into_owned()),
                    None => None,
                };
                let workspace_dir = task_workspace
                    .or(agent_workspace)
                    .unwrap_or_else(|| room.workspace_dir.clone());
                let mut additional_directories: Vec<String> = Vec::new();
                let mut candidates: Vec<&String> = room.workspace_dirs.iter().collect();
                candidates.extend(
                    members
                        .iter()
                        .filter_map(|member| member.workspace_dir.as_ref()),
                );
                for dir in candidates {
                    if dir == &workspace_dir || additional_directories.contains(dir) {
                        continue;
                    }
                    if tokio::fs::metadata(dir)
                        .await
                        .map(|metadata| metadata.is_dir())
                        .unwrap_or(false)
                    {
                        additional_directories.push(dir.clone());
                    }
                }
                // 运行前检查点：只对 Git 工作区生效；失败降级为 warn，不影响运行。
                checkpoint_workspace = Some(std::path::PathBuf::from(&workspace_dir));
                if let Some(workspace) = checkpoint_workspace.as_ref() {
                    checkpoint_before =
                        self.checkpoint_snapshot(workspace, run.id, "before", None).await;
                }
                let run_config = self
                    .settings
                    .with_harness_bin_override(agent.harness, agent.model_config.clone())
                    .await?;
                let input = RunInput {
                    prompt,
                    workspace_dir,
                    additional_directories,
                    config: run_config,
                    session: run_session.as_ref().map(|session| session.context.clone()),
                    system_prompt: system_prompt.clone(),
                    system_prompt_delivered,
                    permission_mode: Some(room.permission_mode),
                    timeout: self.settings.run_timeout().await?,
                };
                let interactions = self.interactions.begin(room_id, run.id);
                let broker: Arc<dyn crate::domain::interaction::InteractionBroker> =
                    Arc::new(interactions.clone());
                let mut pending_interactions: HashMap<String, InteractionRequest> = HashMap::new();
                let mut stream = adapter.run_with_interactions(
                    input,
                    Some(broker),
                    Some(Arc::clone(&cancel_flag)),
                );
                let mut cancel_tick = tokio::time::interval(RUN_CANCEL_POLL);
                loop {
                    let item = tokio::select! {
                        item = stream.next() => item,
                        _ = cancel_tick.tick() => {
                            if cancel_flag.load(Ordering::Relaxed) {
                                cancelled = true;
                                break;
                            }
                            continue;
                        }
                    };
                    let Some(item) = item else {
                        break;
                    };
                    let event = match item {
                        Ok(event) => event,
                        Err(error) => {
                            failure = Some((classify_app_error(&error), error.message));
                            break;
                        }
                    };

                    if let RunEvent::Reasoning(text) = event {
                        reasoning_buffer.push_str(&text);
                        if reasoning_buffer.chars().count() >= REASONING_CHUNK_CHARS {
                            flush_reasoning(&mut reasoning_buffer);
                        }
                        continue;
                    }
                    flush_reasoning(&mut reasoning_buffer);

                    match event {
                        RunEvent::TextDelta(text) => {
                            segment.push_str(&text);
                            if streaming {
                                writer.push(&text).await;
                            }
                        }
                        RunEvent::Final(text) => final_text = Some(text),
                        RunEvent::ToolStart {
                            tool_call_id,
                            name,
                            input,
                        } => {
                            // model.streaming.tool_call 与 tool.updated.scheduled 可能同时出现。
                            if !seen_tool_calls.insert(tool_call_id.clone()) {
                                continue;
                            }
                            if progress_enabled
                                && segment.trim().chars().count() >= MIN_PROGRESS_CHARS
                            {
                                writer.flush().await;
                                let progress = self
                                    .messages
                                    .update(
                                        current_message.id,
                                        UpdateMessageInput {
                                            content: Some(segment.clone()),
                                            status: Some(MessageStatus::Final),
                                            kind: Some(MessageKind::Progress),
                                        },
                                    )
                                    .await?
                                    .unwrap_or_else(|| {
                                        apply_message_update(
                                            &current_message,
                                            &segment,
                                            MessageStatus::Final,
                                            MessageKind::Progress,
                                        )
                                    });
                                let cleared = self
                                    .messages
                                    .clear_structured_metadata(current_message.id)
                                    .await?;
                                let progress = cleared.unwrap_or(progress);
                                self.broadcast(room_id, RoomEvent::MessageFinal {
                                    room_id,
                                    message: progress,
                                });

                                current_message = self
                                    .messages
                                    .append(AppendMessageInput {
                                        room_id,
                                        sender_type: MessageSenderType::Agent,
                                        sender_agent_id: Some(agent.id),
                                        content: String::new(),
                                        status: MessageStatus::Streaming,
                                        kind: MessageKind::Reply,
                                        run_id: Some(run.id),
                                        task_id,
                                        reply_to_message_id: None,
                                        discussion: discussion.clone(),
                                        collaboration: collaboration.clone(),
                                    })
                                    .await?;
                                self.broadcast(room_id, RoomEvent::MessageStarted {
                                    room_id,
                                    run_id: run.id,
                                    message: current_message.clone(),
                                });
                                writer = StreamingWriter::new(
                                    &self.messages,
                                    &self.broadcast,
                                    room_id,
                                    current_message.id,
                                );
                                progress_count += 1;
                                shown_progress.push_str(&segment);
                                segment.clear();
                            }
                            tool_names.insert(tool_call_id, name.clone());
                            self.record_activity(
                                room_id,
                                run.id,
                                RunActivityKind::Tool,
                                &format!("调用 {name}"),
                                summarize_tool_payload(&input).as_deref(),
                            );
                        }
                        RunEvent::ToolEnd {
                            tool_call_id,
                            name,
                            ok,
                            detail,
                        } => {
                            let resolved_name = name
                                .or_else(|| {
                                    tool_call_id
                                        .as_ref()
                                        .and_then(|id| tool_names.get(id).cloned())
                                })
                                .unwrap_or_else(|| "工具".to_string());
                            let title = format!(
                                "{resolved_name}{}",
                                if ok { " 完成" } else { " 失败" }
                            );
                            self.record_activity(
                                room_id,
                                run.id,
                                RunActivityKind::Tool,
                                &title,
                                summarize_tool_payload(&Value::String(detail)).as_deref(),
                            );
                        }
                        RunEvent::Usage {
                            token_count,
                            context_size,
                            tool_call_count,
                            duration_ms,
                        } => {
                            // 先落库再广播：运行详情即使错过 WS 事件也能读取用量。
                            self.runs
                                .set_usage(run.id, token_count, context_size)
                                .await?;
                            if let Some(summary) = format_usage_summary(
                                token_count,
                                tool_call_count,
                                duration_ms,
                            ) {
                                self.record_activity(
                                    room_id,
                                    run.id,
                                    RunActivityKind::Usage,
                                    "本轮用量",
                                    Some(&summary),
                                );
                            }
                        }
                        RunEvent::Status(text) => {
                            self.record_activity(
                                room_id,
                                run.id,
                                RunActivityKind::Status,
                                "阶段提示",
                                Some(&text),
                            );
                        }
                        RunEvent::Session(harness_session_id) => {
                            // 会话 ID 在运行中途才能确定；失败运行也保留会话记录。
                            if let Some(run_session) = &run_session {
                                if let Some(service) = &self.session_service {
                                    if let Err(error) = service
                                        .record_harness_session(
                                            run_session.id,
                                            &harness_session_id,
                                            run.id,
                                        )
                                        .await
                                    {
                                        failure = Some((
                                            classify_app_error(&error),
                                            error.message,
                                        ));
                                        break;
                                    }
                                    self.runs
                                        .attach_session(run.id, &harness_session_id)
                                        .await?;
                                }
                            }
                        }
                        RunEvent::Error(message) => {
                            failure = Some((classify_failure(&message), message));
                            break;
                        }
                        RunEvent::Reasoning(_) => {}
                        RunEvent::InteractionRequested { request } => {
                            // 审批先落活动再广播：运行详情与卡片看到同一份请求。
                            self.record_activity(
                                room_id,
                                run.id,
                                RunActivityKind::Approval,
                                &request.title,
                                request.detail.as_deref(),
                            );
                            pending_interactions.insert(request.id.clone(), request.clone());
                            self.broadcast(room_id, RoomEvent::InteractionRequested {
                                room_id,
                                run_id: run.id,
                                request,
                            });
                        }
                        RunEvent::InteractionResolved {
                            interaction_id,
                            decision,
                        } => {
                            let label = interaction_decision_label(
                                pending_interactions.remove(&interaction_id).as_ref(),
                                &decision,
                            );
                            self.record_activity(
                                room_id,
                                run.id,
                                RunActivityKind::Approval,
                                "审批结果",
                                Some(&label),
                            );
                            self.broadcast(room_id, RoomEvent::InteractionResolved {
                                room_id,
                                run_id: run.id,
                                interaction_id,
                                decision,
                            });
                        }
                    }
                }
                // 适配器可能先于轮询结束（例如收到取消后自行返回）；
                // 统一以取消标志判定终态，避免写成成功或失败。
                if cancel_flag.load(Ordering::Relaxed) {
                    cancelled = true;
                }
                // 运行结束清理残留审批；等待中的 future 会按取消返回。
                interactions.finish();
            }
        }

        // 运行后检查点：以运行前 SHA 为 parent，形成同一运行可追溯的两次快照。
        if let Some(workspace) = checkpoint_workspace.as_ref() {
            self.checkpoint_snapshot(workspace, run.id, "after", checkpoint_before.as_deref())
                .await;
        }

        // 流结束时把最后一段推理落定，不丢弃已产生的活动。
        flush_reasoning(&mut reasoning_buffer);

        // 最终回复只取最后一段：阶段已作为 progress 落定，不能重复拼接。
        let final_hint = final_text.filter(|text| !text.trim().is_empty());
        let mut content = if progress_count == 0 {
            final_hint.clone().unwrap_or_else(|| segment.clone())
        } else if !segment.trim().is_empty() {
            segment.clone()
        } else if let Some(hint) = &final_hint {
            hint.strip_prefix(&shown_progress)
                .map(str::to_string)
                .unwrap_or_else(|| hint.clone())
        } else {
            String::new()
        };

        if cancelled {
            writer.flush().await;
            let stopped_content = if content.trim().is_empty() {
                "（已停止）".to_string()
            } else {
                content
            };
            let stopped_message = self
                .messages
                .update(
                    current_message.id,
                    UpdateMessageInput {
                        content: Some(stopped_content.clone()),
                        status: Some(MessageStatus::Final),
                        kind: Some(MessageKind::Reply),
                    },
                )
                .await?
                .unwrap_or_else(|| {
                    apply_message_update(
                        &current_message,
                        &stopped_content,
                        MessageStatus::Final,
                        MessageKind::Reply,
                    )
                });
            let stopped_run = self
                .runs
                .finish(
                    run.id,
                    crate::store::runs::FinishRunInput {
                        status: RunStatus::Interrupted,
                        result: Some(stopped_content),
                        error: Some("运行已停止".to_string()),
                        failure_kind: Some(RunFailureKind::Interrupted),
                    },
                )
                .await?
                .unwrap_or_else(|| run.clone());
            self.broadcast(room_id, RoomEvent::MessageFinal {
                room_id,
                message: stopped_message,
            });
            let system_collaboration = collaboration.as_ref().map(|value| {
                MessageCollaboration {
                    batch_id: value.batch_id,
                    round: value.round,
                    role: CollaborationMessageRole::System,
                }
            });
            self.post_system_message(
                room_id,
                &format!("已停止智能体「{}」的运行", agent.name),
                task_id,
                discussion.clone(),
                system_collaboration,
            )
            .await?;
            tracing::info!(
                event = "agent_run_cancelled",
                room_id,
                agent_id = agent.id,
                run_id = run.id,
                duration_ms = started_at.elapsed().as_millis() as u64,
                "agent run cancelled"
            );
            return Ok(stopped_run);
        }

        if failure.is_none() && content.trim().is_empty() {
            failure = Some((
                RunFailureKind::Output,
                "harness 未返回任何回复内容".to_string(),
            ));
        }

        // 结构化输出在终态前转换：展示文本剥离协议块，后续动作等消息落地后执行。
        let mut discussion_patch: Option<DiscussionMetadataPatch> = None;
        let mut moderator_extraction: Option<ModeratorChatExtraction> = None;
        if failure.is_none() {
            if let Some(finalize) = &options.finalize {
                match finalize(&content) {
                    Ok(finalized) => {
                        if !finalized.content.trim().is_empty() {
                            content = finalized.content;
                        }
                        discussion_patch = finalized.discussion;
                    }
                    Err(error) => {
                        failure = Some((
                            RunFailureKind::Output,
                            format!("输出解析失败：{}", error.message),
                        ));
                    }
                }
            } else if options.moderator_chat
                && agent.builtin_role == Some(BuiltinAgentRole::Moderator)
            {
                let members = self.rooms.list_members(room_id).await?;
                let extraction = extract_moderator_action(&content, agent, &members);
                content = if extraction.text.trim().is_empty() {
                    "（主持人已完成处理）".to_string()
                } else {
                    extraction.text.clone()
                };
                moderator_extraction = Some(extraction);
            }
        }
        if let Some((failure_kind, message)) = failure {
            let failed_content = if segment.trim().is_empty() {
                String::new()
            } else {
                segment.clone()
            };
            let failed_message = self
                .messages
                .update(
                    current_message.id,
                    UpdateMessageInput {
                        content: Some(failed_content.clone()),
                        status: Some(MessageStatus::Failed),
                        kind: Some(MessageKind::Reply),
                    },
                )
                .await?
                .unwrap_or_else(|| {
                    apply_message_update(
                        &current_message,
                        &failed_content,
                        MessageStatus::Failed,
                        MessageKind::Reply,
                    )
                });
            let finished = self
                .runs
                .finish(
                    run.id,
                    crate::store::runs::FinishRunInput {
                        status: RunStatus::Failed,
                        result: if failed_content.is_empty() {
                            None
                        } else {
                            Some(failed_content)
                        },
                        error: Some(message.clone()),
                        failure_kind: Some(failure_kind),
                    },
                )
                .await?
                .unwrap_or_else(|| run.clone());
            self.broadcast(room_id, RoomEvent::MessageFinal {
                room_id,
                message: failed_message,
            });
            let system_collaboration = collaboration.as_ref().map(|value| {
                MessageCollaboration {
                    batch_id: value.batch_id,
                    round: value.round,
                    role: CollaborationMessageRole::System,
                }
            });
            self.post_system_message(
                room_id,
                &format!("智能体「{}」运行失败：{message}", agent.name),
                task_id,
                discussion.clone(),
                system_collaboration,
            )
            .await?;
            tracing::error!(
                event = "agent_run_failed",
                room_id,
                agent_id = agent.id,
                run_id = run.id,
                duration_ms = started_at.elapsed().as_millis() as u64,
                error = %message,
                "agent run failed"
            );
            return Ok(finished);
        }

        writer.flush().await;
        let mut final_message = self
            .messages
            .update(
                current_message.id,
                UpdateMessageInput {
                    content: Some(content.clone()),
                    status: Some(MessageStatus::Final),
                    kind: Some(MessageKind::Reply),
                },
            )
            .await?
            .unwrap_or_else(|| {
                apply_message_update(
                    &current_message,
                    &content,
                    MessageStatus::Final,
                    MessageKind::Reply,
                )
            });
        if let Some(patch) = discussion_patch {
            if let Some(updated) = self
                .messages
                .update_discussion(
                    final_message.id,
                    UpdateMessageDiscussionInput {
                        stance: patch.stance,
                        reply_to_message_id: patch.reply_to_message_id,
                        stop_vote: patch.stop_vote,
                        stop_reason: patch.stop_reason,
                    },
                )
                .await?
            {
                final_message = updated;
            }
        }
        // 只有成功运行才记录 system prompt hash；失败重试时下一轮仍会重投递。
        // 在标记运行完成前提交，避免队列已释放但投递状态尚未落库的窗口。
        if let (Some(session_id), Some(hash), Some(service)) = (
            loaded.session_id,
            system_prompt_hash.as_deref(),
            &self.session_service,
        ) {
            if let Err(error) = service.record_system_prompt_hash(session_id, hash).await {
                tracing::warn!(
                    event = "system_prompt_hash_failed",
                    room_id,
                    agent_id = agent.id,
                    run_id = run.id,
                    session_id,
                    error = %error.message,
                    "system prompt hash commit failed"
                );
            }
        }
        let finished = self
            .runs
            .finish(
                run.id,
                crate::store::runs::FinishRunInput {
                    status: RunStatus::Succeeded,
                    result: Some(content.clone()),
                    error: None,
                    failure_kind: None,
                },
            )
            .await?
            .unwrap_or_else(|| run.clone());
        // 只有成功运行才推进水位；失败重试时保留旧水位，最多重复投递一次。
        if loaded.commit_watermark {
            if let (Some(session_id), Some(service)) = (loaded.session_id, &self.session_service)
            {
                if let Err(error) = service
                    .advance_context_watermark(session_id, loaded.snapshot_max)
                    .await
                {
                    tracing::warn!(
                        event = "context_watermark_failed",
                        room_id,
                        agent_id = agent.id,
                        run_id = run.id,
                        session_id,
                        snapshot_max = loaded.snapshot_max,
                        error = %error.message,
                        "context watermark commit failed"
                    );
                }
            }
        }
        self.broadcast(room_id, RoomEvent::MessageFinal {
            room_id,
            message: final_message.clone(),
        });
        tracing::info!(
            event = "agent_run_succeeded",
            room_id,
            agent_id = agent.id,
            run_id = run.id,
            duration_ms = started_at.elapsed().as_millis() as u64,
            "agent run succeeded"
        );

        // 「建议下一提示」只对常规聊天触发：讨论/主持人/协作/派生批次、
        // 工作流与任务编排等自动化运行（skip_room_context 或 task_id）都不生成；
        // 生成失败只记日志，不阻塞终态。
        if !options.moderator_chat
            && options.finalize.is_none()
            && options.collaboration.is_none()
            && !options.skip_room_context
            && run.task_id.is_none()
        {
            if let Some(service) = &self.suggestions {
                let service = Arc::clone(service);
                tokio::spawn(async move {
                    service.maybe_generate(room_id, run.id).await;
                });
            }
        }

        // 超长回复归档到房间工作区；供后续提示词以摘要 + 路径引用全文。
        if content.chars().count() >= ARCHIVE_MIN_CHARS {
            let archived = save_message_artifact(&ArtifactInput {
                workspace_dir: &room.workspace_dir,
                room_id,
                message_id: final_message.id,
                room_name: &room.name,
                sender_label: &agent.name,
                message_seq: final_message.seq,
                content: &content,
                created_at: final_message.created_at,
            });
            if archived.is_none() {
                tracing::warn!(
                    event = "message_archive_failed",
                    room_id,
                    agent_id = agent.id,
                    run_id = run.id,
                    message_id = final_message.id,
                    "message archive failed"
                );
            }
        }

        if let Some(extraction) = moderator_extraction {
            if let Err(error) = self
                .run_moderator_actions(
                    &room,
                    agent,
                    extraction,
                    options.moderator_trigger_message_id,
                )
                .await
            {
                tracing::error!(
                    event = "agent_run_after_failed",
                    room_id,
                    agent_id = agent.id,
                    run_id = run.id,
                    message_id = final_message.id,
                    error = %error.message,
                    "agent run after-action failed"
                );
                let collaboration = collaboration.as_ref().map(|value| MessageCollaboration {
                    batch_id: value.batch_id,
                    round: value.round,
                    role: CollaborationMessageRole::System,
                });
                self.post_system_message(
                    room_id,
                    &format!("智能体「{}」的后续动作失败：{}", agent.name, error.message),
                    task_id,
                    None,
                    collaboration,
                )
                .await?;
            }
        }

        Ok(finished)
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

    /// 运行前加载房间历史：复用会话只取未读增量，首次复用取最近历史。
    async fn load_history(
        &self,
        room_id: i64,
        agent: &Agent,
        session: Option<&SessionHistoryState>,
        skip_room_context: bool,
    ) -> AppResult<LoadedHistory> {
        if skip_room_context {
            return Ok(LoadedHistory::default());
        }

        let Some(session) = session else {
            // 未开启复用：保持原有「每次独立会话、带最近房间历史」行为。
            return Ok(LoadedHistory {
                recent: context_messages(&self.messages.list_by_room(room_id).await?),
                ..LoadedHistory::default()
            });
        };

        let snapshot_max = self.messages.max_id(room_id).await?;
        let mut messages = if session.has_harness_session {
            self.messages
                .list_after_id(room_id, session.last_context_message_id, snapshot_max)
                .await?
        } else {
            // 新建会话（或切换 harness 后的新会话）：注入最近历史作为 bootstrap。
            self.messages.list_by_room(room_id).await?
        };
        messages = context_messages(&messages);
        if session.has_harness_session {
            // 自己的历史回复已经进入 harness 会话，增量里不再重复。
            messages.retain(|message| message.sender_agent_id != Some(agent.id));
        }

        let split = messages.len().saturating_sub(CONTEXT_MAX_MESSAGES);
        let older_unread = messages[..split].to_vec();
        let recent = messages[split..].to_vec();
        Ok(LoadedHistory {
            recent,
            older_unread,
            snapshot_max,
            session_id: session.session_id,
            commit_watermark: session.session_id.is_some(),
        })
    }

    /// 为超出最近窗口的未读消息生成摘要；被截断的消息补归档路径。
    async fn build_unread_preamble(
        &self,
        room: &Room,
        messages: &[Message],
        max_chars: usize,
    ) -> AppResult<Option<String>> {
        if messages.is_empty() || max_chars == 0 {
            return Ok(None);
        }
        let members = self.rooms.list_members(room.id).await?;
        let member_names: HashMap<i64, String> = members
            .into_iter()
            .map(|member| (member.id, member.name))
            .collect();
        let mut resolved_sender_names = HashMap::new();
        let mut labels = Vec::with_capacity(messages.len());
        for message in messages {
            labels.push(
                self.resolve_message_label(message, &member_names, &mut resolved_sender_names)
                    .await?,
            );
        }

        let header = format!(
            "更早未读消息摘要（共 {} 条，按时间顺序）：",
            messages.len()
        );
        // 先按最小摘录估算每条固定开销（前缀、归档路径、换行），再把剩余
        // 预算平均分给正文；估算不写文件，避免为未截断的短消息误建归档。
        let mut fixed_chars = header.chars().count();
        for (message, label) in messages.iter().zip(&labels) {
            fixed_chars += 2;
            fixed_chars += digest_line_chars(room, message, label, 1);
        }
        if fixed_chars >= max_chars {
            // 逐条保留绝对归档路径；摘要正文不再展开。
            let mut lines = vec![format!(
                "更早未读消息摘要（共 {} 条）：空间不足，未展示正文；完整内容见下列文件：",
                messages.len()
            )];
            for (message, label) in messages.iter().zip(&labels) {
                let archived = ensure_message_artifact(&ArtifactInput {
                    workspace_dir: &room.workspace_dir,
                    room_id: room.id,
                    message_id: message.id,
                    room_name: &room.name,
                    sender_label: label,
                    message_seq: message.seq,
                    content: &message.content,
                    created_at: message.created_at,
                });
                match archived {
                    Some(path) => lines.push(format!(
                        "- #{} {}：{}",
                        message.seq,
                        label,
                        path.display()
                    )),
                    None => lines.push(format!(
                        "- #{} {}：归档失败；消息 id={}",
                        message.seq, label, message.id
                    )),
                }
            }
            let text = lines.join("\n");
            if text.chars().count() <= max_chars {
                return Ok(Some(text));
            }
            // 绝对路径仍放不下时，目录只出现一次，逐条保留文件名。
            let artifact_dir = archive_path(&room.workspace_dir, room.id, 0)
                .parent()
                .map(|path| path.display().to_string())
                .unwrap_or_else(|| room.workspace_dir.clone());
            let mut lines = vec![format!(
                "更早未读消息摘要（共 {} 条）：空间不足；归档目录：{artifact_dir}/",
                messages.len()
            )];
            for message in messages {
                lines.push(format!("- message-{}.md", message.id));
            }
            return Ok(Some(truncate_chars(&lines.join("\n"), max_chars)));
        }

        let remaining = max_chars - fixed_chars;
        // 向下取整分正文，避免每条 `+1` 的取整余量叠加后突破 max_chars。
        let per_item = (remaining / messages.len()).clamp(1, DIGEST_EXCERPT_CHARS);
        let mut lines = vec![header];
        for (message, label) in messages.iter().zip(&labels) {
            lines.push(format!(
                "- {}",
                digest_message_line(room, message, label, per_item)
            ));
        }
        Ok(Some(truncate_chars(&lines.join("\n"), max_chars)))
    }

    async fn resolve_message_label(
        &self,
        message: &Message,
        member_names: &HashMap<i64, String>,
        resolved_sender_names: &mut HashMap<i64, String>,
    ) -> AppResult<String> {
        Ok(match message.sender_type {
            MessageSenderType::System => "系统".to_string(),
            MessageSenderType::User => "用户".to_string(),
            MessageSenderType::Agent => match message.sender_agent_id {
                None => "智能体".to_string(),
                Some(sender_id) => {
                    if let Some(name) = member_names.get(&sender_id) {
                        name.clone()
                    } else if let Some(name) = resolved_sender_names.get(&sender_id) {
                        name.clone()
                    } else {
                        let name = self
                            .agents
                            .get_by_id(sender_id)
                            .await?
                            .map(|agent| agent.name)
                            .unwrap_or_else(|| format!("智能体#{sender_id}"));
                        resolved_sender_names.insert(sender_id, name.clone());
                        name
                    }
                }
            },
        })
    }

    /// 构建运行提示词：更早未读摘要 + 房间最近对话 + 当前指令。
    async fn build_prompt(
        &self,
        room: &Room,
        agent: &Agent,
        history: &[Message],
        older_unread: &[Message],
        instruction: &str,
        options: &RunAgentOptions,
    ) -> AppResult<String> {
        // 更早未读摘要先于最近窗口构建；摘要最多占用可用预算的一半，
        // 预算同时扣除它与当前指令，避免低预算下摘要本身超限。
        let settings = self.settings.get().await?.settings;
        let instruction_chars = instruction.chars().count();
        let available_budget =
            usize::try_from(settings.context_budget_chars).unwrap_or(0);
        let digest_budget =
            DIGEST_MAX_CHARS.min(available_budget.saturating_sub(instruction_chars) / 2);
        let preamble = if options.skip_room_context {
            None
        } else {
            self.build_unread_preamble(room, older_unread, digest_budget)
                .await?
        };
        let preamble_chars = preamble.as_ref().map_or(0, |value| value.chars().count());

        // 主持人普通聊天走专用协议提示词；编排循环的提示词由引擎自建。
        if options.moderator_chat && agent.builtin_role == Some(BuiltinAgentRole::Moderator) {
            let members = self.rooms.list_members(room.id).await?;
            let mut compaction = CompactionOptions::new(
                settings.context_compression_enabled,
                settings.context_budget_chars,
            );
            compaction.budget_chars = compaction
                .budget_chars
                .saturating_sub(instruction_chars + preamble_chars);
            return Ok(build_moderator_chat_instruction(
                room,
                agent,
                &members,
                history,
                preamble.as_deref(),
                instruction,
                &compaction,
            ));
        }

        // instruction 已自带完整上下文（讨论、轮次评审等），不再包房间历史。
        if options.skip_room_context {
            return Ok(instruction.to_string());
        }

        let mut compaction = CompactionOptions::new(
            settings.context_compression_enabled,
            settings.context_budget_chars,
        );
        compaction.budget_chars = compaction
            .budget_chars
            .saturating_sub(instruction_chars + preamble_chars);
        let context = self
            .build_history_transcript(room, history, &compaction)
            .await?;

        let mut lines = Vec::new();
        if let Some(preamble) = &preamble {
            lines.push(preamble.clone());
            lines.push(String::new());
        }
        lines.push(format!(
            "房间最近对话（按时间顺序，最多 {CONTEXT_MAX_MESSAGES} 条）："
        ));
        if context.compressed > 0 || context.omitted > 0 {
            lines.push(format!(
                "（已压缩 {} 条早期消息，省略 {} 条）",
                context.compressed, context.omitted
            ));
        }
        lines.push(context.transcript);
        lines.extend([
            String::new(),
            "当前需要你处理的内容：".to_string(),
            instruction.to_string(),
            String::new(),
            format!(
                "请以「{}」的身份直接给出回复。只输出回复正文，不要复述对话记录，不要输出思考过程。",
                agent.name
            ),
        ]);
        if options.progress != Some(false) {
            lines.push(STAGE_SUMMARY_RULE.to_string());
        }
        lines.push(CONCISE_REPLY_RULE.to_string());
        Ok(lines.join("\n"))
    }

    /// 构建房间历史转录；真实提示词与上下文预览共用。
    async fn build_history_transcript(
        &self,
        room: &Room,
        history: &[Message],
        compaction: &CompactionOptions,
    ) -> AppResult<CompactionResult> {
        let members = self.rooms.list_members(room.id).await?;
        let mut member_names = HashMap::new();
        for member in &members {
            member_names.insert(member.id, member.name.clone());
        }

        let mut resolved_sender_names: HashMap<i64, String> = HashMap::new();
        let recent = context_messages(history);
        let mut labeled: Vec<(String, &Message)> = Vec::with_capacity(recent.len());
        for message in &recent {
            let label = self
                .resolve_message_label(message, &member_names, &mut resolved_sender_names)
                .await?;
            labeled.push((label, message));
        }

        let labeled: Vec<LabeledMessage<'_>> = labeled
            .iter()
            .map(|(label, message)| LabeledMessage {
                label: label.as_str(),
                message,
            })
            .collect();
        Ok(compact_transcript(
            &labeled,
            |message, label| compact_message_line(room, message, label),
            compaction,
        ))
    }

    /// 发送前的上下文估算；会话可续接时只统计增量指令。
    pub async fn context_preview(
        &self,
        raw_room_id: &str,
        query: &HashMap<String, String>,
    ) -> AppResult<ContextPreview> {
        let room_id = parse_id_label(raw_room_id, "房间")?;
        let room = self.require_room(room_id).await?;
        let raw_agent_id = query
            .get("agentId")
            .ok_or_else(|| AppError::validation("缺少 agentId"))?;
        let agent_id = parse_id_label(raw_agent_id, "智能体")?;
        let agent = self
            .agents
            .get_by_id(agent_id)
            .await?
            .ok_or_else(|| AppError::not_found(format!("智能体不存在：{agent_id}")))?;
        if !self
            .rooms
            .list_members(room_id)
            .await?
            .iter()
            .any(|member| member.id == agent_id)
        {
            return Err(AppError::not_found(format!(
                "智能体不是房间成员：{agent_id}"
            )));
        }

        let instruction = query
            .get("instruction")
            .map(String::as_str)
            .unwrap_or("");
        let settings = self.settings.get().await?.settings;
        // 与 `resolve_run_session` 一致：没有会话服务时运行不会复用。
        let session_reused = self.session_service.is_some()
            && self
                .rooms
                .list_member_session_settings(room_id)
                .await?
                .into_iter()
                .any(|item| item.agent_id == agent.id && item.reuse_session);

        // 预览不创建会话：有 active 会话时按其水位取增量；没有（或 harness
        // 已变化）时按首次运行的 bootstrap 计算，和真实运行保持一致。
        let session_state = if session_reused {
            let active = match &self.session_service {
                Some(service) => service.active_session(room_id, agent.id).await?,
                None => None,
            };
            let active = active.filter(|session| session.harness == agent.harness);
            Some(match active {
                Some(session) => SessionHistoryState {
                    session_id: None,
                    has_harness_session: session.harness_session_id.is_some(),
                    last_context_message_id: session.last_context_message_id,
                    system_prompt_hash: session.system_prompt_hash,
                },
                None => SessionHistoryState {
                    session_id: None,
                    has_harness_session: false,
                    last_context_message_id: 0,
                    system_prompt_hash: None,
                },
            })
        } else {
            None
        };
        let loaded = self
            .load_history(room_id, &agent, session_state.as_ref(), false)
            .await?;
        let instruction_chars = instruction.chars().count();
        let available_budget =
            usize::try_from(settings.context_budget_chars).unwrap_or(0);
        let digest_budget =
            DIGEST_MAX_CHARS.min(available_budget.saturating_sub(instruction_chars) / 2);
        let preamble = self
            .build_unread_preamble(&room, &loaded.older_unread, digest_budget)
            .await?;
        let preamble_chars = preamble.as_ref().map_or(0, |value| value.chars().count());
        let older_raw_chars: usize = loaded
            .older_unread
            .iter()
            .map(|message| message.content.chars().count())
            .sum();
        let mut compaction = CompactionOptions::new(
            settings.context_compression_enabled,
            settings.context_budget_chars,
        );
        compaction.budget_chars = compaction
            .budget_chars
            .saturating_sub(instruction_chars + preamble_chars);
        let context = self
            .build_history_transcript(&room, &loaded.recent, &compaction)
            .await?;
        let compressed = context.compressed + loaded.older_unread.len();
        let included = context.included + loaded.older_unread.len();
        let effective_chars = if loaded.recent.is_empty() {
            0
        } else {
            context.effective_chars + preamble_chars
        };
        Ok(ContextPreview {
            enabled: settings.context_compression_enabled,
            budget_chars: settings.context_budget_chars,
            raw_chars: if loaded.recent.is_empty() {
                0
            } else {
                context.raw_chars + older_raw_chars
            },
            effective_chars,
            estimated_tokens: estimate_tokens(effective_chars),
            included_messages: included,
            compressed_messages: compressed,
            omitted_messages: context.omitted,
            session_reused,
        })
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

/// 流式消息写入器：内存累积、按固定间隔节流入库，并立即广播增量。
struct StreamingWriter<'a> {
    messages: &'a MessageStore,
    broadcast: &'a BroadcastFn,
    room_id: i64,
    message_id: i64,
    buffered: String,
    persisted: String,
    last_persist: Instant,
}

impl<'a> StreamingWriter<'a> {
    fn new(
        messages: &'a MessageStore,
        broadcast: &'a BroadcastFn,
        room_id: i64,
        message_id: i64,
    ) -> Self {
        Self {
            messages,
            broadcast,
            room_id,
            message_id,
            buffered: String::new(),
            persisted: String::new(),
            last_persist: Instant::now(),
        }
    }

    async fn push(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        self.buffered.push_str(text);
        (self.broadcast)(self.room_id, &RoomEvent::MessageDelta {
            room_id: self.room_id,
            message_id: self.message_id,
            text: text.to_string(),
        });
        if self.last_persist.elapsed() >= Duration::from_millis(STREAM_FLUSH_INTERVAL_MS) {
            self.persist().await;
        }
    }

    async fn flush(&mut self) {
        self.persist().await;
    }

    async fn persist(&mut self) {
        if self.buffered == self.persisted {
            return;
        }
        let _ = self
            .messages
            .update(
                self.message_id,
                UpdateMessageInput {
                    content: Some(self.buffered.clone()),
                    ..UpdateMessageInput::default()
                },
            )
            .await;
        self.persisted = self.buffered.clone();
        self.last_persist = Instant::now();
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
