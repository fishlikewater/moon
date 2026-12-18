//! Moon Rust 后端库入口。
//!
//! 路由、服务与存储按阶段逐步迁入；当前提供配置、数据库迁移、统一错误
//! 契约、健康检查、智能体/房间/会员/会话 API，以及消息运行与 WS 事件流。

pub mod access;
pub mod adapters;
pub mod cli;
pub mod config;
pub mod db;
pub mod domain;
pub mod error;
pub mod migration;
pub mod process;
pub mod queue;
pub mod routes;
pub mod services;
pub mod static_web;
pub mod store;
pub mod ws;

use std::path::PathBuf;
use std::sync::Arc;

use axum::extract::{Request, State};
use axum::http::HeaderValue;
use axum::middleware;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{json, Value};
use tower_http::cors::{Any, CorsLayer};

use crate::access::AccessGuard;
use crate::adapters::AdapterFactory;
use crate::db::Db;
use crate::error::{AppError, AppResult};
use crate::queue::RoomRunQueue;
use crate::services::acp_registry::AcpRegistryService;
use crate::services::agent_builder::{AgentBuilderService, AgentBuilderServiceOptions};
use crate::services::agent_memory::AgentMemoryService;
use crate::services::agent_profile::AgentProfileService;
use crate::services::diagnostics::DiagnosticsService;
use crate::services::agents::AgentService;
use crate::services::api_providers::ApiProviderService;
use crate::services::attachments::AttachmentService;
use crate::services::builtin_moderator::BuiltinModeratorService;
use crate::services::callbacks::{spawn_callback_loop, CallbackService};
use crate::services::chat::{BroadcastFn, ChatService, ChatServiceOptions};
use crate::services::collaborations::CollaborationService;
use crate::services::custom_harnesses::CustomHarnessService;
use crate::services::discussion::DiscussionService;
use crate::services::inbox::InboxService;
use crate::services::interactions::InteractionHub;
use crate::services::notifications::NotificationService;
use crate::services::onboarding::OnboardingService;
use crate::services::orchestrator::{OrchestratorEngine, PauseControl};
use crate::services::reactions::ReactionService;
use crate::services::search::SearchService;
use crate::services::suggestions::SuggestionService;
use crate::services::recovery;
use crate::services::remote_access::RemoteAccessService;
use crate::services::remote_server::RemoteServer;
use crate::services::room_history::{RoomBusyFn, RoomHistoryOptions, RoomHistoryService};
use crate::services::rooms::RoomService;
use crate::services::routine_scheduler::RoutineScheduler;
use crate::services::routines::RoutineService;
use crate::services::run_activity::{prune_expired, spawn_prune_loop};
use crate::services::sessions::SessionService;
use crate::services::settings::SettingsService;
use crate::services::sources::{spawn_source_loop, SourceService};
use crate::services::task_scheduler::{spawn_loop, TaskScheduler};
use crate::services::tasks::{TaskService, TaskServiceOptions};
use crate::services::run_report::{RunReportService, RunReportServiceOptions};
use crate::services::task_executor::TaskExecutorService;
use crate::services::timeline::TimelineService;
use crate::services::webhooks::WebhookService;
use crate::services::workflow_runtime::WorkflowRuntime;
use crate::services::workflow_triggers::WorkflowTriggerService;
use crate::services::workflows::WorkflowService;
use crate::static_web::StaticAssets;
use crate::store::{
    AgentMemoryStore, AgentStore, ApiProviderStore, AttachmentStore, CallbackStore,
    CollaborationStore, CustomHarnessStore,
    DiscussionStore, InboxStateStore, InteractionStore, MessageStore, ModelPriceStore,
    NotificationStore, QueueStore, ReadStateStore, RemoteDeviceStore, RoomStore,
    RunActivityStore, RunStore, RoutineStore, SearchStore, SessionStore,
    SettingsStore, SourceStore, TaskStore, WebhookStore, WorkflowStore, WorkflowTriggerStore,
};use crate::ws::RoomSocketHub;

