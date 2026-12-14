//! 来源 CRUD、GitHub 轮询与候选决策。
//!
//! 轮询结果按确定性规则分流：忽略 / 生成候选 / 自动建任务。自动建任务与
//! 候选接受都走 `TaskService` 与编排引擎，状态机和广播口径与手工启动一致。

use std::sync::{Arc, RwLock};

use serde::Serialize;
use serde_json::{json, Map, Value};

use crate::domain::now_ms;
use crate::domain::source::{
    CandidateStatus, IntakeCandidate, Source, SourceMode, TriggerDisposition,
};
use crate::domain::task::Task;
use crate::error::{AppError, AppResult};
use crate::services::github_source::{
    actor_allowed, policy_version, rules_match, GithubClient, GithubComment, GithubIssue,
    GithubSourceConfig, ReqwestGithubClient, DEFAULT_POLL_SECS,
};
use crate::services::orchestrator::OrchestratorEngine;
use crate::services::parse_id;
use crate::services::task_executor::TaskExecutorService;
use crate::services::tasks::{SourceTaskInput, TaskService};
use crate::services::require_body;
use crate::store::sources::CreateTriggerInput;
use crate::store::{RoomStore, SourceStore, TaskStore};

/// 名称最大字符数，与 webhook 保持一致。
const SOURCE_NAME_MAX_CHARS: usize = 100;
/// 候选列表最多返回条数。
const CANDIDATE_LIST_LIMIT: i64 = 100;
/// 候选摘要正文截断长度。
const SUMMARY_CHARS: usize = 200;

#[derive(Debug, Default, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SourcePollReport {
    /// 本轮处理的新 issue 数（不含 PR 与机器人）。
    pub issues: usize,
    /// 本轮拉取到的评论数。
    pub comments: usize,
    pub candidates: usize,
    pub tasks: usize,
    /// 评论回流到执行器的次数。
    pub delivered: usize,
    pub ignored: usize,
    pub rate_limited: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CandidateDecision {
    pub candidate: IntakeCandidate,
    pub task: Option<Task>,
}

pub struct SourceService {
    store: SourceStore,
    rooms: RoomStore,
    tasks: TaskStore,
    task_service: Arc<TaskService>,
    executor: Arc<TaskExecutorService>,
    orchestrator: Arc<OrchestratorEngine>,
    github: RwLock<Arc<dyn GithubClient>>,
}

impl SourceService {
    pub fn new(
        store: SourceStore,
        rooms: RoomStore,
        tasks: TaskStore,
        task_service: Arc<TaskService>,
        executor: Arc<TaskExecutorService>,
        orchestrator: Arc<OrchestratorEngine>,
    ) -> Self {
        Self {
            store,
            rooms,
            tasks,
            task_service,
            executor,
            orchestrator,
            github: RwLock::new(Arc::new(ReqwestGithubClient::new())),
        }
    }

    /// 测试或自定义传输替换网络层；生产使用默认 reqwest 实现。
    pub fn set_github_client(&self, client: Arc<dyn GithubClient>) {
        let mut current = self
            .github
            .write()
            .unwrap_or_else(|error| error.into_inner());
        *current = client;
    }

    fn github(&self) -> Arc<dyn GithubClient> {
        self.github
            .read()
            .unwrap_or_else(|error| error.into_inner())
            .clone()
    }

    pub async fn list(&self, raw_room_id: &str) -> AppResult<Vec<Source>> {
        let room_id = parse_id(raw_room_id)?;
        self.require_room(room_id).await?;
        self.store.list_by_room(room_id).await
    }

    pub async fn create(&self, raw_room_id: &str, body: Value) -> AppResult<Source> {
        let room_id = parse_id(raw_room_id)?;
        self.require_room(room_id).await?;
        let body = require_body(body)?;
        let name = parse_name(&body)?;
        let kind = body
            .get("kind")
            .and_then(Value::as_str)
            .unwrap_or("github");
        if kind != "github" {
            return Err(AppError::validation("kind 目前只支持 github"));
        }
        let mode = parse_mode(&body)?;
        let rules_text = parse_rules_text(&body)?;
        let config_value = json!({
            "repo": body.get("repo").cloned().unwrap_or(Value::Null),
            "token": body.get("token").cloned().unwrap_or(Value::Null),
            "pollSecs": body.get("pollSecs").cloned().unwrap_or(Value::Null),
            "allowlist": body.get("allowlist").cloned().unwrap_or(Value::Null),
        });
        let config = GithubSourceConfig::from_value(&config_value, true)?;
        self.store
            .create(
                room_id,
                "github",
                &name,
                &config.to_value(),
                mode,
                &rules_text,
            )
            .await
    }

