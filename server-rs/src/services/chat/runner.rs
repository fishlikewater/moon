//! 运行入口、队列恢复与主持人/协作编排。

use super::*;
use super::speech::{
    plan_mention_speech, plan_no_mention_speech, plan_thread_speech, NoMentionPlan,
    SpeechBatchRef, SpeechPlan, SpeechTurn, AUTO_TURNS, MAX_TURNS_PER_AGENT,
    MAX_TURNS_PER_PLAN,
};

use crate::domain::agent::AgentStatus;

impl ChatService {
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
        let thread_root_id = parse_thread_root_id(body.get("threadRootId"))?;
        let idempotency_key = parse_idempotency_key(body.get("idempotencyKey"))?;
        // 命中已有键时直接重放：不再校验回复目标与附件，避免重试因中间
        // 状态变化（目标消息被清理等）被误判为新请求。
        if let Some(key) = idempotency_key.as_deref() {
            if let Some(existing) = self
                .messages
                .find_by_idempotency_key(room_id, key)
                .await?
            {
                return replayed_message_result(
                    existing,
                    &content,
                    reply_to_id,
                    thread_root_id,
                );
            }
        }
        let thread_root = match thread_root_id {
            Some(root_id) => match self.messages.get_by_id(root_id).await? {
                Some(message)
                    if message.room_id == room_id
                        && message.thread_root_id.is_none()
                        && message.deleted_at.is_none() =>
                {
                    Some(message)
                }
                Some(message) if message.room_id != room_id => {
                    return Err(AppError::validation("话题根消息不存在"));
                }
                Some(_) => {
                    return Err(AppError::validation(
                        "话题根消息已删除或本身是话题回复",
                    ));
                }
                None => return Err(AppError::validation("话题根消息不存在")),
            },
            None => None,
        };
        let reply_target = if let Some(id) = reply_to_id {
            match self.messages.get_by_id(id).await? {
                Some(message) if message.room_id == room_id => Some(message),
                _ => return Err(AppError::validation("被回复的消息不存在")),
            }
        } else {
            None
        };
        if let Some(target) = reply_target.as_ref() {
            if target.deleted_at.is_some() {
                return Err(AppError::validation("被回复的消息已删除"));
            }
            match thread_root_id {
                Some(root_id) => {
                    if target.id != root_id && target.thread_root_id != Some(root_id) {
                        return Err(AppError::validation(
                            "话题内只能回复根消息或同一话题的消息",
                        ));
                    }
                }
                None => {
                    if target.thread_root_id.is_some() {
                        return Err(AppError::validation(
                            "主线消息不能回复话题内的消息",
                        ));
                    }
                }
            }
        }
        self.attachments
            .validate_for_message(room_id, &attachment_ids)
            .await?;
        // 成员查询前移到插入之前：插入成功后只剩广播与入队，缩小
        // 「消息已落库但运行没排上」的失败窗口，也让幂等重放直接短路。
        let members = self.rooms.list_members(room_id).await?;
        // 直聊只有一个成员：暂停时在落库前拒绝，避免留下无人应答的消息。
        if room.room_type == crate::domain::room::RoomType::Direct {
            if let Some(agent) = members.first() {
                if agent.status == AgentStatus::Paused {
                    return Err(AppError::constraint("智能体已暂停，恢复后再发送消息"));
                }
            }
        }

        let (user_message, created) = self
            .messages
            .append_with_attachments_once(
                AppendMessageInput::final_message(
                    room_id,
                    MessageSenderType::User,
                    None,
                    content.clone(),
                )
                .with_reply_to(reply_to_id)
                .with_thread_root(thread_root_id),
                &attachment_ids,
                idempotency_key.as_deref(),
            )
            .await?;
        if !created {
            // 并发同键时由事务内查重兜底；payload 变化属于客户端误用。
            return replayed_message_result(
                user_message,
                &content,
                reply_to_id,
                thread_root_id,
            );
        }
        self.broadcast(room_id, RoomEvent::MessageFinal {
            room_id,
            message: user_message.clone(),
        });

        let mentions = parse_mention_targets(&content, &members);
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