/// 进程内共享状态。
#[derive(Clone)]
pub struct AppState {
    pub db: Db,
    pub agent_service: Arc<AgentService>,
    /// 智能体工作方法与长期记忆的文件读写。
    pub agent_profile_service: Arc<AgentProfileService>,
    /// 受控记忆条目：写入、撤销与 prompt 读取。
    pub agent_memory_service: Arc<AgentMemoryService>,
    /// 本地诊断聚合：只读计数与进程元信息。
    pub diagnostics_service: Arc<DiagnosticsService>,
    pub room_service: Arc<RoomService>,
    /// 跨房间收件箱：派生待办、done/snooze 覆盖与计数。
    pub inbox_service: Arc<InboxService>,
    /// 跨房间通知：运行结束/失败与待处理交互的增量提醒。
    pub notification_service: Arc<NotificationService>,
    /// 首次使用引导：完成度计数与示例房间。
    pub onboarding_service: Arc<OnboardingService>,
    /// 成员级例行任务的 CRUD 与直聊绑定。
    pub routine_service: Arc<RoutineService>,
    pub session_service: Arc<SessionService>,
    pub chat: Arc<ChatService>,
    pub task_service: Arc<TaskService>,
    /// 任务执行器：话题消息交付与任务作用域会话。
    pub task_executor_service: Arc<TaskExecutorService>,
    /// 外部来源（GitHub 轮询）与候选决策。
    pub source_service: Arc<SourceService>,
    /// 执行器运行汇报：持久化、任务联动与广播。
    pub run_report_service: Arc<RunReportService>,
    /// 终态回调：任务/工作流进入终态时投递签名事件。
    pub callback_service: Arc<CallbackService>,
    /// 定时任务调度器；生产启动时由 `spawn_loop` 驱动，测试可直接 `tick`。
    pub task_scheduler: Arc<TaskScheduler>,
    /// 例行任务调度器；与任务调度共用周期循环参数，测试可直接 `tick`。
    pub routine_scheduler: Arc<RoutineScheduler>,
    pub timeline_service: Arc<TimelineService>,
    pub history_service: Arc<RoomHistoryService>,
    pub reaction_service: Arc<ReactionService>,
    pub discussion_service: Arc<DiscussionService>,
    pub collaboration_service: Arc<CollaborationService>,
    pub orchestrator: Arc<OrchestratorEngine>,
    pub pause_control: Arc<PauseControl>,
    pub agent_builder_service: Arc<AgentBuilderService>,
    pub room_store: RoomStore,
    pub queue: Arc<RoomRunQueue>,
    pub custom_harness_store: CustomHarnessStore,
    pub custom_harness_service: Arc<CustomHarnessService>,
    pub api_provider_store: ApiProviderStore,
    pub api_provider_service: Arc<ApiProviderService>,
    /// ACP registry 目录代理：CDN 拉取 + TTL 缓存 + 快照回退。
    pub acp_registry_service: Arc<AcpRegistryService>,
    pub settings_store: SettingsStore,
    pub settings_service: Arc<SettingsService>,
    pub attachment_service: Arc<AttachmentService>,
    /// 运行级人工交互登记；待审批只存在内存，运行结束即清理。
    pub interactions: Arc<InteractionHub>,
    /// 远程访问设备会话与配对码。
    pub remote_access: Arc<RemoteAccessService>,
    /// 远程 TLS 监听；`None` 表示当前装配不提供远程访问（CLI 与测试）。
    pub remote_server: Option<Arc<RemoteServer>>,
    /// 房间 webhook 凭据与外部触发。
    pub webhook_service: Arc<WebhookService>,
    /// 脚本化工作流运行与恢复。
    pub workflow_service: Arc<WorkflowService>,
    /// 房间级工作流触发器凭据与公开触发。
    pub workflow_trigger_service: Arc<WorkflowTriggerService>,
    /// 内置前端静态资源；测试可在构造后替换为小表。
    pub web_assets: Arc<StaticAssets>,
    pub ws_hub: RoomSocketHub,
    /// 本机访问守卫；`None` 表示不启用（仅供测试装配）。
    pub access_guard: Option<AccessGuard>,
    /// 「建议下一提示」生成与内存缓存。
    pub suggestions: Arc<SuggestionService>,
    /// 模型单价与运行用量聚合。
    pub model_price_store: crate::store::ModelPriceStore,
    pub usage_service: Arc<crate::services::usage::UsageService>,
    /// 消息/任务/会话全文检索。
    pub search_service: Arc<SearchService>,
}

