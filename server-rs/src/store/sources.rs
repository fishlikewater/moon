//! 来源、触发记录与候选的访问层。

use serde_json::{json, Value};
use sqlx::SqlitePool;

use crate::db::Db;
use crate::domain::now_ms;
use crate::domain::source::{
    CandidateStatus, IntakeCandidate, Source, SourceMode, SourceTrigger, TriggerDisposition,
};
use crate::error::{AppError, AppResult};

const SOURCE_COLUMNS: &str = "id, room_id, kind, name, config_json, mode, rules_text, \
     state_json, created_at, updated_at";

const TRIGGER_COLUMNS: &str = "id, source_id, external_id, kind, actor, title, body, url, \
     disposition, created_at";

const CANDIDATE_SELECT: &str = "SELECT c.id, c.source_id, s.name AS source_name, c.trigger_id, \
     c.room_id, c.status, c.task_id, c.title, c.summary, c.created_at, c.decided_at \
     FROM intake_candidates c JOIN sources s ON s.id = c.source_id";

#[derive(Debug, Clone)]
pub struct CreateTriggerInput {
    pub source_id: i64,
    pub external_id: String,
    pub kind: String,
    pub actor: String,
    pub title: String,
    pub body: String,
    pub url: String,
    pub payload: Value,
    pub disposition: TriggerDisposition,
}

#[derive(Debug, Clone)]
pub struct SourceStore {
    db: Db,
}

impl SourceStore {
    pub fn new(db: Db) -> Self {
        Self { db }
    }

    fn pool(&self) -> &SqlitePool {
        self.db.pool()
    }

    pub async fn create(
        &self,
        room_id: i64,
        kind: &str,
        name: &str,
        config: &Value,
        mode: SourceMode,
        rules_text: &str,
    ) -> AppResult<Source> {
        let now = now_ms();
        let result = sqlx::query(
            "INSERT INTO sources
               (room_id, kind, name, config_json, mode, rules_text, state_json, created_at, updated_at)
             VALUES (?, ?, ?, ?, ?, ?, '{}', ?, ?)",
        )
        .bind(room_id)
        .bind(kind)
        .bind(name)
        .bind(serde_json::to_string(config)?)
        .bind(mode.as_str())
        .bind(rules_text)
        .bind(now)
        .bind(now)
        .execute(self.pool())
        .await?;
        self.get_by_id(result.last_insert_rowid())
            .await?
            .ok_or_else(|| AppError::constraint("来源写入后读取失败"))
    }

    pub async fn get_by_id(&self, id: i64) -> AppResult<Option<Source>> {
        let row = sqlx::query_as::<_, SourceRow>(&format!(
            "SELECT {SOURCE_COLUMNS} FROM sources WHERE id = ?"
        ))
        .bind(id)
        .fetch_optional(self.pool())
        .await?;
        row.map(map_source_row).transpose()
    }

    pub async fn list_by_room(&self, room_id: i64) -> AppResult<Vec<Source>> {
        let rows = sqlx::query_as::<_, SourceRow>(&format!(
            "SELECT {SOURCE_COLUMNS} FROM sources WHERE room_id = ? ORDER BY id"
        ))
        .bind(room_id)
        .fetch_all(self.pool())
        .await?;
        rows.into_iter().map(map_source_row).collect()
    }

    pub async fn list_all(&self) -> AppResult<Vec<Source>> {
        let rows = sqlx::query_as::<_, SourceRow>(&format!(
            "SELECT {SOURCE_COLUMNS} FROM sources ORDER BY id"
        ))
        .fetch_all(self.pool())
        .await?;
        rows.into_iter().map(map_source_row).collect()
    }

    /// 可轮询来源：GitHub 且模式非 off；手动关闭的来源不参与后台轮询。
    pub async fn list_pollable(&self) -> AppResult<Vec<Source>> {
        let rows = sqlx::query_as::<_, SourceRow>(&format!(
            "SELECT {SOURCE_COLUMNS} FROM sources
              WHERE kind = 'github' AND mode != 'off' ORDER BY id"
        ))
        .fetch_all(self.pool())
        .await?;
        rows.into_iter().map(map_source_row).collect()
    }

    /// 更新可编辑字段；`None` 表示保持原值。返回更新后的来源。
    pub async fn update(
        &self,
        id: i64,
        name: Option<&str>,
        config: Option<&Value>,
        mode: Option<SourceMode>,
        rules_text: Option<&str>,
    ) -> AppResult<Option<Source>> {
        let Some(current) = self.get_by_id(id).await? else {
            return Ok(None);
        };
        let name = name.unwrap_or(&current.name);
        let config_json = match config {
            Some(value) => serde_json::to_string(value)?,
            None => serde_json::to_string(&current.config)?,
        };
        let mode = mode.unwrap_or(current.mode);
        let rules_text = rules_text.unwrap_or(&current.rules_text);
        sqlx::query(
            "UPDATE sources
                SET name = ?, config_json = ?, mode = ?, rules_text = ?, updated_at = ?
              WHERE id = ?",
        )
        .bind(name)
        .bind(config_json)
        .bind(mode.as_str())
        .bind(rules_text)
        .bind(now_ms())
        .bind(id)
        .execute(self.pool())
        .await?;
        self.get_by_id(id).await
    }

