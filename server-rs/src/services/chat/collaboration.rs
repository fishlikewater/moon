//! 委派批次单步编排。

use super::*;

impl ChatService {
    /// 主持人委派：创建持久化批次并启动第一轮成员运行。
    pub(super) async fn start_collaboration(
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
                round_summary: delegation.summary.clone(),
            })
            .await?;

        let mut assignments = Vec::new();
        for item in delegation.assignments {
            if !members.iter().any(|member| member.id == item.agent_id) {
                self.post_system_message(
                    room.id,
                    &format!("主持人委派已跳过：智能体 #{} 已不在房间中", item.agent_id),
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

        let first = assignments[0].clone();
        if !service
            .store
            .advance_round(batch.id, 1, &delegation.summary, first.id)
            .await?
        {
            self.fail_batch(
                batch.id,
                CollaborationStopReason::InternalError,
                "无法启动首个委派步骤。",
            )
            .await?;
            return Ok(());
        }
        if let Some(created) = service.store.get_by_id(batch.id).await? {
            service.broadcast_batch(&created);
        }
        self.spawn_collaboration_step(room.clone(), batch.id, first);
        Ok(())
    }

    fn spawn_collaboration_step(
        &self,
        room: Room,
        batch_id: i64,
        assignment: CollaborationAssignment,
    ) {
        let chat = self.clone();
        tokio::spawn(async move {
            if let Err(error) = chat
                .run_collaboration_step(room, batch_id, assignment)
                .await
            {
                let _ = chat
                    .fail_batch(
                        batch_id,
                        CollaborationStopReason::InternalError,
                        &error.message,
                    )
                    .await;
            }
        });
    }

    async fn run_collaboration_step(
        &self,
        room: Room,
        batch_id: i64,
        assignment: CollaborationAssignment,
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
        let members = self.rooms.list_members(room.id).await?;
        let Some(member) = members
            .iter()
            .find(|member| member.id == assignment.agent_id)
        else {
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
            return self.settle_collaboration_step(batch_id).await;
        };

        let mut delegated = assignment.instruction.clone();
        if let Some(feedback) = assignment
            .feedback
            .as_deref()
            .map(str::trim)
            .filter(|text| !text.is_empty())
        {
            delegated.push_str("\n\n返工要求：");
            delegated.push_str(feedback);
        }
        let instruction = build_delegated_instruction(
            &ChatAssignment {
                agent_id: assignment.agent_id,
                instruction: delegated,
            },
            &batch.round_summary,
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
                let run_id = run.id;
                let started_at = run.created_at;
                let finished_at = run.finished_at.unwrap_or(now);
                if run.status == RunStatus::Succeeded {
                    UpdateCollaborationAssignmentInput {
                        status: Some(CollaborationAssignmentStatus::Succeeded),
                        run_id: Some(Some(run_id)),
                        message_id: Some(message_id),
                        started_at: Some(Some(started_at)),
                        finished_at: Some(Some(finished_at)),
                        ..UpdateCollaborationAssignmentInput::default()
                    }
                } else {
                    UpdateCollaborationAssignmentInput {
                        status: Some(CollaborationAssignmentStatus::Failed),
                        run_id: Some(Some(run_id)),
                        message_id: Some(message_id),
                        error: Some(Some(run.error.unwrap_or_else(|| "运行失败".to_string()))),
                        started_at: Some(Some(started_at)),
                        finished_at: Some(Some(finished_at)),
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
        service
            .store
            .update_assignment(assignment.id, patch)
            .await?;
        self.settle_collaboration_step(batch_id).await
    }

    /// 用户继续：启动待执行步骤，或本轮结束后启动主持人复核。
    pub async fn continue_collaboration(
        &self,
        raw_room_id: &str,
        raw_batch_id: &str,
    ) -> AppResult<CollaborationBatch> {
        let (room, batch, service) = self
            .collaboration_action_context(raw_room_id, raw_batch_id)
            .await?;
        ensure_waiting_step(&batch)?;

        let Some(pending_id) = batch.pending_assignment_id else {
            let Some(moderator) = self.agents.get_by_id(batch.moderator_agent_id).await? else {
                self.fail_batch(
                    batch.id,
                    CollaborationStopReason::ModeratorFailed,
                    "主持人已不存在，委派批次已终止。",
                )
                .await?;
                return Err(AppError::constraint("主持人已不存在"));
            };
            if !service
                .store
                .claim_review(batch.id, batch.current_round)
                .await?
            {
                return Err(AppError::constraint("委派批次已不处于等待复核状态"));
            }
            if let Some(updated) = service.store.get_by_id(batch.id).await? {
                service.broadcast_batch(&updated);
            }
            self.spawn_round_review(batch.id, moderator);
            return service
                .store
                .get_by_id(batch.id)
                .await?
                .ok_or_else(|| AppError::not_found("委派批次不存在"));
        };

        let Some(assignment) = batch.assignments.iter().find(|assignment| {
            assignment.id == pending_id
                && assignment.round == batch.current_round
                && assignment.status == CollaborationAssignmentStatus::Queued
        }) else {
            return Err(AppError::constraint("待执行步骤不存在或已变化"));
        };
        let members = self.rooms.list_members(room.id).await?;
        if !members
            .iter()
            .any(|member| member.id == assignment.agent_id)
        {
            service.store.skip_step(batch.id, assignment.id).await?;
            self.settle_collaboration_step(batch.id).await?;
            return service
                .store
                .get_by_id(batch.id)
                .await?
                .ok_or_else(|| AppError::not_found("委派批次不存在"));
        }
        if !service
            .store
            .claim_step(batch.id, batch.current_round, assignment.id)
            .await?
        {
            return Err(AppError::constraint("委派步骤已被认领或批次已变化"));
        }
        let updated = service
            .store
            .get_by_id(batch.id)
            .await?
            .ok_or_else(|| AppError::not_found("委派批次不存在"))?;
        service.broadcast_batch(&updated);
        self.spawn_collaboration_step(room, batch.id, assignment.clone());
        Ok(updated)
    }

    /// 用户跳过当前待执行步骤，推进到下一步或复核等待。
    pub async fn skip_collaboration_step(
        &self,
        raw_room_id: &str,
        raw_batch_id: &str,
    ) -> AppResult<CollaborationBatch> {
        let (_room, batch, service) = self
            .collaboration_action_context(raw_room_id, raw_batch_id)
            .await?;
        ensure_waiting_step(&batch)?;
        let Some(pending_id) = batch.pending_assignment_id else {
            return Err(AppError::constraint("当前没有可跳过的步骤"));
        };
        if !service.store.skip_step(batch.id, pending_id).await? {
            return Err(AppError::constraint("待执行步骤已被认领或已变化"));
        }
        self.settle_collaboration_step(batch.id).await?;
        service
            .store
            .get_by_id(batch.id)
            .await?
            .ok_or_else(|| AppError::not_found("委派批次不存在"))
    }

    /// 用户返工当前轮最近一个终态步骤，可附带返工要求。
    pub async fn rework_collaboration_step(
        &self,
        raw_room_id: &str,
        raw_batch_id: &str,
        body: &Value,
    ) -> AppResult<CollaborationBatch> {
        let feedback = parse_rework_feedback(body)?;
        let target_id = parse_rework_assignment_id(body)?;
        let (room, batch, service) = self
            .collaboration_action_context(raw_room_id, raw_batch_id)
            .await?;
        ensure_waiting_step(&batch)?;
        let Some(assignment) = batch
            .assignments
            .iter()
            .filter(|assignment| {
                assignment.round == batch.current_round
                    && matches!(
                        assignment.status,
                        CollaborationAssignmentStatus::Succeeded
                            | CollaborationAssignmentStatus::Failed
                    )
            })
            .max_by_key(|assignment| assignment.id)
            .cloned()
        else {
            return Err(AppError::constraint("当前没有可返工的步骤"));
        };
        if target_id.is_some_and(|id| id != assignment.id) {
            return Err(AppError::constraint("只能返工当前轮最近的步骤"));
        }
        if !service
            .store
            .reset_for_rework(batch.id, assignment.id, feedback)
            .await?
        {
            return Err(AppError::constraint("返工步骤已变化"));
        }
        let updated = service
            .store
            .get_by_id(batch.id)
            .await?
            .ok_or_else(|| AppError::not_found("委派批次不存在"))?;
        let reset = updated
            .assignments
            .iter()
            .find(|item| item.id == assignment.id)
            .cloned()
            .ok_or_else(|| AppError::not_found("返工步骤不存在"))?;
        service.broadcast_batch(&updated);
        self.spawn_collaboration_step(room, batch.id, reset);
        Ok(updated)
    }

    async fn collaboration_action_context(
        &self,
        raw_room_id: &str,
        raw_batch_id: &str,
    ) -> AppResult<(Room, CollaborationBatch, Arc<CollaborationService>)> {
        let room_id = parse_id_label(raw_room_id, "房间")?;
        let batch_id = parse_id_label(raw_batch_id, "委派批次")?;
        let room = self.require_room(room_id).await?;
        let Some(service) = self.collaborations() else {
            return Err(AppError::internal("服务端未配置委派批次服务"));
        };
        let Some(batch) = service.store.get_by_id(batch_id).await? else {
            return Err(AppError::not_found(format!("委派批次不存在：{batch_id}")));
        };
        if batch.room_id != room_id {
            return Err(AppError::not_found(format!("委派批次不存在：{batch_id}")));
        }
        Ok((room, batch, service))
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

    /// 一步结束后只推进等待指针，不自动跑下一步或复核。
    async fn settle_collaboration_step(&self, batch_id: i64) -> AppResult<()> {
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
        let next = batch
            .assignments
            .iter()
            .filter(|assignment| {
                assignment.round == batch.current_round
                    && assignment.status == CollaborationAssignmentStatus::Queued
            })
            .min_by_key(|assignment| assignment.id)
            .map(|assignment| assignment.id);
        if let Some(updated) = service.store.await_step(batch_id, next).await? {
            service.broadcast_batch(&updated);
        }
        Ok(())
    }

    /// 认领并异步启动本轮主持人复核；调用方已同步完成 claim。
    fn spawn_round_review(&self, batch_id: i64, moderator: Agent) {
        let chat = self.clone();
        tokio::spawn(async move {
            if let Err(error) = chat.run_round_review(batch_id, moderator).await {
                let _ = chat
                    .fail_batch(
                        batch_id,
                        CollaborationStopReason::InternalError,
                        &error.message,
                    )
                    .await;
            }
        });
    }

    async fn run_round_review(&self, batch_id: i64, moderator: Agent) -> AppResult<()> {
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
        if batch.review_run_id != Some(0) {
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
            .run_agent_queued_checked(
                room.id,
                &moderator,
                &instruction,
                None,
                options,
                None,
                move || {
                    let store = guard_store.clone();
                    async move {
                        matches!(
                            store.get_by_id(batch_id).await,
                            Ok(Some(current)) if current.status == CollaborationStatus::Running
                        )
                    }
                },
            )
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

        let Some(parsed_review) = parsed
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .take()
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
        _moderator: Agent,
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
        let Some(first) = next_assignments.first().cloned() else {
            self.fail_batch(
                batch_id,
                CollaborationStopReason::InternalError,
                "下一轮没有可执行的成员指派。",
            )
            .await?;
            return Ok(());
        };
        if !service
            .store
            .advance_round(batch_id, next_round, &round_summary, first.id)
            .await?
        {
            self.fail_batch(
                batch_id,
                CollaborationStopReason::InternalError,
                "无法启动下一轮首个步骤。",
            )
            .await?;
            return Ok(());
        }
        if let Some(advanced) = service.store.get_by_id(batch_id).await? {
            service.broadcast_batch(&advanced);
        }
        self.spawn_collaboration_step(room, batch_id, first);
        Ok(())
    }

    async fn finish_batch_stopped(&self, batch: &CollaborationBatch) -> AppResult<()> {
        let Some(service) = self.collaborations() else {
            return Ok(());
        };
        service
            .store
            .skip_pending_assignments(batch.id, "批次已停止")
            .await?;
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
        service
            .store
            .skip_pending_assignments(batch_id, "批次已失败")
            .await?;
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

fn ensure_waiting_step(batch: &CollaborationBatch) -> AppResult<()> {
    if batch.status != CollaborationStatus::Running {
        return Err(AppError::constraint("委派批次已结束"));
    }
    if batch.stop_requested {
        return Err(AppError::constraint("委派批次已请求停止"));
    }
    if !batch.awaiting_step {
        return Err(AppError::constraint("委派批次当前没有等待用户操作"));
    }
    Ok(())
}

fn parse_rework_feedback(body: &Value) -> AppResult<Option<String>> {
    let Some(value) = body.get("note") else {
        return Ok(None);
    };
    if value.is_null() {
        return Ok(None);
    }
    let Some(text) = value.as_str() else {
        return Err(AppError::validation("note 必须是字符串"));
    };
    let trimmed = text.trim();
    if trimmed.chars().count() > 500 {
        return Err(AppError::validation("返工要求不能超过 500 字符"));
    }
    Ok(if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    })
}

fn parse_rework_assignment_id(body: &Value) -> AppResult<Option<i64>> {
    let Some(value) = body.get("assignmentId") else {
        return Ok(None);
    };
    if value.is_null() {
        return Ok(None);
    }
    let Some(id) = value.as_i64() else {
        return Err(AppError::validation("assignmentId 必须是整数"));
    };
    if id <= 0 {
        return Err(AppError::validation("assignmentId 必须为正整数"));
    }
    Ok(Some(id))
}