#[derive(Default)]
pub struct AppStateOptions {
    /// 测试注入脚本化适配器；生产使用默认工厂。
    pub adapter_factory: Option<AdapterFactory>,
    /// 外部持有同一个 hub 时可注入；默认新建。
    pub hub: Option<RoomSocketHub>,
    /// 生产入口注入守卫；未注入时 `build_app` 不挂载鉴权。
    pub access_guard: Option<AccessGuard>,
    /// 桌面入口注入远程监听；CLI 与测试保持 `None`。
    pub remote_server: Option<Arc<RemoteServer>>,
}

impl AppState {
    /// 装配 store/service，并幂等确保内置主持人存在、回填历史房间。
    pub async fn new(db: Db, storage_root: impl Into<PathBuf>) -> AppResult<Self> {
        Self::new_with_options(db, storage_root, AppStateOptions::default()).await
    }

    pub async fn new_with_options(
        db: Db,
        storage_root: impl Into<PathBuf>,
        options: AppStateOptions,
    ) -> AppResult<Self> {
        let storage_root = storage_root.into();
        // 数据目录用于执行器环境（MOON_DATA_DIR）与 CLI 端点定位；
        // 存储根通常是 `<data>/harness-sessions`，测试注入时同样成立。
        let data_dir = storage_root
            .parent()
            .map(std::path::Path::to_path_buf)
            .unwrap_or_else(|| storage_root.clone());
        let agent_store = AgentStore::new(db.clone());
        let room_store = RoomStore::new(db.clone());
        let message_store = MessageStore::new(db.clone());
        let read_state_store = ReadStateStore::new(db.clone());
        let run_store = RunStore::new(db.clone());
        let run_activity_store = RunActivityStore::new(db.clone());
        // 启动清理：只删过期活动，失败不阻断启动。
        match prune_expired(&run_activity_store).await {
            Ok(0) => {}
            Ok(deleted) => tracing::info!(deleted, "run activities pruned at startup"),
            Err(error) => tracing::warn!(%error, "run activity startup prune failed"),
        }
        let model_price_store = ModelPriceStore::new(db.clone());
        let usage_service = Arc::new(crate::services::usage::UsageService::new(
            db.clone(),
            model_price_store.clone(),
        ));
        let search_service = Arc::new(SearchService::new(SearchStore::new(db.clone())));
        let session_store = SessionStore::new(db.clone());
        let task_store = TaskStore::new(db.clone());
        let discussion_store = DiscussionStore::new(db.clone());
        let collaboration_store = CollaborationStore::new(db.clone());
        let custom_harness_store = CustomHarnessStore::new(db.clone());
        let custom_harness_service =
            Arc::new(CustomHarnessService::new(custom_harness_store.clone()));
        let api_provider_store = ApiProviderStore::new(db.clone());
        let api_provider_service = Arc::new(ApiProviderService::new(api_provider_store.clone()));
        let acp_registry_service = Arc::new(AcpRegistryService::new(include_str!(
            "assets/acp_registry_snapshot.json"
        )));
        let settings_store = SettingsStore::new(db.clone());
        let queue_store = QueueStore::new(db.clone());
        let remote_device_store = RemoteDeviceStore::new(db.clone());
        let remote_access = Arc::new(RemoteAccessService::new(remote_device_store));
        let settings_service = Arc::new(SettingsService::new(settings_store.clone()));
        let attachment_store = AttachmentStore::new(db.clone());
        let attachment_service = Arc::new(AttachmentService::new(
            attachment_store,
            room_store.clone(),
            settings_service.clone(),
        ));
        let queue = Arc::new(RoomRunQueue::with_store(queue_store.clone()));
        // 恢复上次进程退出时仍暂停的房间；没有任务的暂停房间也预建 slot。
        queue.seed_paused(&queue_store.list_paused_rooms().await?);
        let hub = options.hub.unwrap_or_default();

        let session_service = Arc::new(SessionService::new(
            session_store,
            room_store.clone(),
            storage_root.clone(),
        ));
        let builtin_moderator =
            BuiltinModeratorService::new(agent_store.clone(), room_store.clone());
        builtin_moderator.ensure_and_backfill().await?;

        let agent_service = Arc::new(AgentService::new(
            agent_store.clone(),
            session_service.clone(),
            custom_harness_store.clone(),
            api_provider_store.clone(),
            room_store.clone(),
        ));
        let interaction_store = InteractionStore::new(db.clone());
        let inbox_state_store = InboxStateStore::new(db.clone());
        let inbox_service = Arc::new(InboxService::new(
            collaboration_store.clone(),
            room_store.clone(),
            agent_store.clone(),
            interaction_store.clone(),
            run_store.clone(),
            task_store.clone(),
            WorkflowStore::new(db.clone()),
            SourceStore::new(db.clone()),
            read_state_store.clone(),
            inbox_state_store,
        ));
        let notification_service = Arc::new(NotificationService::new(
            NotificationStore::new(db.clone()),
        ));
        let room_service = Arc::new(RoomService::new(
            room_store.clone(),
            message_store.clone(),
            read_state_store.clone(),
            run_store.clone(),
            interaction_store.clone(),
            agent_store.clone(),
            builtin_moderator,
            session_service.clone(),
            storage_root.clone(),
        ));
        let onboarding_service = Arc::new(OnboardingService::new(db.clone(), room_service.clone()));

        let broadcast: BroadcastFn = {
            let hub = hub.clone();
            Arc::new(move |room_id, event| hub.broadcast(room_id, event))
        };
        let reaction_service = Arc::new(ReactionService::new(
            message_store.clone(),
            room_store.clone(),
            broadcast.clone(),
        ));
        let adapter_factory: AdapterFactory = {
            let custom_harness_store = custom_harness_store.clone();
            let api_provider_store = api_provider_store.clone();
            options.adapter_factory.clone().unwrap_or_else(|| {
                crate::adapters::default_adapter_factory(custom_harness_store, api_provider_store)
            })
        };
        let interactions = Arc::new(InteractionHub::with_store(interaction_store));
        let checkpoints = Arc::new(crate::services::checkpoints::CheckpointService::new(
            storage_root.clone(),
        ));
        let worktrees = Arc::new(crate::services::worktrees::WorktreeService::new(
            storage_root.clone(),
        ));
        let suggestions = Arc::new(SuggestionService::new(
            settings_service.clone(),
            api_provider_store.clone(),
            message_store.clone(),
            room_store.clone(),
            broadcast.clone(),
        ));
        let agent_profile_service = Arc::new(AgentProfileService::new(&storage_root));
        let agent_memory_service = Arc::new(AgentMemoryService::new(AgentMemoryStore::new(
            db.clone(),
        )));
        let diagnostics_service = Arc::new(DiagnosticsService::new(
            db.clone(),
            storage_root.clone(),
        ));
        let chat = Arc::new(ChatService::new(ChatServiceOptions {
            rooms: room_store.clone(),
            messages: message_store.clone(),
            runs: run_store.clone(),
            agents: agent_store.clone(),
            queue: queue.clone(),
            broadcast: broadcast.clone(),
            adapter_factory: Some(adapter_factory.clone()),
            session_service: Some(session_service.clone()),
            attachments: attachment_service.clone(),
            settings: settings_service.clone(),
            interactions: interactions.clone(),
            checkpoints,
            worktrees: worktrees.clone(),
            model_prices: model_price_store.clone(),
            suggestions: Some(suggestions.clone()),
            agent_profiles: agent_profile_service.clone(),
            agent_memories: agent_memory_service.clone(),
            run_activity_store: run_activity_store.clone(),
            custom_harnesses: custom_harness_store.clone(),
            data_dir: data_dir.clone(),
        }));

        let routine_store = RoutineStore::new(db.clone());
        let routine_service = Arc::new(RoutineService::new(
            routine_store.clone(),
            agent_store.clone(),
            room_service.clone(),
        ));
        let routine_scheduler = Arc::new(RoutineScheduler::new(
            routine_store,
            agent_store.clone(),
            chat.clone(),
        ));

        // 会话归档/删除与历史清理需要知道房间是否仍有排队或运行中的任务。
        let is_room_busy: RoomBusyFn = {
            let chat_weak = Arc::downgrade(&chat);
            Arc::new(move |room_id| {
                chat_weak
                    .upgrade()
                    .is_some_and(|service| service.is_room_busy(room_id))
            })
        };
        session_service.set_busy_checker(is_room_busy.clone());

        let task_service = Arc::new(TaskService::new(TaskServiceOptions {
            rooms: room_store.clone(),
            tasks: task_store.clone(),
            worktrees,
            broadcast: broadcast.clone(),
        }));
        let run_report_service = Arc::new(RunReportService::new(RunReportServiceOptions {
            db: db.clone(),
            runs: run_store.clone(),
            tasks: task_store.clone(),
            task_service: task_service.clone(),
            broadcast: broadcast.clone(),
        }));
        let callback_service = Arc::new(CallbackService::new(
            CallbackStore::new(db.clone()),
            WebhookStore::new(db.clone()),
            WorkflowTriggerStore::new(db.clone()),
        ));
        task_service.set_callback_service(callback_service.clone());
        let task_executor_service = Arc::new(TaskExecutorService::new(
            chat.clone(),
            room_store.clone(),
            task_store.clone(),
            message_store.clone(),
            SourceStore::new(db.clone()),
            WebhookStore::new(db.clone()),
            task_service.clone(),
        ));
        chat.set_task_executor(Arc::downgrade(&task_executor_service));
        let collaboration_service = Arc::new(CollaborationService::new(
            room_store.clone(),
            collaboration_store.clone(),
            message_store.clone(),
            broadcast.clone(),
        ));
        chat.set_collaboration_service(collaboration_service.clone());
        let pause_control = Arc::new(PauseControl::new());
        let orchestrator = Arc::new(OrchestratorEngine::new(
            room_store.clone(),
            task_store.clone(),
            agent_store.clone(),
            message_store.clone(),
            chat.clone(),
            task_service.clone(),
            broadcast.clone(),
            pause_control.clone(),
        ));
        let task_scheduler = Arc::new(TaskScheduler::new(
            task_store.clone(),
            task_service.clone(),
            orchestrator.clone(),
        ));
        let source_service = Arc::new(SourceService::new(
            SourceStore::new(db.clone()),
            room_store.clone(),
            task_store.clone(),
            task_service.clone(),
            task_executor_service.clone(),
            orchestrator.clone(),
        ));
        chat.set_orchestrator(Arc::downgrade(&orchestrator));
        let webhook_service = Arc::new(WebhookService::new(
            WebhookStore::new(db.clone()),
            room_store.clone(),
            task_service.clone(),
            task_store.clone(),
        ));
        let discussion_service = Arc::new(DiscussionService::new(
            room_store.clone(),
            agent_store.clone(),
            message_store.clone(),
            discussion_store.clone(),
            chat.clone(),
            broadcast.clone(),
        ));
        chat.set_discussion_service(Arc::downgrade(&discussion_service));
        chat.set_task_service(Arc::downgrade(&task_service));
        let agent_builder_service =
            Arc::new(AgentBuilderService::new(AgentBuilderServiceOptions {
                agents: agent_store.clone(),
                custom_harnesses: custom_harness_store.clone(),
                adapter_factory,
                workspace_dir: storage_root.join("agent-builder"),
                catalog_reader: None,
                api_providers: Some(Arc::new(api_provider_store.clone())),
                settings: settings_service.clone(),
            }));
        let timeline_service = Arc::new(TimelineService::new(
            task_store.clone(),
            message_store.clone(),
            run_store.clone(),
        ));
        let history_service = Arc::new(RoomHistoryService::new(RoomHistoryOptions {
            rooms: room_store.clone(),
            messages: message_store,
            runs: run_store,
            is_room_busy,
            broadcast: broadcast.clone(),
            attachments: attachment_service.clone(),
        }));

        // 启动时把上次残留的 streaming/running/讨论一致化为终态；重复执行无副作用。
        let recovery = recovery::recover_interrupted(
            &db,
            Some(&discussion_store),
            Some(&collaboration_store),
            Some(&broadcast),
        )
        .await?;
        tracing::info!(
            streaming_messages = recovery.streaming_messages,
            running_runs = recovery.running_runs,
            blocked_tasks = recovery.blocked_tasks,
            interrupted_discussions = recovery.interrupted_discussions,
            interrupted_collaborations = recovery.interrupted_collaborations,
            orphaned_interactions = recovery.orphaned_interactions,
            "startup recovery"
        );

        // 恢复上次退出时尚未开跑的聊天/主持人任务；running 痕迹已由上面的
        // 恢复标记为 interrupted，不会重复执行。
        chat.restore_persisted_queue().await?;

        // 自动续跑被中断编排的任务：默认开启，可配置关闭；单任务失败只告警。
        if settings_service.get().await?.settings.auto_resume_tasks {
            let mut resumed = 0_u64;
            for task_id in &recovery.blocked_task_ids {
                let task = match task_store.get_by_id(*task_id).await {
                    Ok(Some(task)) => task,
                    Ok(None) => continue,
                    Err(error) => {
                        tracing::warn!(task_id, %error, "读取待续跑任务失败");
                        continue;
                    }
                };
                if let Err(error) = chat
                    .post_system_message(
                        task.room_id,
                        crate::services::recovery::RECOVERY_RESUME_NOTE,
                        Some(task.id),
                        None,
                        None,
                    )
                    .await
                {
                    tracing::warn!(task_id, %error, "写入恢复注记失败");
                }
                match task_service.activate(&task.id.to_string()).await {
                    Ok((task, _)) => {
                        if !orchestrator.is_running(task.id) {
                            orchestrator.start(task.id);
                        }
                        resumed += 1;
                    }
                    Err(error) => {
                        tracing::error!(task_id, error = %error.message, "自动续跑任务失败");
                    }
                }
            }
            if resumed > 0 {
                tracing::info!(resumed, "startup auto-resumed orchestration tasks");
            }
        }

        // 工作流运行：遗留 running 全部暂停，由显式 resume 继续。
        let workflows_dir = storage_root
            .parent()
            .map(|parent| parent.join("workflows"))
            .unwrap_or_else(|| storage_root.join("workflows"));
        let workflow_service = Arc::new(WorkflowService::new(
            WorkflowRuntime::new(workflows_dir),
            WorkflowStore::new(db.clone()),
            Arc::clone(&chat),
            agent_store.clone(),
            room_store.clone(),
        ));
        workflow_service.set_callback_service(callback_service.clone());
        workflow_service.recover_after_restart().await?;
        let workflow_trigger_service = Arc::new(WorkflowTriggerService::new(
            WorkflowTriggerStore::new(db.clone()),
            room_store.clone(),
            Arc::clone(&workflow_service),
        ));

        // 定时任务调度：首轮延迟一个周期，避免与启动恢复抢跑。
        spawn_loop(task_scheduler.clone(), std::time::Duration::from_secs(15));
        // 来源轮询：同样首轮延迟，按每个来源的 pollSecs 自行节流。
        spawn_source_loop(source_service.clone(), std::time::Duration::from_secs(15));
        // 终态回调重试：周期取 5 秒，退避由 next_at 控制。
        spawn_callback_loop(callback_service.clone(), std::time::Duration::from_secs(5));
        // 例行任务调度：与任务调度共用周期循环参数，互不阻塞。
        crate::services::routine_scheduler::spawn_routine_loop(
            routine_scheduler.clone(),
            std::time::Duration::from_secs(15),
        );
        // 运行活动保留期清理：首轮已在上方执行，循环按 6 小时周期兜底。
        spawn_prune_loop(
            run_activity_store,
            std::time::Duration::from_secs(6 * 60 * 60),
        );

        Ok(Self {
            db,
            agent_service,
            agent_profile_service,
            agent_memory_service,
            diagnostics_service,
            room_service,
            routine_service,
            session_service,
            chat,
            task_service,
            task_executor_service,
            source_service,
            run_report_service,
            callback_service,
            task_scheduler,
            routine_scheduler,
            timeline_service,
            history_service,
            reaction_service,
            discussion_service,
            collaboration_service,
            orchestrator,
            pause_control,
            agent_builder_service,
            room_store,
            inbox_service,
            notification_service,
            onboarding_service,
            queue,
            custom_harness_store,
            custom_harness_service,
            api_provider_store,
            api_provider_service,
            acp_registry_service,
            settings_store,
            settings_service,
            attachment_service,
            interactions,
            remote_access,
            remote_server: options.remote_server,
            webhook_service,
            workflow_service,
            workflow_trigger_service,
            web_assets: Arc::new(StaticAssets::embedded()),
            ws_hub: hub,
            access_guard: options.access_guard,
            suggestions,
            model_price_store,
            usage_service,
            search_service,
        })
    }
}

