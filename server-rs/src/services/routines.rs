//! 成员级例行任务：CRUD 校验、直聊绑定与下次触发时间维护。

use std::sync::Arc;

use serde_json::Value;

use crate::domain::now_ms;
use crate::domain::routine::{local_offset, AgentRoutine, CronSchedule};
use crate::error::{AppError, AppResult};
use crate::services::rooms::RoomService;
use crate::services::{parse_id_label, require_body};
use crate::store::{AgentStore, RoutineStore};
use crate::store::routines::{CreateRoutineInput, UpdateRoutineFields};

const NAME_MAX_CHARS: usize = 80;
const PROMPT_MAX_CHARS: usize = 4000;
const CRON_MAX_CHARS: usize = 120;

pub struct RoutineService {
    routines: RoutineStore,
    agents: AgentStore,
    rooms: Arc<RoomService>,
}

impl RoutineService {
    pub fn new(routines: RoutineStore, agents: AgentStore, rooms: Arc<RoomService>) -> Self {
        Self {
            routines,
            agents,
            rooms,
        }
    }

    pub async fn list(&self, raw_agent_id: &str) -> AppResult<Vec<AgentRoutine>> {
        let agent_id = parse_id_label(raw_agent_id, "智能体")?;
        self.require_agent(agent_id).await?;
        self.routines.list_for_agent(agent_id).await
    }

    pub async fn create(&self, raw_agent_id: &str, input: Value) -> AppResult<AgentRoutine> {
        let agent_id = parse_id_label(raw_agent_id, "智能体")?;
        self.require_agent(agent_id).await?;
        let body = require_body(input)?;

        let name = required_text(&body, "name", NAME_MAX_CHARS)?;
        let prompt = required_text(&body, "prompt", PROMPT_MAX_CHARS)?;
        let cron_text = required_text(&body, "cron", CRON_MAX_CHARS)?;
        let cron = parse_cron(&cron_text)?;
        let enabled = optional_bool(&body, "enabled")?.unwrap_or(true);
        let next_run_at = compute_next_run_at(&cron)?;

        // 例行任务的投递目标是直聊；创建时幂等确保存在，后续只使用 room_id。
        let (room, _) = self
            .rooms
            .ensure_direct_chat(&agent_id.to_string())
            .await?;

        self.routines
            .create(CreateRoutineInput {
                agent_id,
                room_id: room.id,
                name,
                cron: cron_text.trim().to_string(),
                prompt,
                enabled,
                next_run_at,
            })
            .await
    }

    pub async fn update(
        &self,
        raw_agent_id: &str,
        raw_routine_id: &str,
        input: Value,
    ) -> AppResult<AgentRoutine> {
        let agent_id = parse_id_label(raw_agent_id, "智能体")?;
        let routine_id = parse_id_label(raw_routine_id, "例行任务")?;
        self.require_agent(agent_id).await?;
        let existing = self
            .routines
            .get_for_agent(agent_id, routine_id)
            .await?
            .ok_or_else(|| AppError::not_found(format!("例行任务不存在：{routine_id}")))?;
        let body = require_body(input)?;

        let name = optional_text(&body, "name", NAME_MAX_CHARS)?;
        let prompt = optional_text(&body, "prompt", PROMPT_MAX_CHARS)?;
        let cron_text = optional_text(&body, "cron", CRON_MAX_CHARS)?;
        let cron = cron_text.as_deref().map(parse_cron).transpose()?;
        let enabled = optional_bool(&body, "enabled")?;
        let enabled_after = enabled.unwrap_or(existing.enabled);

        // cron 变化总是重算；由停用恢复启用时用现有 cron 从当前时间重算。
        let next_run_at = match &cron {
            Some(cron) => Some(compute_next_run_at(cron)?),
            None if enabled_after && !existing.enabled => {
                Some(compute_next_run_at(&parse_cron(&existing.cron)?)?)
            }
            None => None,
        };

        self.routines
            .update(
                routine_id,
                UpdateRoutineFields {
                    name,
                    cron: cron_text.map(|value| value.trim().to_string()),
                    prompt,
                    enabled,
                    next_run_at,
                },
            )
            .await?
            .ok_or_else(|| AppError::not_found(format!("例行任务不存在：{routine_id}")))
    }

    pub async fn delete(&self, raw_agent_id: &str, raw_routine_id: &str) -> AppResult<()> {
        let agent_id = parse_id_label(raw_agent_id, "智能体")?;
        let routine_id = parse_id_label(raw_routine_id, "例行任务")?;
        self.require_agent(agent_id).await?;
        if !self.routines.delete_for_agent(agent_id, routine_id).await? {
            return Err(AppError::not_found(format!("例行任务不存在：{routine_id}")));
        }
        Ok(())
    }

    async fn require_agent(&self, agent_id: i64) -> AppResult<()> {
        if self.agents.get_by_id(agent_id).await?.is_none() {
            return Err(AppError::not_found(format!("智能体不存在：{agent_id}")));
        }
        Ok(())
    }
}

fn required_text(
    body: &serde_json::Map<String, Value>,
    field: &str,
    max_chars: usize,
) -> AppResult<String> {
    let value = body
        .get(field)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .ok_or_else(|| AppError::validation(format!("{field} 必须是非空字符串")))?;
    if value.chars().count() > max_chars {
        return Err(AppError::validation(format!(
            "{field} 不能超过 {max_chars} 字符"
        )));
    }
    Ok(value.to_string())
}

fn optional_text(
    body: &serde_json::Map<String, Value>,
    field: &str,
    max_chars: usize,
) -> AppResult<Option<String>> {
    match body.get(field) {
        None => Ok(None),
        Some(_) => required_text(body, field, max_chars).map(Some),
    }
}

fn optional_bool(
    body: &serde_json::Map<String, Value>,
    field: &str,
) -> AppResult<Option<bool>> {
    match body.get(field) {
        None => Ok(None),
        Some(Value::Bool(value)) => Ok(Some(*value)),
        Some(_) => Err(AppError::validation(format!("{field} 必须是布尔值"))),
    }
}

fn parse_cron(expr: &str) -> AppResult<CronSchedule> {
    CronSchedule::parse(expr).map_err(AppError::validation)
}

fn compute_next_run_at(cron: &CronSchedule) -> AppResult<i64> {
    cron.next_after(now_ms(), local_offset())
        .ok_or_else(|| AppError::validation("cron 在未来 5 年内没有匹配时间"))
}
