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

mod collaboration;
mod handover;
mod history;
mod turn;
mod runner;
mod speech;
mod envelope;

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
    MessageDiscussion, MessageKind, MessageSenderType, MessageStatus, ThreadMessages,
};
use crate::domain::room::{Room, RoomNoMentionMode};
use crate::domain::run::{
    AgentRun, ContextPreview, RunActivity, RunActivityKind, RunActivityMeta, RunChanges,
    RunDetailResponse, RunFailureKind, RunStatus,
};
use crate::domain::run_event::{RunEvent, RunInput};
use crate::error::{AppError, AppResult};
use crate::queue::{
    PersistJobSpec, QueueCancelError, QueueJob, QueueJobInfo, QueueJobKind, QueueJobState,
    QueueMoveDirection, QueueSnapshot, RoomRunQueue,
};
use crate::services::agent_memory::AgentMemoryService;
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
use crate::services::files;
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
    format_usage_summary, merge_activities, summarize_tool_payload, RunActivityRegistry,
    RUN_ACTIVITY_LIMIT,
};
use crate::services::sessions::SessionService;
use crate::services::settings::SettingsService;
use crate::services::tasks::TaskService;
use crate::services::task_executor::TaskExecutorService;
use crate::services::parse_id_label;
use crate::services::run_failure::{classify_app_error, classify_failure};
use crate::store::collaborations::{
    AddCollaborationAssignmentInput, CreateCollaborationBatchInput, FinishCollaborationBatchInput,
    UpdateCollaborationAssignmentInput,
};
use crate::store::messages::{AppendMessageInput, UpdateMessageDiscussionInput, UpdateMessageInput};
use crate::store::queue::PersistedQueueJob;
use crate::store::{AgentStore, MessageStore, RoomStore, RunActivityStore, RunStore};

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
    /// 话题根消息；None 表示主线运行。
    pub thread_root_id: Option<i64>,
    /// 任务执行器运行所属任务；Some 时使用任务作用域会话并强制跳过房间历史。
    pub executor_task_id: Option<i64>,
    /// instruction 已自带完整上下文，避免外层再包房间历史。
    pub skip_room_context: bool,
    /// 原样重放历史 prompt：跳过历史与信封组装，但仍按当前成员配置注入
    /// system prompt；用于审批重跑。
    pub replay_prompt: bool,
    /// 是否把工具阶段之间的可见文本拆成 progress 消息；默认 true。
    pub progress: Option<bool>,
    /// 把占位消息与终态写入讨论轮次。
    pub discussion: Option<DiscussionRef>,
    /// 委派批次归属。
    pub collaboration: Option<MessageCollaboration>,
    /// 成功输出落库前的结构化转换。
    pub finalize: Option<FinalizeFn>,
    /// 用户消息发言计划内的批次定位；讨论/委派/任务等非计划运行为 None。
    pub(crate) speech_batch: Option<speech::SpeechBatchRef>,
}

/// 发言计划批次的完成统计；用于「全部静默」提示与第 6 条起的放行。
struct SpeechBatchState {
    room_id: i64,
    /// 该批次所属话题；None 表示主线，批次提示按此落库。
    thread_root_id: Option<i64>,
    total: usize,
    /// 前多少条自动执行；全部结束后暂停队列并放行 `pending`。
    auto_turns: usize,
    finished: usize,
    silent: usize,
    failed: usize,
    /// 额度外的剩余发言，等前 `auto_turns` 条结束后入队。
    pending: Vec<speech::SpeechTurn>,
}