    pub async fn update(&self, raw_id: &str, body: Value) -> AppResult<Source> {
        let id = parse_id(raw_id)?;
        let Some(source) = self.store.get_by_id(id).await? else {
            return Err(AppError::not_found(format!("来源不存在：{id}")));
        };
        let body = require_body(body)?;
        let name = if body.contains_key("name") {
            Some(parse_name(&body)?)
        } else {
            None
        };
        let mode = if body.contains_key("mode") {
            Some(parse_mode(&body)?)
        } else {
            None
        };
        let rules_text = if body.contains_key("rulesText") {
            Some(parse_rules_text(&body)?)
        } else {
            None
        };

        let config_changed = ["repo", "token", "pollSecs", "allowlist"]
            .iter()
            .any(|key| body.contains_key(*key));
        let config = if config_changed {
            let current = GithubSourceConfig::from_value(&source.config, false)?;
            let mut repo = current.repo;
            let mut token = current.token;
            let mut poll_secs = current.poll_secs;
            let mut allowlist = current.allowlist;
            if let Some(value) = body.get("repo").and_then(Value::as_str) {
                repo = value.trim().to_string();
            }
            if let Some(value) = body.get("token").and_then(Value::as_str) {
                let trimmed = value.trim();
                if !trimmed.is_empty() {
                    token = trimmed.to_string();
                }
            }
            if let Some(value) = body.get("pollSecs") {
                if !value.is_null() {
                    poll_secs = value
                        .as_u64()
                        .filter(|secs| *secs >= crate::services::github_source::MIN_POLL_SECS)
                        .ok_or_else(|| {
                            AppError::validation(format!(
                                "pollSecs 必须是不小于 {} 的整数",
                                crate::services::github_source::MIN_POLL_SECS
                            ))
                        })?;
                }
            }
            if let Some(value) = body.get("allowlist") {
                if !value.is_null() {
                    let items = value
                        .as_array()
                        .ok_or_else(|| AppError::validation("allowlist 必须是字符串数组"))?;
                    let mut parsed = Vec::new();
                    for item in items {
                        let text = item
                            .as_str()
                            .map(str::trim)
                            .ok_or_else(|| AppError::validation("allowlist 必须是字符串数组"))?;
                        if !text.is_empty() && !parsed.iter().any(|existing| existing == text) {
                            parsed.push(text.to_string());
                        }
                    }
                    allowlist = parsed;
                }
            }
            let merged = GithubSourceConfig {
                repo,
                token,
                poll_secs,
                allowlist,
            };
            GithubSourceConfig::from_value(&merged.to_value(), true)?
        } else {
            let current = GithubSourceConfig::from_value(&source.config, false)?;
            if current.token.is_empty() {
                return Err(AppError::validation("token 必须是非空字符串"));
            }
            current
        };

        let updated = self
            .store
            .update(
                id,
                name.as_deref(),
                Some(&config.to_value()),
                mode,
                rules_text.as_deref(),
            )
            .await?
            .ok_or_else(|| AppError::not_found(format!("来源不存在：{id}")))?;
        Ok(updated)
    }

    pub async fn remove(&self, raw_id: &str) -> AppResult<()> {
        let id = parse_id(raw_id)?;
        if self.store.remove(id).await? {
            Ok(())
        } else {
            Err(AppError::not_found(format!("来源不存在：{id}")))
        }
    }

    /// 立即检查：不受轮询间隔限制，返回最新来源与本轮统计。
    pub async fn poll(&self, raw_id: &str) -> AppResult<(Source, SourcePollReport)> {
        let id = parse_id(raw_id)?;
        let Some(source) = self.store.get_by_id(id).await? else {
            return Err(AppError::not_found(format!("来源不存在：{id}")));
        };
        if source.kind != "github" {
            return Err(AppError::validation("目前只支持 GitHub 来源"));
        }
        let config = GithubSourceConfig::from_value(&source.config, false)?;
        if config.token.is_empty() {
            return Err(AppError::validation("来源缺少 token，无法轮询"));
        }
        let report = self.poll_source(&source, &config).await?;
        let refreshed = self
            .store
            .get_by_id(id)
            .await?
            .ok_or_else(|| AppError::not_found(format!("来源不存在：{id}")))?;
        Ok((refreshed, report))
    }

