//! 成员级例行任务访问层。

use sqlx::SqlitePool;

use crate::db::Db;
use crate::domain::now_ms;
use crate::domain::routine::{AgentRoutine, AgentRoutineStatus};
use crate::error::{AppError, AppResult};

const ROUTINE_COLUMNS: &str = "id, agent_id, room_id, name, cron, prompt, enabled, \
     last_triggered_at, last_status, last_error, next_run_at, created_at, updated_at";

#[derive(Debug, Clone)]
pub struct CreateRoutineInput {
    pub agent_id: i64,
    pub room_id: i64,
    pub name: String,
    pub cron: String,
    pub prompt: String,
    pub enabled: bool,
    pub next_run_at: i64,
}

/// 可编辑字段补丁：`None` 表示不修改。
#[derive(Debug, Clone, Default)]
pub struct UpdateRoutineFields {
    pub name: Option<String>,
    pub cron: Option<String>,
    pub prompt: Option<String>,
    pub enabled: Option<bool>,
    pub next_run_at: Option<i64>,
}

#[derive(Debug, Clone, sqlx::FromRow)]
struct RoutineRow {
    id: i64,
    agent_id: i64,
    room_id: i64,
    name: String,
    cron: String,
    prompt: String,
    enabled: i64,
    last_triggered_at: Option<i64>,
    last_status: Option<String>,
    last_error: Option<String>,
    next_run_at: i64,
    created_at: i64,
    updated_at: i64,
}

#[derive(Debug, Clone)]
pub struct RoutineStore {
    db: Db,
}

impl RoutineStore {
    pub fn new(db: Db) -> Self {
        Self { db }
    }

    fn pool(&self) -> &SqlitePool {
        self.db.pool()
    }