/// 一次计划内运行的完成结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SpeechTurnOutcome {
    /// 成功但以 `NO_REPLY` 静默结束。
    Silent,
    /// 成功且有可见回复。
    Spoke,
    /// 失败或中断。
    Failed,
    /// 排队阶段被取消。
    Cancelled,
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
    /// 受控记忆条目；运行前加载未撤销条目参与 prompt 组合。
    pub agent_memories: Arc<AgentMemoryService>,
    /// 运行活动持久化；写入失败只告警，不影响运行。
    pub run_activity_store: RunActivityStore,
    /// 自定义 ACP harness 注册表；运行认证失败回写 probe_error 用。
    pub custom_harnesses: crate::store::CustomHarnessStore,
    /// 数据目录；执行器运行环境变量与 CLI 路径从这里派生。
    pub data_dir: std::path::PathBuf,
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
    agent_memories: Arc<AgentMemoryService>,
    activity: Arc<RunActivityRegistry>,
    run_activity_store: RunActivityStore,
    custom_harnesses: crate::store::CustomHarnessStore,
    /// 数据目录与当前可执行文件路径；执行器提示词与运行环境使用。
    data_dir: std::path::PathBuf,
    cli_path: String,
    /// 运行中运行的取消标志；运行结束由 RAII guard 移除。
    cancellations: Arc<Mutex<HashMap<i64, Arc<AtomicBool>>>>,
    /// 用户消息发言批次；键为触发的用户消息 id。
    speech_batches: Arc<Mutex<HashMap<i64, SpeechBatchState>>>,
    /// 由 AppState 在构造后注入；避免 ChatService ↔ DiscussionService 的初始化环。
    discussion_service: Arc<RwLock<Option<Weak<DiscussionService>>>>,
    task_service: Arc<RwLock<Option<Weak<TaskService>>>>,
    task_executor: Arc<RwLock<Option<Weak<TaskExecutorService>>>>,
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
            agent_memories: options.agent_memories,
            activity: Arc::new(RunActivityRegistry::default()),
            run_activity_store: options.run_activity_store,
            custom_harnesses: options.custom_harnesses,
            data_dir: options.data_dir,
            cli_path: std::env::current_exe()
                .map(|path| path.to_string_lossy().into_owned())
                .unwrap_or_else(|_| "moon".to_string()),
            cancellations: Arc::new(Mutex::new(HashMap::new())),
            speech_batches: Arc::new(Mutex::new(HashMap::new())),
            discussion_service: Arc::new(RwLock::new(None)),
            task_service: Arc::new(RwLock::new(None)),
            task_executor: Arc::new(RwLock::new(None)),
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

    pub fn set_task_executor(&self, service: Weak<TaskExecutorService>) {
        *self
            .task_executor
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

    /// 房间主线可见消息关联运行的历史活动，按 `run_id, seq` 升序；房间不存在时 404。
    pub async fn list_room_activities(
        &self,
        raw_room_id: &str,
    ) -> AppResult<Vec<RunActivity>> {
        let room_id = parse_id_label(raw_room_id, "房间")?;
        self.require_room(room_id).await?;
        let run_ids = self.run_activity_store.list_room_run_ids(room_id).await?;
        let mut persisted_by_run: BTreeMap<i64, Vec<RunActivity>> = BTreeMap::new();
        for activity in self.run_activity_store.list_by_room(room_id).await? {
            persisted_by_run
                .entry(activity.run_id)
                .or_default()
                .push(activity);
        }
        let mut merged = Vec::new();
        for run_id in run_ids {
            let persisted = persisted_by_run.remove(&run_id).unwrap_or_default();
            let activities = merge_activities(persisted, self.activity.list(run_id));
            if !activities.is_empty() {
                merged.extend(activities);
            }
        }
        Ok(merged)
    }

    /// 话题面板：返回根与线程回复；请求本身是回复时解析到其根。
    pub async fn get_thread(
        &self,
        raw_room_id: &str,
        raw_message_id: &str,
    ) -> AppResult<ThreadMessages> {
        let room_id = parse_id_label(raw_room_id, "房间")?;
        self.require_room(room_id).await?;
        let message_id = parse_id_label(raw_message_id, "消息")?;
        let Some(message) = self.messages.get_by_id(message_id).await? else {
            return Err(AppError::not_found(format!("消息不存在：{message_id}")));
        };
        if message.room_id != room_id {
            return Err(AppError::not_found(format!("消息不存在：{message_id}")));
        }
        let root_id = message.thread_root_id.unwrap_or(message.id);
        let mut messages = self.messages.list_thread(root_id).await?;
        let Some(root_index) = messages.iter().position(|item| item.id == root_id) else {
            return Err(AppError::not_found(format!("话题不存在：{root_id}")));
        };
        let root = messages.remove(root_index);
        Ok(ThreadMessages {
            root,
            replies: messages,
        })
    }

    /// 单条软删：只允许用户发送的无任务/讨论/委派的最终消息；回复与根关系保留。
    pub async fn soft_delete_message(
        &self,
        raw_room_id: &str,
        raw_message_id: &str,
    ) -> AppResult<Message> {
        let room_id = parse_id_label(raw_room_id, "房间")?;
        self.require_room(room_id).await?;
        let message_id = parse_id_label(raw_message_id, "消息")?;
        let Some(message) = self.messages.get_by_id(message_id).await? else {
            return Err(AppError::not_found(format!("消息不存在：{message_id}")));
        };
        if message.room_id != room_id {
            return Err(AppError::not_found(format!("消息不存在：{message_id}")));
        }
        if message.sender_type != MessageSenderType::User {
            return Err(AppError::constraint("只能删除自己发送的消息"));
        }
        if message.status != MessageStatus::Final {
            return Err(AppError::constraint("只能删除已完成的消息"));
        }
        if message.task_id.is_some()
            || message.discussion.is_some()
            || message.collaboration.is_some()
        {
            return Err(AppError::constraint(
                "任务、讨论或委派消息不能单条删除",
            ));
        }
        if message.deleted_at.is_some() {
            return Ok(message);
        }
        let updated = self
            .messages
            .soft_delete_with_audit(&message)
            .await?
            .ok_or_else(|| AppError::not_found(format!("消息不存在：{message_id}")))?;
        self.broadcast(room_id, RoomEvent::MessageFinal {
            room_id,
            message: updated.clone(),
        });
        Ok(updated)
    }

    /// 恢复软删消息：取审计正文回填；未删除时幂等返回，回复与根关系保留。
    pub async fn restore_message(
        &self,
        raw_room_id: &str,
        raw_message_id: &str,
    ) -> AppResult<Message> {
        let room_id = parse_id_label(raw_room_id, "房间")?;
        self.require_room(room_id).await?;
        let message_id = parse_id_label(raw_message_id, "消息")?;
        let Some(message) = self.messages.get_by_id(message_id).await? else {
            return Err(AppError::not_found(format!("消息不存在：{message_id}")));
        };
        if message.room_id != room_id {
            return Err(AppError::not_found(format!("消息不存在：{message_id}")));
        }
        if message.sender_type != MessageSenderType::User {
            return Err(AppError::constraint("只能恢复自己发送的消息"));
        }
        if message.status != MessageStatus::Final {
            return Err(AppError::constraint("只能恢复已完成的消息"));
        }
        if message.task_id.is_some()
            || message.discussion.is_some()
            || message.collaboration.is_some()
        {
            return Err(AppError::constraint(
                "任务、讨论或委派消息不能单条恢复",
            ));
        }
        if message.deleted_at.is_none() {
            return Ok(message);
        }
        let restored = self
            .messages
            .restore_deleted(message.id)
            .await?
            .ok_or_else(|| AppError::not_found(format!("消息不存在：{message_id}")))?;
        // v51 之前删除的消息没有审计原文，不能假成功恢复。
        if restored.deleted_at.is_some() {
            return Err(AppError::constraint("该消息没有可恢复的原文"));
        }
        self.broadcast(room_id, RoomEvent::MessageFinal {
            room_id,
            message: restored.clone(),
        });
        Ok(restored)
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
        // 停止当前后不自动跑下一位：队列进入暂停，等待继续/停止全部。
        if let Err(error) = self.queue.set_paused(room_id, true).await {
            tracing::warn!(
                event = "queue_pause_after_cancel_failed",
                room_id,
                run_id,
                error = %error.message,
                "queue pause after run cancel failed"
            );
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
            activities: merge_activities(
                self.run_activity_store.list(run_id).await?,
                self.activity.list(run_id),
            ),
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

    /// 读取该运行新增或修改且仍存在的文件；只读，不暴露任意工作区路径。
    pub async fn read_run_output(
        &self,
        raw_room_id: &str,
        raw_run_id: &str,
        relative_path: &str,
    ) -> AppResult<files::DownloadedFile> {
        files::validate_relative_path(relative_path)?;
        let run = self.require_run(raw_room_id, raw_run_id).await?;
        if run.status == RunStatus::Running {
            return Err(AppError::constraint("运行进行中，暂不能读取产出"));
        }
        let (Some(before), Some(after)) = (
            run.checkpoint_before.clone(),
            run.checkpoint_after.clone(),
        ) else {
            return Err(AppError::not_found("该运行没有检查点"));
        };
        let workspace = match self.run_checkpoint_workspace(&run).await {
            Ok(workspace) => workspace,
            Err(error) => return Err(AppError::not_found(error.message)),
        };
        // diff 路径相对 Git 仓库根；房间/成员工作区可能是仓库子目录。
        let Some(repo_root) = self.checkpoints.repo_root(&workspace).await else {
            return Err(AppError::not_found("运行工作区不是 Git 仓库"));
        };
        let changed = self
            .checkpoints
            .diff(&repo_root, &before, &after)
            .await
            .map_err(|error| AppError::not_found(error.message))?;
        if !changed
            .iter()
            .any(|file| file.path == relative_path && matches!(file.status.as_str(), "A" | "M"))
        {
            return Err(AppError::not_found("文件不在本次运行产出中"));
        }
        files::read_relative_file(&repo_root, relative_path).await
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

    fn task_executor(&self) -> Option<Arc<TaskExecutorService>> {
        self.task_executor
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
        self.post_system_message_at(
            room_id,
            None,
            content,
            task_id,
            discussion,
            collaboration,
        )
        .await
    }

    /// 运行相关的系统提示：线程运行写入话题，主线运行保持原路径。
    pub async fn post_run_system_message(
        &self,
        room_id: i64,
        thread_root_id: Option<i64>,
        content: &str,
        task_id: Option<i64>,
        discussion: Option<MessageDiscussion>,
        collaboration: Option<MessageCollaboration>,
    ) -> AppResult<Message> {
        self.post_system_message_at(
            room_id,
            thread_root_id,
            content,
            task_id,
            discussion,
            collaboration,
        )
        .await
    }

    async fn post_system_message_at(
        &self,
        room_id: i64,
        thread_root_id: Option<i64>,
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
                .with_thread_root(thread_root_id)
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

    /// 记录活动：内存分配 `seq` 后先落库再广播；落库失败只告警，不阻断运行。
    async fn record_activity(
        &self,
        room_id: i64,
        run_id: i64,
        kind: RunActivityKind,
        title: &str,
        detail: Option<&str>,
        meta: RunActivityMeta,
    ) {
        let activity = self.activity.record(run_id, kind, title, detail, meta);
        if let Err(error) = self
            .run_activity_store
            .append(&activity, RUN_ACTIVITY_LIMIT as i64)
            .await
        {
            tracing::warn!(
                room_id,
                run_id,
                seq = activity.seq,
                error = %error,
                "run activity persist failed"
            );
        }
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
        batch: if editable {
            options.speech_batch.map(|batch| crate::queue::QueueBatchRef {
                batch_id: batch.batch_id,
                index: batch.index,
                total: batch.total,
            })
        } else {
            None
        },
        outcome: editable.then(|| Arc::new(Mutex::new(None))),
    }
}

/// 把一次运行结果映射为队列终态；只有带结果槽的聊天/主持人任务使用。
fn queue_outcome(result: &AppResult<AgentRun>) -> crate::queue::QueueJobOutcome {
    use crate::queue::{QueueJobOutcome, QueueJobState};
    match result {
        Ok(run) => match run.status {
            RunStatus::Succeeded => QueueJobOutcome {
                state: QueueJobState::Done,
                error: None,
            },
            RunStatus::Interrupted => QueueJobOutcome {
                state: QueueJobState::Cancelled,
                error: Some("运行已停止".to_string()),
            },
            _ => QueueJobOutcome {
                state: QueueJobState::Failed,
                error: run.error.clone(),
            },
        },
        Err(error) => QueueJobOutcome {
            state: QueueJobState::Failed,
            error: Some(error.message.clone()),
        },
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

/// 解析话题根；缺省与 null 表示主线消息。
fn parse_thread_root_id(value: Option<&Value>) -> AppResult<Option<i64>> {
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(item) => crate::services::as_positive_id(item)
            .map(Some)
            .ok_or_else(|| AppError::validation("threadRootId 必须是正整数")),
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
    thread_root_id: Option<i64>,
) -> AppResult<HandleUserMessageResult> {
    if existing.content != content
        || existing.reply_to_message_id != reply_to_id
        || existing.thread_root_id != thread_root_id
    {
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
        InteractionDecision::Answered { text } => format!("已回答：{text}"),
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

/// `@所有人` 特殊 token：展开为房间全部成员（含内置主持人）。
pub const MENTION_ALL_TOKEN: &str = "所有人";
/// `@所有伙伴` 特殊 token：展开为普通成员（排除内置主持人）。
pub const MENTION_PARTNERS_TOKEN: &str = "所有伙伴";

/// 解析消息中的 @目标：特殊 token 与成员名都按文本出现顺序去重。
///
/// `@所有人` 展开为全部成员，`@所有伙伴` 展开为普通成员，均按成员 id 升序；
/// 特殊 token 优先于同名成员，避免成员名抢占。
pub fn parse_mention_targets(content: &str, members: &[Agent]) -> Vec<Agent> {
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
    let mut mentioned: Vec<Agent> = Vec::new();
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

        // 特殊 token 优先：成员恰好同名时也按房间级广播处理。
        if let Some((token, expand_all)) = special_mention_token(rest) {
            let mut expanded: Vec<&Agent> = members
                .iter()
                .filter(|member| {
                    expand_all || member.builtin_role.is_none()
                })
                .collect();
            expanded.sort_by_key(|member| member.id);
            for agent in expanded {
                if seen.insert(agent.id) {
                    mentioned.push(agent.clone());
                }
            }
            offset = rest_start + token.len();
            continue;
        }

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

/// 匹配 `@所有人` / `@所有伙伴`；`true` 表示全部成员，`false` 表示仅普通成员。
fn special_mention_token(rest: &str) -> Option<(&'static str, bool)> {
    for (token, all) in [(MENTION_ALL_TOKEN, true), (MENTION_PARTNERS_TOKEN, false)] {
        if rest.starts_with(token) && is_mention_boundary(&rest[token.len()..]) {
            return Some((token, all));
        }
    }
    None
}

/// 兼容入口：只解析成员名（特殊 token 也会展开）。
pub fn parse_mentions(content: &str, members: &[Agent]) -> Vec<Agent> {
    parse_mention_targets(content, members)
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
    use crate::domain::agent::{AgentStatus, HarnessKind};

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
            skills: None,
            status: AgentStatus::Active,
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
    fn mention_all_expands_every_member_in_id_order() {
        // 入参顺序与 id 顺序不同；展开必须按 id 升序。
        let members = vec![agent(2, "甲"), agent(1, "乙"), agent(3, "主持人")];
        let ids: Vec<i64> = parse_mention_targets("@所有人 请报到", &members)
            .iter()
            .map(|agent| agent.id)
            .collect();
        assert_eq!(ids, vec![1, 2, 3]);
    }

    #[test]
    fn mention_partners_excludes_builtin_moderator() {
        let mut moderator = agent(3, "主持人");
        moderator.builtin_role = Some(crate::domain::agent::BuiltinAgentRole::Moderator);
        let members = vec![agent(1, "甲"), agent(2, "乙"), moderator];
        let ids: Vec<i64> = parse_mention_targets("@所有伙伴", &members)
            .iter()
            .map(|agent| agent.id)
            .collect();
        assert_eq!(ids, vec![1, 2]);

        // 混合：先命中的成员保持文本顺序，特殊 token 展开后去重。
        let mixed: Vec<i64> = parse_mention_targets("@乙 与 @所有伙伴 和 @甲", &members)
            .iter()
            .map(|agent| agent.id)
            .collect();
        assert_eq!(mixed, vec![2, 1]);
    }

    #[test]
    fn special_tokens_win_over_member_names_and_need_boundaries() {
        let named = agent(4, "所有人");
        let members = vec![agent(1, "甲"), named];
        let ids: Vec<i64> = parse_mention_targets("@所有人", &members)
            .iter()
            .map(|agent| agent.id)
            .collect();
        assert_eq!(ids, vec![1, 4], "特殊 token 应展开全部成员");

        let plain = vec![agent(1, "甲")];
        assert!(parse_mention_targets("@所有人abc", &plain).is_empty());
        assert_eq!(parse_mention_targets("@所有伙伴？", &plain).len(), 1);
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
            thread_root_id: None,
            deleted_at: None,
            thread_reply_count: 0,
            created_at: 0,
            run_started_at: None,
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