    pub async fn list_candidates(&self, raw_id: &str) -> AppResult<Vec<IntakeCandidate>> {
        let id = parse_id(raw_id)?;
        if self.store.get_by_id(id).await?.is_none() {
            return Err(AppError::not_found(format!("来源不存在：{id}")));
        }
        self.store.list_candidates_by_source(id, CANDIDATE_LIST_LIMIT).await
    }

    /// 接受候选：先确认房间可编排，再建任务并启动；失败不留下半成品任务。
    pub async fn accept_candidate(&self, raw_id: &str) -> AppResult<CandidateDecision> {
        let id = parse_id(raw_id)?;
        let Some(candidate) = self.store.get_candidate(id).await? else {
            return Err(AppError::not_found(format!("候选不存在：{id}")));
        };
        if candidate.status != CandidateStatus::Pending {
            return Err(AppError::constraint("候选已处理"));
        }
        let Some(source) = self.store.get_by_id(candidate.source_id).await? else {
            return Err(AppError::not_found(format!(
                "候选关联来源不存在：{}",
                candidate.source_id
            )));
        };
        let trigger = self
            .store
            .get_trigger(candidate.trigger_id)
            .await?
            .ok_or_else(|| {
                AppError::not_found(format!("候选关联触发不存在：{}", candidate.trigger_id))
            })?;
        self.require_orchestratable(candidate.room_id).await?;

        let config = GithubSourceConfig::from_value(&source.config, false)?;
        let policy = policy_version(source.mode, &config, &source.rules_text);
        let task = self
            .task_service
            .create_from_source(
                candidate.room_id,
                SourceTaskInput {
                    title: candidate.title.clone(),
                    description: candidate.summary.clone(),
                    source_kind: source.kind.clone(),
                    source_ref: trigger.external_id.clone(),
                    source_actor: trigger.actor.clone(),
                    policy_version: policy,
                    rules: source.rules_text.clone(),
                },
            )
            .await?;
        if !self
            .store
            .decide_candidate(id, CandidateStatus::Accepted, Some(task.id))
            .await?
        {
            if let Err(error) = self
                .task_service
                .transition(&task.id.to_string(), json!({ "status": "cancelled" }))
                .await
            {
                tracing::warn!(task_id = task.id, %error, "回滚候选任务失败");
            }
            return Err(AppError::constraint("候选已被其他操作处理"));
        }
        if let Err(error) = self
            .store
            .set_trigger_disposition(trigger.id, TriggerDisposition::Accepted)
            .await
        {
            tracing::warn!(trigger_id = trigger.id, %error, "更新触发去向失败");
        }
        let task = self
            .task_service
            .activate(&task.id.to_string())
            .await?
            .0;
        if !self.orchestrator.is_running(task.id) {
            self.orchestrator.start(task.id);
        }
        let candidate = self
            .store
            .get_candidate(id)
            .await?
            .ok_or_else(|| AppError::not_found(format!("候选不存在：{id}")))?;
        Ok(CandidateDecision {
            candidate,
            task: Some(task),
        })
    }

    pub async fn ignore_candidate(&self, raw_id: &str) -> AppResult<CandidateDecision> {
        let id = parse_id(raw_id)?;
        let Some(candidate) = self.store.get_candidate(id).await? else {
            return Err(AppError::not_found(format!("候选不存在：{id}")));
        };
        if candidate.status != CandidateStatus::Pending {
            return Err(AppError::constraint("候选已处理"));
        }
        if !self
            .store
            .decide_candidate(id, CandidateStatus::Ignored, None)
            .await?
        {
            return Err(AppError::constraint("候选已被其他操作处理"));
        }
        if let Err(error) = self
            .store
            .set_trigger_disposition(candidate.trigger_id, TriggerDisposition::Ignored)
            .await
        {
            tracing::warn!(trigger_id = candidate.trigger_id, %error, "更新触发去向失败");
        }
        let candidate = self
            .store
            .get_candidate(id)
            .await?
            .ok_or_else(|| AppError::not_found(format!("候选不存在：{id}")))?;
        Ok(CandidateDecision {
            candidate,
            task: None,
        })
    }

