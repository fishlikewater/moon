//! 单轮智能体执行：流式消费、终态落定与消息写入器。

use super::*;

use crate::domain::agent::{AgentStatus, HarnessKind, ModelConfig};
use crate::domain::run::ModelAttempt;
use crate::services::model_fallback;

impl ChatService {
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
        // 暂停只影响新运行：入队时拿到的 agent 可能是旧快照，按库内最新状态判定。
        let status = match self.agents.get_by_id(agent.id).await? {
            Some(current) => current.status,
            None => agent.status,
        };
        if status == AgentStatus::Paused {
            return Err(AppError::constraint("智能体已暂停，暂不接受新运行"));
        }
        // 执行器运行使用任务作用域会话，指令自带任务上下文，强制跳过房间历史。
        let mut effective_options = options.clone();
        if effective_options.executor_task_id.is_some() {
            effective_options.skip_room_context = true;
        }
        let options = &effective_options;
        let room = self.require_room(room_id).await?;
        self.interactions
            .sync_room_permission_mode(room_id, room.permission_mode);

        // 复用会话时 harness 侧已持有对话上下文，只补它尚未看过的房间增量；
        // 首次复用（尚无 harness 会话 ID）先注入一次最近历史作为 bootstrap。
        // 话题运行使用独立会话键与独立历史窗口；任务执行器运行任务维度优先。
        let run_session = match &self.session_service {
            Some(service) => match options.executor_task_id {
                Some(executor_task_id) => {
                    service
                        .resolve_executor_run_session(
                            room_id,
                            agent,
                            options.thread_root_id,
                            executor_task_id,
                        )
                        .await?
                }
                None => match options.thread_root_id {
                    Some(root_id) => {
                        service
                            .resolve_thread_run_session(room_id, agent, root_id)
                            .await?
                    }
                    None => service.resolve_run_session(room_id, agent).await?,
                },
            },
            None => None,
        };
        let session_state = run_session.as_ref().map(|session| SessionHistoryState {
            session_id: Some(session.id),
            has_harness_session: session.context.harness_session_id.is_some(),
            last_context_message_id: session.context.last_context_message_id,
            system_prompt_hash: session.context.system_prompt_hash.clone(),
        });
        let loaded = self
            .load_history(
                room_id,
                agent,
                session_state.as_ref(),
                options.skip_room_context || options.replay_prompt,
                options.thread_root_id,
            )
            .await?;
        let system_prompt = if options.skip_room_context && !options.replay_prompt {
            None
        } else {
            let profile = if agent.builtin_role.is_some() {
                self.agent_profiles.empty(agent.id)
            } else {
                self.agent_profiles.load(agent.id).await?
            };
            let memories = if agent.builtin_role.is_some() {
                Vec::new()
            } else {
                self.agent_memories.active_for_prompt(agent.id).await?
            };
            Some(compose_system_prompt(&room, agent, &profile, &memories))
        };
        let system_prompt_hash = system_prompt.as_deref().map(hash_text);
        let system_prompt_delivered = match (&system_prompt_hash, session_state.as_ref()) {
            (Some(hash), Some(session)) => {
                session.system_prompt_hash.as_deref() == Some(hash.as_str())
            }
            _ => false,
        };
        let skill_index =
            crate::services::skills::room_skill_index(&self.rooms, room.id, agent.skills.as_deref())
                .await;
        // 仅在切换 harness 后的首个 bootstrap 注入交接摘要；普通首次、
        // 已建立 harness 会话、外部自带上下文与主持人聊天都不注入。
        let should_handover = run_session.as_ref().is_some_and(|session| {
            handover::should_inject_handover(
                session.handover_from_harness,
                session.context.harness_session_id.is_some(),
                options,
            )
        });
        let handover = if should_handover {
            let from = run_session
                .as_ref()
                .and_then(|session| session.handover_from_harness)
                .expect("guarded by should_handover");
            match self
                .build_handover_summary(&room, agent, options.thread_root_id, from)
                .await
            {
                Ok(summary) => Some(summary),
                Err(error) => {
                    tracing::warn!(
                        room_id,
                        agent_id = agent.id,
                        error = %error,
                        "handover summary build failed; running without it"
                    );
                    None
                }
            }
        } else {
            None
        };
        let prompt = if options.replay_prompt {
            instruction.to_string()
        } else {
            self.build_prompt(
                &room,
                agent,
                &loaded.recent,
                &loaded.older_unread,
                instruction,
                &skill_index,
                options,
                handover.as_deref(),
            )
            .await?
        };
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