pub fn build_app(state: AppState) -> Router {
    // Tauri 桌面端窗口从 `tauri.localhost` 加载页面，HTTP 请求跨到本机 API；
    // 只允许 Tauri 自身与本地 Vite 开发页面的来源。来源集合由 `access`
    // 统一持有，CORS 与 WebSocket 升级校验共用同一份。
    let cors = CorsLayer::new()
        .allow_origin(access::ALLOWED_ORIGINS.map(HeaderValue::from_static))
        .allow_methods(Any)
        .allow_headers(Any);

    let mut router = Router::new()
        .merge(routes::agents::router())
        .merge(routes::agent_profile::router())
        .merge(routes::agent_memory::router())
        .merge(routes::diagnostics::router())
        .merge(routes::acp_registry::router())
        .merge(routes::custom_harnesses::router())
        .merge(routes::api_providers::router())
        .merge(routes::rooms::router())
        .merge(routes::inbox::router())
        .merge(routes::notifications::router())
        .merge(routes::onboarding::router())
        .merge(routes::search::router())
        .merge(routes::messages::router())
        .merge(routes::attachments::router())
        .merge(routes::files::router())
        .merge(routes::skills::router())
        .merge(routes::runs::router())
        .merge(routes::sessions::router())
        .merge(routes::tasks::router())
        .merge(routes::sources::router())
        .merge(routes::timeline::router())
        .merge(routes::usage::router())
        .merge(routes::discussions::router())
        .merge(routes::collaborations::router())
        .merge(routes::orchestration::router())
        .merge(routes::webhooks::router())
        .merge(routes::workflows::router())
        .merge(routes::remote::router())
        .merge(routes::agent_builder::router())
        .merge(routes::harnesses::router())
        .merge(routes::settings::router())
        .merge(ws::router())
        .route("/api/health", get(health))
        .fallback(fallback);

    // 守卫是数据驱动的：只有注入了守卫的装配才挂载中间件与票据端点，
    // 测试装配保持既有“无鉴权”行为。
    if state.access_guard.is_some() {
        router = router
            .route(access::WS_TICKET_PATH, post(access::ws_ticket_handler))
            .layer(middleware::from_fn_with_state(
                state.clone(),
                access::guard_middleware,
            ));
    }

    // 守卫在 CORS 之内：跨源预检由 CORS 先短路，避免 OPTIONS 被 401。
    router.layer(cors).with_state(state)
}