    /// 后台轮询：按每个来源的 `pollSecs` 判断是否到期；单源失败只告警。
    pub async fn poll_due(&self, now: i64) -> AppResult<usize> {
        let sources = self.store.list_pollable().await?;
        let mut polled = 0_usize;
        for source in sources {
            let config = match GithubSourceConfig::from_value(&source.config, false) {
                Ok(config) if !config.token.is_empty() => config,
                Ok(_) => {
                    tracing::warn!(source_id = source.id, "来源缺少 token，跳过轮询");
                    continue;
                }
                Err(error) => {
                    tracing::warn!(source_id = source.id, error = %error.message, "来源配置非法，跳过轮询");
                    continue;
                }
            };
            let last_polled = source
                .state
                .get("lastPolledAt")
                .and_then(Value::as_i64)
                .unwrap_or(0);
            let interval = (config.poll_secs as i64).saturating_mul(1000);
            if now.saturating_sub(last_polled) < interval {
                continue;
            }
            if let Err(error) = self.poll_source(&source, &config).await {
                tracing::warn!(source_id = source.id, error = %error.message, "来源轮询失败");
            }
            polled += 1;
        }
        Ok(polled)
    }

    async fn poll_source(
        &self,
        source: &Source,
        config: &GithubSourceConfig,
    ) -> AppResult<SourcePollReport> {
        let mut report = SourcePollReport::default();
        let github = self.github();
        let mut state = source.state.as_object().cloned().unwrap_or_default();
        let last_issue = state.get("lastIssueCreatedAt").and_then(Value::as_i64);
        let last_comment = state.get("lastCommentCreatedAt").and_then(Value::as_i64);
        let orchestration_ready = self.orchestration_ready(source.room_id).await?;

        let issues = match github.list_issues(config, last_issue).await {
            Ok(items) => items,
            Err(error) => {
                record_poll_failure(&self.store, source.id, &mut state, &error).await;
                if error.rate_limited {
                    report.rate_limited = true;
                }
                report.error = Some(error.message);
                return Ok(report);
            }
        };
        let mut max_issue_created = last_issue;
        for issue in &issues {
            if issue.is_pull_request {
                continue;
            }
            report.issues += 1;
            max_issue_created = Some(max_issue_created.unwrap_or(0).max(issue.created_at));
            self.handle_issue(source, config, issue, orchestration_ready, &mut report)
                .await?;
        }

        let comments = match github.list_comments(config, last_comment).await {
            Ok(items) => items,
            Err(error) => {
                // issue 已处理：先推进 issue 游标，评论留待下轮。
                state.insert(
                    "lastIssueCreatedAt".to_string(),
                    max_issue_created.map(Value::from).unwrap_or(Value::Null),
                );
                record_poll_failure(&self.store, source.id, &mut state, &error).await;
                if error.rate_limited {
                    report.rate_limited = true;
                }
                report.error = Some(error.message);
                return Ok(report);
            }
        };
        let mut max_comment_created = last_comment;
        for comment in &comments {
            report.comments += 1;
            max_comment_created = Some(max_comment_created.unwrap_or(0).max(comment.created_at));
            self.handle_comment(source, config, comment, &mut report).await?;
        }

        state.insert(
            "lastIssueCreatedAt".to_string(),
            max_issue_created.map(Value::from).unwrap_or(Value::Null),
        );
        state.insert(
            "lastCommentCreatedAt".to_string(),
            max_comment_created.map(Value::from).unwrap_or(Value::Null),
        );
        state.insert("lastPolledAt".to_string(), Value::from(now_ms()));
        state.remove("lastError");
        self.store
            .save_state(source.id, &Value::Object(state))
            .await?;
        Ok(report)
    }