        let (model_id, model_price_micros) =
            self.model_snapshot(agent.model_config.as_ref()).await;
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
        // 任务运行注入 Moon 控制面环境：执行器可用 MOON_CLI report/ask。
        let moon = task_id.map(|task_id| crate::domain::run_event::MoonRunContext {
            run_id: run.id,
            room_id,
            task_id: Some(task_id),
            cli_path: self.cli_path.clone(),
            data_dir: self.data_dir.to_string_lossy().into_owned(),
            api_base: crate::cli::endpoint_base_url(&self.data_dir),
        });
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
                thread_root_id: options.thread_root_id,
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
        // 占位消息的 created_at 先锚定到首次内容产出时刻，避免活动被排到回复之后。
        let mut current_message_started = false;
        let progress_enabled = options.progress.unwrap_or(!options.moderator_chat);

        let mut segment = String::new();
        let mut progress_count = 0_usize;
        let mut shown_progress = String::new();
        let mut final_text: Option<String> = None;
        let mut failure: Option<(RunFailureKind, String)> = None;
        let mut reasoning_buffer = String::new();
        let mut tool_names: HashMap<String, String> = HashMap::new();
        let mut seen_tool_calls: HashSet<String> = HashSet::new();
        let mut pending_interactions: HashMap<String, InteractionRequest> = HashMap::new();

        // 模型候选链：初始尝试为主模型；换路后不再尝试主模型或其他候选。
        let primary_config = agent.model_config.clone();
        let mut attempt_config = primary_config.clone();
        let mut fallback = primary_config
            .as_ref()
            .and_then(model_fallback::fallback_config);
        let mut attempts = vec![ModelAttempt {
            model: model_fallback::model_label(&attempt_config),
            failure_kind: None,
            error: None,
        }];
        let mut switched = false;

