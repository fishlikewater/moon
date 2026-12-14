//! 房间历史加载、未读摘要、提示词构建与上下文预览。

use super::envelope::build_context_envelope;
use super::*;

impl ChatService {
    /// 运行前加载房间历史：复用会话只取未读增量，首次复用取最近历史。
    pub(super) async fn load_history(
        &self,
        room_id: i64,
        agent: &Agent,
        session: Option<&SessionHistoryState>,
        skip_room_context: bool,
        thread_root_id: Option<i64>,
    ) -> AppResult<LoadedHistory> {
        if skip_room_context {
            return Ok(LoadedHistory::default());
        }

        let Some(session) = session else {
            // 未开启复用：保持原有「每次独立会话、带最近历史」行为。
            let recent = match thread_root_id {
                Some(root_id) => self.messages.list_thread(root_id).await?,
                None => self.messages.list_by_room(room_id).await?,
            };
            return Ok(LoadedHistory {
                recent: context_messages(&recent),
                ..LoadedHistory::default()
            });
        };

        let snapshot_max = self.messages.max_id(room_id).await?;
        let mut messages = if session.has_harness_session {
            match thread_root_id {
                Some(root_id) => {
                    self.messages
                        .list_thread_after_id(
                            root_id,
                            session.last_context_message_id,
                            snapshot_max,
                        )
                        .await?
                }
                None => {
                    self.messages
                        .list_after_id(
                            room_id,
                            session.last_context_message_id,
                            snapshot_max,
                        )
                        .await?
                }
            }
        } else {
            // 新建会话（或切换 harness 后的新会话）：注入最近历史作为 bootstrap。
            match thread_root_id {
                Some(root_id) => self.messages.list_thread(root_id).await?,
                None => self.messages.list_by_room(room_id).await?,
            }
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

    /// 构建运行提示词：交接摘要 + 更早未读摘要 + 技能索引 + 房间最近对话 + 当前指令。
    pub(super) async fn build_prompt(
        &self,
        room: &Room,
        agent: &Agent,
        history: &[Message],
        older_unread: &[Message],
        instruction: &str,
        skill_index: &str,
        options: &RunAgentOptions,
        handover: Option<&str>,
    ) -> AppResult<String> {
        let members = self.rooms.list_members(room.id).await?;
        // 信封每轮重新生成：成员/房间变化只影响下一轮，不进入 system prompt。
        let envelope =
            build_context_envelope(room, agent, &members, history, !options.skip_room_context);
        let envelope_chars = envelope.chars().count();
        // 执行器运行追加 Moon 控制面说明；主持人编排与普通聊天不注入。
        let moon_control = (options.executor_task_id.is_some() && !options.moderator_chat)
            .then(|| self.build_moon_control_section());
        let moon_chars = moon_control.as_ref().map_or(0, |value| value.chars().count());
        // 摘要作为固定段紧跟信封；skip_room_context 与主持人路径不注入。
        let handover = if options.skip_room_context || options.moderator_chat {
            None
        } else {
            handover
        };
        let handover_chars = handover.map_or(0, |value| value.chars().count());

        // 更早未读摘要先于最近窗口构建；摘要最多占用可用预算的一半，
        // 预算同时扣除技能索引、信封与当前指令，避免低预算下摘要本身超限。
        let settings = self.settings.get().await?.settings;
        let instruction_chars = instruction.chars().count();
        let skill_index_chars = skill_index.chars().count();
        let available_budget =
            usize::try_from(settings.context_budget_chars).unwrap_or(0);
        let digest_budget = DIGEST_MAX_CHARS.min(
            available_budget
                .saturating_sub(
                    instruction_chars
                        + skill_index_chars
                        + envelope_chars
                        + handover_chars
                        + moon_chars,
                )
                / 2,
        );
        let preamble = if options.skip_room_context {
            None
        } else {
            self.build_unread_preamble(room, older_unread, digest_budget)
                .await?
        };
        let preamble_chars = preamble.as_ref().map_or(0, |value| value.chars().count());

        // 主持人普通聊天走专用协议提示词；编排循环的提示词由引擎自建。
        if options.moderator_chat && agent.builtin_role == Some(BuiltinAgentRole::Moderator) {
            let mut compaction = CompactionOptions::new(
                settings.context_compression_enabled,
                settings.context_budget_chars,
            );
            compaction.budget_chars = compaction.budget_chars.saturating_sub(
                instruction_chars + preamble_chars + skill_index_chars + envelope_chars,
            );
            let prompt = build_moderator_chat_instruction(
                room,
                agent,
                &members,
                history,
                preamble.as_deref(),
                instruction,
                &compaction,
                skill_index,
            );
            return Ok(format!("{envelope}\n\n{prompt}"));
        }

        // instruction 已自带完整上下文（讨论、轮次评审等），不再包房间历史；
        // 技能索引仍前置到指令前，信封紧随其后，当前指令保持在最后。
        if options.skip_room_context {
            return Ok(compose_skip_prompt(
                instruction,
                skill_index,
                &envelope,
                moon_control.as_deref(),
            ));
        }

        let mut compaction = CompactionOptions::new(
            settings.context_compression_enabled,
            settings.context_budget_chars,
        );
        compaction.budget_chars = compaction.budget_chars.saturating_sub(
            instruction_chars + preamble_chars + skill_index_chars + envelope_chars + handover_chars,
        );
        let context = self
            .build_history_transcript(room, history, &compaction)
            .await?;

        let mut lines = vec![envelope, String::new()];
        if let Some(handover) = handover {
            lines.push(handover.to_string());
            lines.push(String::new());
        }
        if let Some(preamble) = &preamble {
            lines.push(preamble.clone());
            lines.push(String::new());
        }
        if !skill_index.is_empty() {
            lines.push(skill_index.to_string());
            lines.push(String::new());
        }
        lines.push(format!(
            "{}（按时间顺序，最多 {CONTEXT_MAX_MESSAGES} 条）：",
            if options.thread_root_id.is_some() {
                "话题最近对话（根消息与话题内消息）"
            } else {
                "房间最近对话"
            }
        ));
        if context.compressed > 0 || context.omitted > 0 {
            lines.push(format!(
                "（已压缩 {} 条早期消息，省略 {} 条）",
                context.compressed, context.omitted
            ));
        }
        lines.push(context.transcript);
        if let Some(control) = &moon_control {
            lines.push(String::new());
            lines.push(control.clone());
        }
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

    /// 执行器运行的控制面说明；路径来自运行环境，不写死安装位置。
    fn build_moon_control_section(&self) -> String {
        let cli = &self.cli_path;
        format!(
            "【Moon 运行控制】\n你是任务执行器成员；本次运行已注入 MOON_RUN_ID、MOON_ROOM_ID、MOON_TASK_ID、MOON_CLI、MOON_DATA_DIR、MOON_API_BASE。\n用以下命令汇报结构化状态（优先使用环境变量里的 \"$MOON_CLI\"，路径也可以直接用 \"{cli}\"）：\n- 关键进展：\"$MOON_CLI\" report progress --summary \"...\"\n- 等待外部输入：\"$MOON_CLI\" report waiting --summary \"...\"\n- 可交付验收：\"$MOON_CLI\" report ready --summary \"...\"\n- 受阻：\"$MOON_CLI\" report blocked --summary \"...\"\n- 失败：\"$MOON_CLI\" report failed --summary \"...\"\n- 放弃：\"$MOON_CLI\" report dropped --summary \"...\"\n- 需要人决定时一次只问一个问题：\"$MOON_CLI\" ask \"问题\" --option A --option B（默认等待 300 秒）\n完成前必须至少执行一次 report ready，或 report blocked/failed；不要伪造结果。"
        )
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
        let members = self.rooms.list_members(room_id).await?;
        if !members.iter().any(|member| member.id == agent_id) {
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
        let active_session = if session_reused {
            match &self.session_service {
                Some(service) => service.active_session(room_id, agent.id).await?,
                None => None,
            }
        } else {
            None
        };
        // harness 已变化时预览模拟切换后的新会话：来源取当前 active 会话。
        let handover_from = active_session.as_ref().and_then(|session| {
            if session.harness != agent.harness {
                Some(session.harness)
            } else if session.harness_session_id.is_none() {
                session.handover_from_harness
            } else {
                None
            }
        });
        let session_state = if session_reused {
            let active = active_session.filter(|session| session.harness == agent.harness);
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
            .load_history(room_id, &agent, session_state.as_ref(), false, None)
            .await?;
        let envelope = build_context_envelope(&room, &agent, &members, &loaded.recent, true);
        let envelope_chars = envelope.chars().count();
        let instruction_chars = instruction.chars().count();
        let available_budget =
            usize::try_from(settings.context_budget_chars).unwrap_or(0);
        let skill_index = crate::services::skills::room_skill_index(
            &self.rooms,
            room_id,
            agent.skills.as_deref(),
        )
        .await;
        let skill_index_chars = skill_index.chars().count();
        let handover = match handover_from {
            Some(from) => match self
                .build_handover_summary(&room, &agent, None, from)
                .await
            {
                Ok(summary) => Some(summary),
                Err(_) => None,
            },
            None => None,
        };
        let handover_chars = handover.as_ref().map_or(0, |value| value.chars().count());
        let digest_budget = DIGEST_MAX_CHARS.min(
            available_budget
                .saturating_sub(
                    instruction_chars + skill_index_chars + envelope_chars + handover_chars,
                )
                / 2,
        );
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
        compaction.budget_chars = compaction.budget_chars.saturating_sub(
            instruction_chars + preamble_chars + skill_index_chars + envelope_chars + handover_chars,
        );
        let context = self
            .build_history_transcript(&room, &loaded.recent, &compaction)
            .await?;
        let compressed = context.compressed + loaded.older_unread.len();
        let included = context.included + loaded.older_unread.len();
        let mut effective_chars = if loaded.recent.is_empty() {
            0
        } else {
            context.effective_chars + preamble_chars
        };
        // 技能索引、信封与交接摘要作为提示词固定段存在，即使无历史也占用预算。
        effective_chars += skill_index_chars + envelope_chars + handover_chars;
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

/// `skip_room_context` 路径的固定顺序：技能索引 → 信封 → 当前指令。
fn compose_skip_prompt(
    instruction: &str,
    skill_index: &str,
    envelope: &str,
    moon_control: Option<&str>,
) -> String {
    let mut sections = Vec::new();
    if !skill_index.is_empty() {
        sections.push(skill_index);
    }
    sections.push(envelope);
    if let Some(control) = moon_control {
        sections.push(control);
    }
    sections.push(instruction);
    sections.join("\n\n")
}

#[cfg(test)]
mod tests {
    use super::compose_skip_prompt;

    #[test]
    fn compose_skip_prompt_puts_envelope_after_skill_and_before_instruction() {
        let prompt = compose_skip_prompt("继续", "可用技能：\n- alpha: A (/x)", "【房间上下文】", None);

        assert_eq!(
            prompt,
            "可用技能：\n- alpha: A (/x)\n\n【房间上下文】\n\n继续"
        );
    }

    #[test]
    fn compose_skip_prompt_starts_with_envelope_when_no_skill_index() {
        assert_eq!(
            compose_skip_prompt("继续", "", "【房间上下文】", None),
            "【房间上下文】\n\n继续"
        );
    }

    #[test]
    fn compose_skip_prompt_inserts_moon_control_before_instruction() {
        let prompt = compose_skip_prompt(
            "继续",
            "",
            "【房间上下文】",
            Some("【Moon 运行控制】\nreport ready"),
        );
        assert_eq!(
            prompt,
            "【房间上下文】\n\n【Moon 运行控制】\nreport ready\n\n继续"
        );
    }
}