    async fn handle_issue(
        &self,
        source: &Source,
        config: &GithubSourceConfig,
        issue: &GithubIssue,
        orchestration_ready: bool,
        report: &mut SourcePollReport,
    ) -> AppResult<()> {
        let title = format!("[#{}] {}", issue.number, issue.title);
        let summary = comment_summary(&issue.actor, &issue.body, &issue.url);
        let disposition = gate(
            source,
            config,
            &issue.actor,
            &issue.title,
            &issue.body,
            orchestration_ready,
        );
        let (trigger, inserted) = self
            .store
            .insert_trigger(CreateTriggerInput {
                source_id: source.id,
                external_id: format!("issue:{}", issue.number),
                kind: "issue".to_string(),
                actor: issue.actor.clone(),
                title: issue.title.clone(),
                body: issue.body.clone(),
                url: issue.url.clone(),
                payload: issue.raw.clone(),
                disposition,
            })
            .await?;
        if !inserted {
            return Ok(());
        }
        match disposition {
            TriggerDisposition::Ignored => report.ignored += 1,
            TriggerDisposition::Candidate => {
                self.store
                    .create_candidate(
                        source.id,
                        trigger.id,
                        source.room_id,
                        &title,
                        &if source.mode == SourceMode::Auto && !orchestration_ready {
                            format!("{summary}（房间无主持人，已转为候选）")
                        } else {
                            summary
                        },
                    )
                    .await?;
                report.candidates += 1;
            }
            TriggerDisposition::Accepted => {
                let policy = policy_version(source.mode, config, &source.rules_text);
                let description = format!(
                    "来源：GitHub {}\n链接：{}\n作者：@{}\n正文：\n{}",
                    config.repo,
                    issue.url,
                    issue.actor,
                    issue.body.trim()
                );
                let task = self
                    .task_service
                    .create_from_source(
                        source.room_id,
                        SourceTaskInput {
                            title: title.clone(),
                            description,
                            source_kind: source.kind.clone(),
                            source_ref: trigger.external_id.clone(),
                            source_actor: issue.actor.clone(),
                            policy_version: policy,
                            rules: source.rules_text.clone(),
                        },
                    )
                    .await?;
                let task = self
                    .task_service
                    .activate(&task.id.to_string())
                    .await?
                    .0;
                if !self.orchestrator.is_running(task.id) {
                    self.orchestrator.start(task.id);
                }
                report.tasks += 1;
            }
        }
        Ok(())
    }

    async fn handle_comment(
        &self,
        source: &Source,
        config: &GithubSourceConfig,
        comment: &GithubComment,
        report: &mut SourcePollReport,
    ) -> AppResult<()> {
        let issue_ref = format!("issue:{}", comment.issue_number);
        let open_task = self
            .tasks
            .find_open_by_source(source.room_id, "github", &issue_ref)
            .await?;
        let gate_pass = source.mode != SourceMode::Off
            && actor_allowed(&config.allowlist, &comment.actor)
            && rules_match(&source.rules_text, "", &comment.body);
        let disposition = if !gate_pass {
            TriggerDisposition::Ignored
        } else if open_task.is_some() {
            // 已有未终止任务：评论直接回流执行器（观察/自动模式一致）。
            TriggerDisposition::Accepted
        } else if source.mode == SourceMode::Observe {
            TriggerDisposition::Candidate
        } else {
            // 自动模式不为孤立评论建任务，避免无锚点的执行。
            TriggerDisposition::Ignored
        };
        let (trigger, inserted) = self
            .store
            .insert_trigger(CreateTriggerInput {
                source_id: source.id,
                external_id: format!("comment:{}", comment.id),
                kind: "comment".to_string(),
                actor: comment.actor.clone(),
                title: format!("#{} 的评论", comment.issue_number),
                body: comment.body.clone(),
                url: comment.url.clone(),
                payload: comment.raw.clone(),
                disposition,
            })
            .await?;
        if !inserted {
            return Ok(());
        }
        match disposition {
            TriggerDisposition::Ignored => report.ignored += 1,
            TriggerDisposition::Candidate => {
                let title = format!("#{} 的评论", comment.issue_number);
                let summary = comment_summary(&comment.actor, &comment.body, &comment.url);
                self.store
                    .create_candidate(
                        source.id,
                        trigger.id,
                        source.room_id,
                        &title,
                        &summary,
                    )
                    .await?;
                report.candidates += 1;
            }
            TriggerDisposition::Accepted => {
                let Some(task) = open_task else {
                    report.ignored += 1;
                    return Ok(());
                };
                let Some(room) = self.rooms.get_by_id(source.room_id).await? else {
                    return Err(AppError::not_found(format!(
                        "房间不存在：{}",
                        source.room_id
                    )));
                };
                let label = format!("GitHub {}", config.repo);
                let delivered = self
                    .executor
                    .deliver_source_comment(
                        &room,
                        &task,
                        &label,
                        &comment.actor,
                        &comment.body,
                        &comment.url,
                    )
                    .await?;
                if delivered {
                    report.delivered += 1;
                } else {
                    report.ignored += 1;
                }
            }
        }
        Ok(())
    }

    async fn require_room(&self, room_id: i64) -> AppResult<()> {
        if self.rooms.get_by_id(room_id).await?.is_none() {
            return Err(AppError::not_found(format!("房间不存在：{room_id}")));
        }
        Ok(())
    }