    pub async fn save_state(&self, id: i64, state: &Value) -> AppResult<()> {
        sqlx::query("UPDATE sources SET state_json = ?, updated_at = ? WHERE id = ?")
            .bind(serde_json::to_string(state)?)
            .bind(now_ms())
            .bind(id)
            .execute(self.pool())
            .await?;
        Ok(())
    }

    pub async fn remove(&self, id: i64) -> AppResult<bool> {
        let result = sqlx::query("DELETE FROM sources WHERE id = ?")
            .bind(id)
            .execute(self.pool())
            .await?;
        Ok(result.rows_affected() == 1)
    }

    /// 记录触发；`(source_id, external_id)` 唯一，返回是否首次写入。
    pub async fn insert_trigger(
        &self,
        input: CreateTriggerInput,
    ) -> AppResult<(SourceTrigger, bool)> {
        let payload_json = serde_json::to_string(&input.payload)?;
        let result = sqlx::query(
            "INSERT INTO source_triggers
               (source_id, external_id, kind, actor, title, body, url, payload_json,
                disposition, created_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
             ON CONFLICT(source_id, external_id) DO NOTHING",
        )
        .bind(input.source_id)
        .bind(&input.external_id)
        .bind(&input.kind)
        .bind(&input.actor)
        .bind(&input.title)
        .bind(&input.body)
        .bind(&input.url)
        .bind(payload_json)
        .bind(input.disposition.as_str())
        .bind(now_ms())
        .execute(self.pool())
        .await?;
        let inserted = result.rows_affected() == 1;
        let trigger = sqlx::query_as::<_, TriggerRow>(&format!(
            "SELECT {TRIGGER_COLUMNS} FROM source_triggers
              WHERE source_id = ? AND external_id = ?"
        ))
        .bind(input.source_id)
        .bind(&input.external_id)
        .fetch_one(self.pool())
        .await?;
        Ok((map_trigger_row(trigger)?, inserted))
    }

    pub async fn get_trigger(&self, id: i64) -> AppResult<Option<SourceTrigger>> {
        let row = sqlx::query_as::<_, TriggerRow>(&format!(
            "SELECT {TRIGGER_COLUMNS} FROM source_triggers WHERE id = ?"
        ))
        .bind(id)
        .fetch_optional(self.pool())
        .await?;
        row.map(map_trigger_row).transpose()
    }

    pub async fn set_trigger_disposition(
        &self,
        id: i64,
        disposition: TriggerDisposition,
    ) -> AppResult<()> {
        sqlx::query("UPDATE source_triggers SET disposition = ? WHERE id = ?")
            .bind(disposition.as_str())
            .bind(id)
            .execute(self.pool())
            .await?;
        Ok(())
    }

    /// 生成候选；同一触发只产生一条候选。
    pub async fn create_candidate(
        &self,
        source_id: i64,
        trigger_id: i64,
        room_id: i64,
        title: &str,
        summary: &str,
    ) -> AppResult<(IntakeCandidate, bool)> {
        let result = sqlx::query(
            "INSERT INTO intake_candidates
               (source_id, trigger_id, room_id, status, title, summary, created_at)
             VALUES (?, ?, ?, 'pending', ?, ?, ?)
             ON CONFLICT(trigger_id) DO NOTHING",
        )
        .bind(source_id)
        .bind(trigger_id)
        .bind(room_id)
        .bind(title)
        .bind(summary)
        .bind(now_ms())
        .execute(self.pool())
        .await?;
        let inserted = result.rows_affected() == 1;
        let row = sqlx::query_as::<_, CandidateRow>(&format!(
            "{CANDIDATE_SELECT} WHERE c.trigger_id = ?"
        ))
        .bind(trigger_id)
        .fetch_one(self.pool())
        .await?;
        Ok((map_candidate_row(row)?, inserted))
    }

    pub async fn list_candidates_by_source(
        &self,
        source_id: i64,
        limit: i64,
    ) -> AppResult<Vec<IntakeCandidate>> {
        let rows = sqlx::query_as::<_, CandidateRow>(&format!(
            "{CANDIDATE_SELECT} WHERE c.source_id = ?
              ORDER BY c.id DESC LIMIT ?"
        ))
        .bind(source_id)
        .bind(limit)
        .fetch_all(self.pool())
        .await?;
        rows.into_iter().map(map_candidate_row).collect()
    }

    /// 收件箱待处理候选：所有房间，按创建时间倒序。
    pub async fn list_pending_candidates(&self, limit: i64) -> AppResult<Vec<IntakeCandidate>> {
        let rows = sqlx::query_as::<_, CandidateRow>(&format!(
            "{CANDIDATE_SELECT} WHERE c.status = 'pending'
              ORDER BY c.created_at DESC, c.id DESC LIMIT ?"
        ))
        .bind(limit)
        .fetch_all(self.pool())
        .await?;
        rows.into_iter().map(map_candidate_row).collect()
    }

    pub async fn get_candidate(&self, id: i64) -> AppResult<Option<IntakeCandidate>> {
        let row = sqlx::query_as::<_, CandidateRow>(&format!(
            "{CANDIDATE_SELECT} WHERE c.id = ?"
        ))
        .bind(id)
        .fetch_optional(self.pool())
        .await?;
        row.map(map_candidate_row).transpose()
    }

    /// 从 pending 条件推进到终态；返回是否由本次调用完成。
    pub async fn decide_candidate(
        &self,
        id: i64,
        status: CandidateStatus,
        task_id: Option<i64>,
    ) -> AppResult<bool> {
        let result = sqlx::query(
            "UPDATE intake_candidates
                SET status = ?, task_id = ?, decided_at = ?
              WHERE id = ? AND status = 'pending'",
        )
        .bind(status.as_str())
        .bind(task_id)
        .bind(now_ms())
        .bind(id)
        .execute(self.pool())
        .await?;
        Ok(result.rows_affected() == 1)
    }

    pub async fn set_candidate_task(&self, id: i64, task_id: i64) -> AppResult<()> {
        sqlx::query("UPDATE intake_candidates SET task_id = ? WHERE id = ?")
            .bind(task_id)
            .bind(id)
            .execute(self.pool())
            .await?;
        Ok(())
    }
}

#[derive(Debug, sqlx::FromRow)]
struct SourceRow {
    id: i64,
    room_id: i64,
    kind: String,
    name: String,
    config_json: String,
    mode: String,
    rules_text: String,
    state_json: String,
    created_at: i64,
    updated_at: i64,
}

fn map_source_row(row: SourceRow) -> AppResult<Source> {
    let mode = SourceMode::parse(&row.mode)
        .ok_or_else(|| AppError::constraint(format!("来源模式非法：{}", row.mode)))?;
    Ok(Source {
        id: row.id,
        room_id: row.room_id,
        kind: row.kind,
        name: row.name,
        config: serde_json::from_str(&row.config_json).unwrap_or_else(|_| json!({})),
        mode,
        rules_text: row.rules_text,
        state: serde_json::from_str(&row.state_json).unwrap_or_else(|_| json!({})),
        created_at: row.created_at,
        updated_at: row.updated_at,
    })
}

#[derive(Debug, sqlx::FromRow)]
struct TriggerRow {
    id: i64,
    source_id: i64,
    external_id: String,
    kind: String,
    actor: String,
    title: String,
    body: String,
    url: String,
    disposition: String,
    created_at: i64,
}

fn map_trigger_row(row: TriggerRow) -> AppResult<SourceTrigger> {
    let disposition = TriggerDisposition::parse(&row.disposition)
        .ok_or_else(|| AppError::constraint(format!("触发去向非法：{}", row.disposition)))?;
    Ok(SourceTrigger {
        id: row.id,
        source_id: row.source_id,
        external_id: row.external_id,
        kind: row.kind,
        actor: row.actor,
        title: row.title,
        body: row.body,
        url: row.url,
        disposition,
        created_at: row.created_at,
    })
}

#[derive(Debug, sqlx::FromRow)]
struct CandidateRow {
    id: i64,
    source_id: i64,
    source_name: String,
    trigger_id: i64,
    room_id: i64,
    status: String,
    task_id: Option<i64>,
    title: String,
    summary: String,
    created_at: i64,
    decided_at: Option<i64>,
}

fn map_candidate_row(row: CandidateRow) -> AppResult<IntakeCandidate> {
    let status = CandidateStatus::parse(&row.status)
        .ok_or_else(|| AppError::constraint(format!("候选状态非法：{}", row.status)))?;
    Ok(IntakeCandidate {
        id: row.id,
        source_id: row.source_id,
        source_name: row.source_name,
        trigger_id: row.trigger_id,
        room_id: row.room_id,
        status,
        task_id: row.task_id,
        title: row.title,
        summary: row.summary,
        created_at: row.created_at,
        decided_at: row.decided_at,
    })
}