        // 话题内只按显式 @ 路由；无 @ 只落消息，不触发无 @ 广播或主持人编排，
        // 也不把暂停/额度提示写进主线。
        if let Some(root) = thread_root.as_ref() {
            let mentions = parse_mention_targets(&content, &members);
            if mentions.is_empty() {
                return Ok(HandleUserMessageResult {
                    user_message,
                    idempotent_replay: false,
                });
            }
            let plan = plan_thread_speech(
                mentions,
                instruction,
                user_message.id,
                root.id,
            );
            self.execute_speech_plan(&room, plan, user_message.id, Some(root.id))
                .await?;
            return Ok(HandleUserMessageResult {
                user_message,
                idempotent_replay: false,
            });
        }

        let plan = if !mentions.is_empty() {
            // 暂停成员不接新运行；逐个记录并提示，其余成员照常入队。
            // 同一房间 FIFO 串行，多个目标按提及顺序运行；显式 @ 内置主持人
            // 时也允许其使用讨论/任务协议。
            plan_mention_speech(&room, mentions, instruction.clone(), user_message.id)
        } else if room.room_type == crate::domain::room::RoomType::Direct {
            // 直聊房间只有一个成员：无 @ 消息直接路由给它，一个回复周期即结束。
            let NoMentionPlan::Plan(plan) =
                plan_no_mention_speech(&room, &members, instruction.clone(), user_message.id)
            else {
                return Ok(HandleUserMessageResult {
                    user_message,
                    idempotent_replay: false,
                });
            };
            plan
        } else {
            match room.no_mention_mode {
                RoomNoMentionMode::Mentioned => {
                    // 无 @ 不产生运行；落一条提示，避免用户误以为消息丢失。
                    let NoMentionPlan::Plan(plan) = plan_no_mention_speech(
                        &room,
                        &members,
                        instruction.clone(),
                        user_message.id,
                    ) else {
                        return Ok(HandleUserMessageResult {
                            user_message,
                            idempotent_replay: false,
                        });
                    };
                    self.execute_speech_plan(&room, plan, user_message.id, None)
                        .await?;
                    return Ok(HandleUserMessageResult {
                        user_message,
                        idempotent_replay: false,
                    });
                }
                RoomNoMentionMode::All => {
                    // 无 @ 广播只唤醒普通成员（按 id 升序），不自动触发主持人。
                    let NoMentionPlan::Plan(plan) = plan_no_mention_speech(
                        &room,
                        &members,
                        instruction.clone(),
                        user_message.id,
                    ) else {
                        return Ok(HandleUserMessageResult {
                            user_message,
                            idempotent_replay: false,
                        });
                    };
                    plan
                }
                RoomNoMentionMode::Moderator => {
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

                    match plan_no_mention_speech(
                        &room,
                        &members,
                        instruction.clone(),
                        user_message.id,
                    ) {
                        NoMentionPlan::Plan(plan) => plan,
                        NoMentionPlan::MissingModerator => {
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
                        }
                    }
                }
            }
        };