    async fn orchestration_ready(&self, room_id: i64) -> AppResult<bool> {
        let Some(room) = self.rooms.get_by_id(room_id).await? else {
            return Err(AppError::not_found(format!("房间不存在：{room_id}")));
        };
        Ok(room
            .moderator_agent_id
            .map(|id| room.member_ids.contains(&id))
            .unwrap_or(false))
    }

    async fn require_orchestratable(&self, room_id: i64) -> AppResult<()> {
        if self.rooms.get_by_id(room_id).await?.is_none() {
            return Err(AppError::not_found(format!("房间不存在：{room_id}")));
        }
        if !self.orchestration_ready(room_id).await? {
            return Err(AppError::constraint("房间未设置主持人，无法启动编排"));
        }
        Ok(())
    }
}

/// 确定性分流：关闭 / 白名单 / 关键词决定是否打扰；自动模式在房间不可编排时降级候选。
fn gate(
    source: &Source,
    config: &GithubSourceConfig,
    actor: &str,
    title: &str,
    body: &str,
    orchestration_ready: bool,
) -> TriggerDisposition {
    if source.mode == SourceMode::Off
        || !actor_allowed(&config.allowlist, actor)
        || !rules_match(&source.rules_text, title, body)
    {
        return TriggerDisposition::Ignored;
    }
    match source.mode {
        SourceMode::Off => TriggerDisposition::Ignored,
        SourceMode::Observe => TriggerDisposition::Candidate,
        SourceMode::Auto => {
            if orchestration_ready {
                TriggerDisposition::Accepted
            } else {
                TriggerDisposition::Candidate
            }
        }
    }
}

fn comment_summary(actor: &str, body: &str, url: &str) -> String {
    format!("@{actor} · {} · {url}", excerpt(body, SUMMARY_CHARS))
}

fn parse_name(body: &Map<String, Value>) -> AppResult<String> {
    let name = body
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("");
    if name.is_empty() {
        return Err(AppError::validation("name 必须是非空字符串"));
    }
    if name.chars().count() > SOURCE_NAME_MAX_CHARS {
        return Err(AppError::validation(format!(
            "name 不能超过 {SOURCE_NAME_MAX_CHARS} 字符"
        )));
    }
    Ok(name.to_string())
}

fn parse_mode(body: &Map<String, Value>) -> AppResult<SourceMode> {
    let Some(value) = body.get("mode") else {
        return Ok(SourceMode::default());
    };
    value
        .as_str()
        .and_then(SourceMode::parse)
        .ok_or_else(|| AppError::validation("mode 必须是 off、observe 或 auto 之一"))
}

fn parse_rules_text(body: &Map<String, Value>) -> AppResult<String> {
    match body.get("rulesText") {
        None | Some(Value::Null) => Ok(String::new()),
        Some(value) => value
            .as_str()
            .map(str::to_string)
            .ok_or_else(|| AppError::validation("rulesText 必须是字符串")),
    }
}

fn excerpt(content: &str, max_chars: usize) -> String {
    let text = content.split_whitespace().collect::<Vec<_>>().join(" ");
    let chars: Vec<char> = text.chars().collect();
    if chars.len() > max_chars {
        format!("{}…", chars[..max_chars].iter().collect::<String>())
    } else {
        text
    }
}

async fn record_poll_failure(
    store: &SourceStore,
    source_id: i64,
    state: &mut Map<String, Value>,
    error: &crate::services::github_source::GithubFetchError,
) {
    state.insert("lastPolledAt".to_string(), Value::from(now_ms()));
    state.insert(
        "lastError".to_string(),
        Value::String(error.message.clone()),
    );
    if let Err(save_error) = store.save_state(source_id, &Value::Object(state.clone())).await {
        tracing::warn!(source_id, error = %save_error, "保存来源轮询状态失败");
    }
}

pub fn spawn_source_loop(service: Arc<SourceService>, period: std::time::Duration) {
    crate::services::task_scheduler::spawn_periodic(period, move || {
        let service = service.clone();
        async move {
            match service.poll_due(now_ms()).await {
                Ok(0) => {}
                Ok(polled) => tracing::info!(polled, "source poller tick"),
                Err(error) => tracing::warn!(%error, "source poller tick failed"),
            }
        }
    });
}

/// 默认轮询间隔；供路由/文档引用，避免魔法数字散落。
pub const DEFAULT_SOURCE_POLL_SECS: u64 = DEFAULT_POLL_SECS;