    pub async fn create(&self, input: CreateRoutineInput) -> AppResult<AgentRoutine> {
        let now = now_ms();
        let result = sqlx::query(
            "INSERT INTO agent_routines
               (agent_id, room_id, name, cron, prompt, enabled, next_run_at, created_at, updated_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(input.agent_id)
        .bind(input.room_id)
        .bind(&input.name)
        .bind(&input.cron)
        .bind(&input.prompt)
        .bind(input.enabled)
        .bind(input.next_run_at)
        .bind(now)
        .bind(now)
        .execute(self.pool())
        .await?;
        let id = result.last_insert_rowid();
        self.get_by_id(id)
            .await?
            .ok_or_else(|| AppError::internal("例行任务创建后读取失败"))
    }

    pub async fn get_by_id(&self, id: i64) -> AppResult<Option<AgentRoutine>> {
        let row = sqlx::query_as::<_, RoutineRow>(&format!(
            "SELECT {ROUTINE_COLUMNS} FROM agent_routines WHERE id = ?"
        ))
        .bind(id)
        .fetch_optional(self.pool())
        .await?;
        row.map(map_routine_row).transpose()
    }

    pub async fn list_for_agent(&self, agent_id: i64) -> AppResult<Vec<AgentRoutine>> {
        let rows = sqlx::query_as::<_, RoutineRow>(&format!(
            "SELECT {ROUTINE_COLUMNS} FROM agent_routines WHERE agent_id = ? ORDER BY id ASC"
        ))
        .bind(agent_id)
        .fetch_all(self.pool())
        .await?;
        rows.into_iter().map(map_routine_row).collect()
    }

    pub async fn get_for_agent(&self, agent_id: i64, id: i64) -> AppResult<Option<AgentRoutine>> {
        let row = sqlx::query_as::<_, RoutineRow>(&format!(
            "SELECT {ROUTINE_COLUMNS} FROM agent_routines WHERE id = ? AND agent_id = ?"
        ))
        .bind(id)
        .bind(agent_id)
        .fetch_optional(self.pool())
        .await?;
        row.map(map_routine_row).transpose()
    }

    pub async fn update(
        &self,
        id: i64,
        fields: UpdateRoutineFields,
    ) -> AppResult<Option<AgentRoutine>> {
        let updated_at = now_ms();
        sqlx::query(
            "UPDATE agent_routines SET
               name = COALESCE(?, name),
               cron = COALESCE(?, cron),
               prompt = COALESCE(?, prompt),
               enabled = COALESCE(?, enabled),
               next_run_at = COALESCE(?, next_run_at),
               updated_at = ?
             WHERE id = ?",
        )
        .bind(fields.name)
        .bind(fields.cron)
        .bind(fields.prompt)
        .bind(fields.enabled)
        .bind(fields.next_run_at)
        .bind(updated_at)
        .bind(id)
        .execute(self.pool())
        .await?;
        self.get_by_id(id).await
    }

    pub async fn delete_for_agent(&self, agent_id: i64, id: i64) -> AppResult<bool> {
        let result = sqlx::query("DELETE FROM agent_routines WHERE id = ? AND agent_id = ?")
            .bind(id)
            .bind(agent_id)
            .execute(self.pool())
            .await?;
        Ok(result.rows_affected() > 0)
    }

    /// 到期任务快照；`enabled` 为 0 的任务不参与。
    pub async fn list_due(&self, now_ms: i64, limit: i64) -> AppResult<Vec<AgentRoutine>> {
        let rows = sqlx::query_as::<_, RoutineRow>(&format!(
            "SELECT {ROUTINE_COLUMNS} FROM agent_routines
             WHERE enabled = 1 AND next_run_at <= ?
             ORDER BY next_run_at ASC, id ASC
             LIMIT ?"
        ))
        .bind(now_ms)
        .bind(limit)
        .fetch_all(self.pool())
        .await?;
        rows.into_iter().map(map_routine_row).collect()
    }

    /// 原子占用一个到期触发点：只有 `next_run_at` 仍等于快照值时才推进。
    /// 返回 false 表示其它 tick 已先处理，本次应静默跳过。
    pub async fn claim(
        &self,
        id: i64,
        expected_next_run_at: i64,
        next_run_at: i64,
    ) -> AppResult<bool> {
        let result = sqlx::query(
            "UPDATE agent_routines
             SET next_run_at = ?, updated_at = ?
             WHERE id = ? AND next_run_at = ? AND enabled = 1",
        )
        .bind(next_run_at)
        .bind(now_ms())
        .bind(id)
        .bind(expected_next_run_at)
        .execute(self.pool())
        .await?;
        Ok(result.rows_affected() == 1)
    }

    /// 记录本次调度结果；`triggered_at` 是计划触发点，不随后续 tick 漂移。
    pub async fn record_outcome(
        &self,
        id: i64,
        triggered_at: i64,
        status: AgentRoutineStatus,
        error: Option<&str>,
    ) -> AppResult<()> {
        sqlx::query(
            "UPDATE agent_routines
             SET last_triggered_at = ?, last_status = ?, last_error = ?, updated_at = ?
             WHERE id = ?",
        )
        .bind(triggered_at)
        .bind(status.as_str())
        .bind(error)
        .bind(now_ms())
        .bind(id)
        .execute(self.pool())
        .await?;
        Ok(())
    }
}

fn map_routine_row(row: RoutineRow) -> AppResult<AgentRoutine> {
    let last_status = row
        .last_status
        .as_deref()
        .map(|value| {
            AgentRoutineStatus::parse(value).ok_or_else(|| {
                AppError::internal(format!("agent_routines.last_status 非法：{value}"))
            })
        })
        .transpose()?;
    Ok(AgentRoutine {
        id: row.id,
        agent_id: row.agent_id,
        room_id: row.room_id,
        name: row.name,
        cron: row.cron,
        prompt: row.prompt,
        enabled: row.enabled != 0,
        last_triggered_at: row.last_triggered_at,
        last_status,
        last_error: row.last_error,
        next_run_at: row.next_run_at,
        created_at: row.created_at,
        updated_at: row.updated_at,
    })
}