        self.execute_speech_plan(&room, plan, user_message.id, None)
            .await?;
        Ok(HandleUserMessageResult {
            user_message,
            idempotent_replay: false,
        })
    }

    /// 入队一次运行；运行创建前的异常也留痕，不静默丢弃。
    /// 队列取消返回 `Ok(None)`，属于用户主动撤回，不记失败日志。
    fn enqueue_run(
        self: &Arc<Self>,
        room_id: i64,
        agent: Agent,
        instruction: String,
        options: RunAgentOptions,
    ) {
        let batch = options.speech_batch;
        // 在 spawn 前同步预留 ticket：同一消息处理函数内多次入队、以及
        // 连续的 HTTP 发言都按观察顺序排队，不受 tokio 调度顺序影响。
        let ticket = self.queue.reserve(room_id);
        let service = Arc::clone(self);
        tokio::spawn(async move {
            let result = service
                .run_agent_queued(
                    room_id,
                    &agent,
                    &instruction,
                    None,
                    options,
                    Some(ticket),
                )
                .await;
            let outcome = match &result {
                Ok(Some(run)) if run.silent => SpeechTurnOutcome::Silent,
                Ok(Some(run)) if run.status == RunStatus::Succeeded => SpeechTurnOutcome::Spoke,
                Ok(Some(_)) => SpeechTurnOutcome::Failed,
                Ok(None) => SpeechTurnOutcome::Cancelled,
                Err(_) => SpeechTurnOutcome::Failed,
            };
            if let Err(error) = &result {
                tracing::error!(
                    event = "agent_run_failed",
                    room_id,
                    agent_id = agent.id,
                    error = %error.message,
                    "agent run failed before completion"
                );
            }
            service.record_speech_turn(batch, outcome).await;
        });
    }

    /// 执行发言计划：应用额度、先落提示，再按顺序入队前 5 条；
    /// 前 5 条全部结束后暂停队列并放行余下（等待用户逐条继续）。
    async fn execute_speech_plan(
        self: &Arc<Self>,
        room: &Room,
        mut plan: SpeechPlan,
        trigger_message_id: i64,
        thread_root_id: Option<i64>,
    ) -> AppResult<()> {
        let dropped = plan.apply_quota();
        if dropped > 0 && thread_root_id.is_none() {
            self.post_system_message(
                room.id,
                &format!(
                    "本次发言超过额度（每人最多 {MAX_TURNS_PER_AGENT} 条、共 {MAX_TURNS_PER_PLAN} 条），已省略 {dropped} 条"
                ),
                None,
                None,
                None,
            )
            .await?;
        }
        tracing::debug!(
            event = "speech_plan",
            room_id = room.id,
            trigger = ?plan.trigger,
            turns = plan.turns.len(),
            dropped,
            notices = plan.notices.len(),
            "executing speech plan"
        );
        if thread_root_id.is_none() {
            for notice in &plan.notices {
                self.post_system_message(room.id, notice, None, None, None)
                    .await?;
            }
        } else {
            for notice in &plan.notices {
                tracing::debug!(
                    event = "thread_speech_notice",
                    room_id = room.id,
                    notice = notice.as_str(),
                    "thread speech notice kept out of mainline"
                );
            }
        }
        let total = plan.turns.len();
        if total == 0 {
            return Ok(());
        }
        let auto_turns = total.min(AUTO_TURNS);
        let mut pending = plan.turns.split_off(auto_turns);
        for (index, turn) in plan.turns.iter_mut().enumerate() {
            turn.options.speech_batch = Some(SpeechBatchRef {
                batch_id: trigger_message_id,
                index: index + 1,
                total,
            });
        }
        for (offset, turn) in pending.iter_mut().enumerate() {
            turn.options.speech_batch = Some(SpeechBatchRef {
                batch_id: trigger_message_id,
                index: auto_turns + offset + 1,
                total,
            });
        }
        self.begin_speech_batch(
            trigger_message_id,
            room.id,
            thread_root_id,
            total,
            auto_turns,
            pending,
        );
        for turn in plan.turns {
            self.enqueue_run(room.id, turn.agent, turn.instruction, turn.options);
        }
        Ok(())
    }

    /// 登记一次发言计划的批次统计与待放行任务。
    fn begin_speech_batch(
        &self,
        batch_id: i64,
        room_id: i64,
        thread_root_id: Option<i64>,
        total: usize,
        auto_turns: usize,
        pending: Vec<SpeechTurn>,
    ) {
        self.speech_batches
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .insert(
                batch_id,
                SpeechBatchState {
                    room_id,
                    thread_root_id,
                    total,
                    auto_turns,
                    finished: 0,
                    silent: 0,
                    failed: 0,
                    pending,
                },
            );
    }

    /// 汇报计划内一次运行的结果：前 5 条结束后暂停并入队余下；
    /// 全部静默时落「本轮无人接话」。
    async fn record_speech_turn(
        self: &Arc<Self>,
        batch: Option<SpeechBatchRef>,
        outcome: SpeechTurnOutcome,
    ) {
        let Some(batch) = batch else {
            return;
        };
        let (room_id, thread_root_id, pending, completed) = {
            let mut batches = self
                .speech_batches
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            let Some(state) = batches.get_mut(&batch.batch_id) else {
                // 批次已完成并移除：忽略重复/迟到汇报。
                return;
            };
            state.finished += 1;
            match outcome {
                SpeechTurnOutcome::Silent => state.silent += 1,
                SpeechTurnOutcome::Failed | SpeechTurnOutcome::Cancelled => state.failed += 1,
                SpeechTurnOutcome::Spoke => {}
            }
            let room_id = state.room_id;
            let thread_root_id = state.thread_root_id;
            let pending = if state.finished >= state.auto_turns {
                std::mem::take(&mut state.pending)
            } else {
                Vec::new()
            };
            let completed = if state.finished >= state.total {
                let all_silent = state.silent == state.total && state.failed == 0;
                batches.remove(&batch.batch_id);
                Some(all_silent)
            } else {
                None
            };
            (room_id, thread_root_id, pending, completed)
        };
        if !pending.is_empty() {
            // 前 5 条已全部结束：先暂停队列，再放行余下任务；它们会停在闸门前。
            // 持久化失败属于存储异常，降级为按队列顺序继续执行并告警。
            if let Err(error) = self.queue.set_paused(room_id, true).await {
                tracing::warn!(
                    event = "speech_quota_pause_failed",
                    room_id,
                    error = %error.message,
                    "speech quota pause failed"
                );
            }
            for turn in pending {
                self.enqueue_run(room_id, turn.agent, turn.instruction, turn.options);
            }
        }
        let Some(all_silent) = completed else {
            return;
        };
        if !all_silent {
            return;
        }
        if let Err(error) = self
            .post_run_system_message(
                room_id,
                thread_root_id,
                "本轮无人接话",
                None,
                None,
                None,
            )
            .await
        {
            tracing::warn!(
                event = "speech_silent_notice_failed",
                room_id,
                error = %error.message,
                "speech silent notice failed"
            );
        }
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
        let outcome = info.outcome.clone();
        // 只有用户消息触发的聊天/主持人任务可跨重启恢复；讨论/委派/任务
        // 由各自编排状态机的启动恢复负责。
        if info.kind.is_persistable() && self.queue.store().is_some() {
            let persisted_outcome = outcome.clone();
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
                        let result = self
                            .run_agent(room_id, agent, &instruction, task_id, &options)
                            .await;
                        if let Some(slot) = &persisted_outcome {
                            *slot.lock().unwrap_or_else(|error| error.into_inner()) =
                                Some(queue_outcome(&result));
                        }
                        result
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
                let result = self
                    .run_agent(room_id, agent, &instruction, task_id, &options)
                    .await;
                if let Some(slot) = &outcome {
                    *slot.lock().unwrap_or_else(|error| error.into_inner()) =
                        Some(queue_outcome(&result));
                }
                result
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

    /// 等待任务上移/下移一位，返回最新队列快照。
    pub async fn move_queued_job(
        &self,
        room_id: i64,
        job_id: u64,
        direction: QueueMoveDirection,
    ) -> AppResult<QueueSnapshot> {
        match self.queue.move_job(room_id, job_id, direction).await {
            Ok(()) => Ok(self.queue.snapshot(room_id)),
            Err(QueueCancelError::NotFound) => {
                Err(AppError::not_found(format!("队列任务不存在：{job_id}")))
            }
            Err(QueueCancelError::Running) => {
                Err(AppError::constraint("该任务已开始运行，不能调整顺序"))
            }
            Err(QueueCancelError::NotCancelable) => {
                Err(AppError::validation("只有聊天/主持人任务支持调整顺序"))
            }
        }
    }

    /// 停止全部：取消本房间活动运行并清空等待队列，保留已完成终态。
    pub async fn stop_room_queue(self: &Arc<Self>, room_id: i64) -> AppResult<QueueSnapshot> {
        let active = self.list_active_runs().await?;
        for run in active.iter().filter(|run| run.room_id == room_id) {
            if let Err(error) = self
                .cancel_run(&room_id.to_string(), &run.id.to_string())
                .await
            {
                tracing::warn!(
                    event = "queue_stop_all_cancel_failed",
                    room_id,
                    run_id = run.id,
                    error = %error.message,
                    "queue stop-all cancel failed"
                );
            }
        }
        self.queue.stop_all(room_id).await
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
            // 重启恢复丢失批次定位，但保留终态卡。
            batch: None,
            outcome: Some(Arc::new(Mutex::new(None))),
        };
        let instruction_slot = info.instruction.clone().expect("恢复任务必须有指令槽");
        let outcome = info.outcome.clone();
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
                    let result = self
                        .run_agent(row.room_id, &agent, &instruction, None, &options)
                        .await;
                    if let Some(slot) = &outcome {
                        *slot.lock().unwrap_or_else(|error| error.into_inner()) =
                            Some(queue_outcome(&result));
                    }
                    result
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

    /// 主持人回复落定后的协议动作：提示、讨论、任务或委派。
    pub(super) async fn run_moderator_actions(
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
}