/// 远程 TLS 入口复用同一 Router，并给请求打上远程来源标记。
pub fn build_remote_app(state: AppState) -> Router {
    build_app(state).layer(middleware::from_fn(access::mark_remote_entry))
}

/// 按已保存设置应用远程监听；启动失败把错误留在状态里，不阻断进程。
pub async fn apply_remote_access(state: &AppState) -> AppResult<()> {
    let Some(server) = &state.remote_server else {
        return Ok(());
    };
    let settings = state.settings_service.get().await?.settings;
    let port = u16::try_from(settings.remote_access_port).unwrap_or(8443);
    server
        .apply(
            settings.remote_access_enabled,
            port,
            build_remote_app(state.clone()),
        )
        .await?;
    Ok(())
}

async fn health() -> Json<Value> {
    Json(json!({ "ok": true }))
}

/// 非 API 路径先尝试内置静态资源（SPA 回落）；API 路径保持 JSON 404。
async fn fallback(State(state): State<AppState>, request: Request) -> Response {
    let method = request.method().clone();
    let path = request.uri().path().to_string();
    if !path.starts_with("/api") {
        if let Some(response) = state.web_assets.serve(&path) {
            return response;
        }
    }
    AppError::not_found(format!("接口不存在：{method} {path}")).into_response()
}