        // 检查点在首次成功创建适配器时确定工作区，流结束后仍要用同一路径。
        let mut checkpoint_workspace: Option<std::path::PathBuf> = None;
        let mut checkpoint_before: Option<String> = None;
        let mut cancelled = false;
        loop {
            // 每次尝试复用同一运行、消息与检查点；审批表按尝试重置。
            pending_interactions.clear();
            let attempt_agent = Agent {
                model_config: attempt_config.clone(),
                ..agent.clone()
            };
            let adapter = (self.adapter_factory)(&attempt_agent);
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
                    // 运行前检查点只在首次尝试创建；换路复用同一快照。
                    if checkpoint_workspace.is_none() {
                        checkpoint_workspace = Some(std::path::PathBuf::from(&workspace_dir));
                        if let Some(workspace) = checkpoint_workspace.as_ref() {
                            checkpoint_before =
                                self.checkpoint_snapshot(workspace, run.id, "before", None).await;
                        }
                    }
                    let run_config = self
                        .settings
                        .with_harness_bin_override(
                            attempt_agent.harness,
                            attempt_config.clone(),
                        )
                        .await?;
                    let input = RunInput {
                        prompt: prompt.clone(),
                        workspace_dir,
                        additional_directories,
                        config: run_config,
                        session: run_session.as_ref().map(|session| session.context.clone()),
                        system_prompt: system_prompt.clone(),
                        system_prompt_delivered,
                        permission_mode: Some(room.permission_mode),
                        timeout: self.settings.run_timeout().await?,
                        moon: moon.clone(),
                    };
                    let interactions = self.interactions.begin(room_id, run.id);
                    let broker: Arc<dyn crate::domain::interaction::InteractionBroker> =
                        Arc::new(interactions.clone());
                    // 事件循环内的任一 `?` 早退都必须先收尾审批：落库 orphaned
                    // 并广播取消，让旧页面立即移除卡片。
                    macro_rules! try_or_finish_interactions {
                        ($expr:expr) => {
                            match $expr {
                                Ok(value) => value,
                                Err(error) => {
                                    match interactions.finish().await {
                                        Ok(records) => {
                                            for record in records {
                                                self.broadcast(
                                                    room_id,
                                                    RoomEvent::InteractionResolved {
                                                        room_id,
                                                        run_id: run.id,
                                                        interaction_id: record.request.id,
                                                        decision: InteractionDecision::Cancelled,
                                                    },
                                                );
                                            }
                                        }
                                        Err(cleanup_error) => {
                                            tracing::warn!(
                                                error = %cleanup_error,
                                                "运行早退时清理审批失败"
                                            );
                                        }
                                    }
                                    return Err(error);
                                }
                            }
                        };
                    }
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
                                self.flush_reasoning(room_id, run.id, &mut reasoning_buffer)
                                    .await;
                            }
                            continue;
                        }
                        self.flush_reasoning(room_id, run.id, &mut reasoning_buffer)
                            .await;

                        match event {
                            RunEvent::TextDelta(text) => {
                                segment.push_str(&text);
                                let mut anchor: Option<i64> = None;
                                if !text.is_empty() && !current_message_started {
                                    current_message_started = true;
                                    let at = crate::domain::now_ms();
                                    match self
                                        .messages
                                        .update(
                                            current_message.id,
                                            UpdateMessageInput {
                                                created_at: Some(at),
                                                ..UpdateMessageInput::default()
                                            },
                                        )
                                        .await
                                    {
                                        Ok(Some(updated)) => current_message = updated,
                                        Ok(None) => {}
                                        Err(error) => {
                                            tracing::warn!(
                                                room_id,
                                                run_id = run.id,
                                                message_id = current_message.id,
                                                error = %error.message,
                                                "message content time anchor failed"
                                            );
                                        }
                                    }
                                    anchor = Some(at);
                                }
                                if streaming {
                                    writer.push(&text, anchor).await;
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
                                    // 模型常以多行空白收尾；进度消息按纯文本 pre-wrap
                                    // 展示，保留首尾空白会在消息之间撑出大片空白。
                                    let progress_text = segment.trim().to_string();
                                    let progress = try_or_finish_interactions!(
                                        self.messages
                                            .update(
                                                current_message.id,
                                                UpdateMessageInput {
                                                    content: Some(progress_text.clone()),
                                                    status: Some(MessageStatus::Final),
                                                    kind: Some(MessageKind::Progress),
                                                    ..UpdateMessageInput::default()
                                                },
                                            )
                                            .await
                                    )
                                    .unwrap_or_else(|| {
                                            apply_message_update(
                                                &current_message,
                                                &progress_text,
                                                MessageStatus::Final,
                                                MessageKind::Progress,
                                            )
                                        });
                                    let cleared = try_or_finish_interactions!(
                                        self.messages
                                            .clear_structured_metadata(current_message.id)
                                            .await
                                    );
                                    let progress = cleared.unwrap_or(progress);
                                    self.broadcast(room_id, RoomEvent::MessageFinal {
                                        room_id,
                                        message: progress,
                                    });

                                    current_message = try_or_finish_interactions!(
                                        self.messages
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
                                                thread_root_id: options.thread_root_id,
                                                discussion: discussion.clone(),
                                                collaboration: collaboration.clone(),
                                            })
                                            .await
                                    );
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
                                    current_message_started = false;
                                    progress_count += 1;
                                    shown_progress.push_str(&segment);
                                    segment.clear();
                                }
                                tool_names.insert(tool_call_id.clone(), name.clone());
                                self.record_activity(
                                    room_id,
                                    run.id,
                                    RunActivityKind::Tool,
                                    &format!("调用 {name}"),
                                    summarize_tool_payload(&input).as_deref(),
                                    RunActivityMeta {
                                        tool_call_id: Some(tool_call_id),
                                        tool_name: Some(name),
                                        input: Some(input),
                                        ok: None,
                                    },
                                )
                                .await;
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
                                    Some(detail.as_str()),
                                    RunActivityMeta {
                                        tool_call_id,
                                        ok: Some(ok),
                                        ..RunActivityMeta::default()
                                    },
                                )
                                .await;
                            }
                            RunEvent::Usage {
                                token_count,
                                context_size,
                                tool_call_count,
                                duration_ms,
                            } => {
                                // 先落库再广播：运行详情即使错过 WS 事件也能读取用量。
                                try_or_finish_interactions!(
                                    self.runs
                                        .set_usage(run.id, token_count, context_size)
                                        .await
                                );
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
                                        RunActivityMeta::default(),
                                    )
                                    .await;
                                }
                            }
                            RunEvent::Status(text) => {
                                self.record_activity(
                                    room_id,
                                    run.id,
                                    RunActivityKind::Status,
                                    "阶段提示",
                                    Some(&text),
                                    RunActivityMeta::default(),
                                )
                                .await;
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
                                        try_or_finish_interactions!(
                                            self.runs
                                                .attach_session(run.id, &harness_session_id)
                                                .await
                                        );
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
                                    RunActivityMeta::default(),
                                )
                                .await;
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
                                    RunActivityMeta::default(),
                                )
                                .await;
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
                    // 运行结束清理残留审批：落库 orphaned 并向房间广播取消，
                    // 让旧页面立即移除卡片（等待中的 future 会按取消返回）。
                    let pending = interactions.finish().await?;
                    for record in pending {
                        self.broadcast(room_id, RoomEvent::InteractionResolved {
                            room_id,
                            run_id: run.id,
                            interaction_id: record.request.id,
                            decision: InteractionDecision::Cancelled,
                        });
                    }
                }
            }

            if cancelled {
                break;
            }

            // 只有可换路分类、尚未换路、存在候选，且本轮没有可见输出/进度
            // 消息/工具调用/待处理审批时才切换一次；否则保持原失败语义。
            let can_switch = failure.as_ref().is_some_and(|(kind, _)| {
                model_fallback::should_switch(*kind)
                    && !switched
                    && fallback.is_some()
                    && segment.is_empty()
                    && final_text.is_none()
                    && progress_count == 0
                    && seen_tool_calls.is_empty()
                    && pending_interactions.is_empty()
            });
            if !can_switch {
                break;
            }

            let (kind, message) = failure.take().expect("can_switch 已确认失败");
            if let Some(last) = attempts.last_mut() {
                last.failure_kind = Some(kind);
                last.error = Some(message);
            }
            let next = fallback.take().expect("can_switch 已确认候选存在");
            let next_model = model_fallback::model_label(&Some(next.clone()));
            attempts.push(ModelAttempt {
                model: next_model,
                failure_kind: None,
                error: None,
            });
            let (next_model_id, next_price) = self.model_snapshot(Some(&next)).await;
            self.runs
                .set_model(run.id, next_model_id.as_deref(), next_price)
                .await?;
            self.runs.set_model_attempts(run.id, &attempts).await?;
            self.record_activity(
                room_id,
                run.id,
                RunActivityKind::Status,
                "模型切换",
                Some(&format!(
                    "切换到模型 {}",
                    next_model_id.as_deref().unwrap_or("未配置")
                )),
                RunActivityMeta::default(),
            )
            .await;
            attempt_config = Some(next);
            switched = true;
            // 候选从干净状态开始：不拼接主模型的部分输出或推理。
            reasoning_buffer.clear();
            final_text = None;
            tool_names.clear();
            continue;
        }

        // 运行后检查点：以运行前 SHA 为 parent，形成同一运行可追溯的两次快照。
        if let Some(workspace) = checkpoint_workspace.as_ref() {
            self.checkpoint_snapshot(workspace, run.id, "after", checkpoint_before.as_deref())
                .await;
        }

        // 流结束时把最后一段推理落定，不丢弃已产生的活动。
        self.flush_reasoning(room_id, run.id, &mut reasoning_buffer)
            .await;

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
                        created_at: if current_message_started {
                            None
                        } else {
                            Some(crate::domain::now_ms())
                        },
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
            if let Some(last) = attempts.last_mut() {
                last.failure_kind = Some(RunFailureKind::Interrupted);
                last.error = Some("运行已停止".to_string());
            }
            let stopped_run = self
                .runs
                .finish(
                    run.id,
                    crate::store::runs::FinishRunInput {
                        status: RunStatus::Interrupted,
                        result: Some(stopped_content),
                        error: Some("运行已停止".to_string()),
                        failure_kind: Some(RunFailureKind::Interrupted),
                        model_attempts: attempts.clone(),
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
            self.post_run_system_message(
                room_id,
                options.thread_root_id,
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

        // `NO_REPLY` 哨兵：成功运行明确表示不发言。按成功落定但不落回复消息；
        // 跳过结构化解析、建议与归档，保留会话水位提交。
        let silent = failure.is_none() && content.trim() == "NO_REPLY";
        // 结构化输出在终态前转换：展示文本剥离协议块，后续动作等消息落地后执行。
        let mut discussion_patch: Option<DiscussionMetadataPatch> = None;
        let mut moderator_extraction: Option<ModeratorChatExtraction> = None;
        if failure.is_none() && !silent {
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
            // 运行期认证失败回写注册表，让管理页出现登录引导；尽力而为，
            // 回写失败只告警，不影响本次运行的失败终态。
            if failure_kind == RunFailureKind::Auth && agent.harness == HarnessKind::Acp {
                if let Some(harness_id) = agent.custom_harness_id {
                    let error_text =
                        crate::services::custom_harnesses::truncate_probe_error(&message);
                    if let Err(error) = self
                        .custom_harnesses
                        .save_probe_failure(harness_id, &error_text, crate::domain::now_ms(), None)
                        .await
                    {
                        tracing::warn!(
                            harness_id,
                            error = %error.message,
                            "运行认证失败回写注册表失败"
                        );
                    }
                }
            }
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
                        created_at: if current_message_started {
                            None
                        } else {
                            Some(crate::domain::now_ms())
                        },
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
            if let Some(last) = attempts.last_mut() {
                last.failure_kind = Some(failure_kind);
                last.error = Some(message.clone());
            }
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
                        model_attempts: attempts.clone(),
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
            self.post_run_system_message(
                room_id,
                options.thread_root_id,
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
        let mut final_message = if silent {
            // 静默运行不留空气泡：删除占位并广播删除，前端据此清理运行态。
            self.messages.delete_by_ids(&[current_message.id]).await?;
            self.broadcast(
                room_id,
                RoomEvent::MessageDeleted {
                    room_id,
                    message_id: current_message.id,
                    run_id: Some(run.id),
                },
            );
            current_message.clone()
        } else {
            self.messages
                .update(
                    current_message.id,
                    UpdateMessageInput {
                        content: Some(content.clone()),
                        status: Some(MessageStatus::Final),
                        kind: Some(MessageKind::Reply),
                        created_at: if current_message_started {
                            None
                        } else {
                            Some(crate::domain::now_ms())
                        },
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
                })
        };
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
        // 成功终态：最后一条尝试保持无失败分类。
        if let Some(last) = attempts.last_mut() {
            last.failure_kind = None;
            last.error = None;
        }
        let mut finished = self
            .runs
            .finish(
                run.id,
                crate::store::runs::FinishRunInput {
                    status: RunStatus::Succeeded,
                    result: if silent { None } else { Some(content.clone()) },
                    error: None,
                    failure_kind: None,
                    model_attempts: attempts.clone(),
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
        // 静默运行：水位与 hash 已提交，但不广播 MessageFinal、不生成建议、不归档。
        if silent {
            finished.silent = true;
            tracing::info!(
                event = "agent_run_silent",
                room_id,
                agent_id = agent.id,
                run_id = run.id,
                duration_ms = started_at.elapsed().as_millis() as u64,
                "agent run finished with NO_REPLY"
            );
            return Ok(finished);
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
        // 线程运行只写话题，不更新主线建议。生成失败只记日志，不阻塞终态。
        if !options.moderator_chat
            && options.finalize.is_none()
            && options.collaboration.is_none()
            && !options.skip_room_context
            && options.thread_root_id.is_none()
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
                self.post_run_system_message(
                    room_id,
                    options.thread_root_id,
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

    /// 读取模型 id 与每百万 token 单价快照；单价失败只警告并留空，不阻塞运行。
    async fn model_snapshot(
        &self,
        config: Option<&ModelConfig>,
    ) -> (Option<String>, Option<i64>) {
        let model_id = config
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
        (model_id, model_price_micros)
    }

    /// 推理片段收束时落一条「思考」活动；空文本只清空缓冲。
    async fn flush_reasoning(&self, room_id: i64, run_id: i64, buffer: &mut String) {
        let detail = buffer.trim().to_string();
        buffer.clear();
        if detail.is_empty() {
            return;
        }
        self.record_activity(
            room_id,
            run_id,
            RunActivityKind::Reasoning,
            "思考",
            Some(&detail),
            RunActivityMeta::default(),
        )
        .await;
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

    async fn push(&mut self, text: &str, created_at: Option<i64>) {
        if text.is_empty() {
            return;
        }
        self.buffered.push_str(text);
        (self.broadcast)(self.room_id, &RoomEvent::MessageDelta {
            room_id: self.room_id,
            message_id: self.message_id,
            text: text.to_string(),
            created_at,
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
