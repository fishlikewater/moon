//! 工作流运行与命名步骤的持久化。
//!
//! `(run_id, name)` 唯一：重放脚本时按名称命中已完成步骤，避免重复调用
//! 智能体或重复副作用。状态与 JSON 原样落库，序列化由领域类型负责。

use sqlx::SqlitePool;

use crate::db::Db;
use crate::domain::now_ms;
use crate::domain::workflow::{
    NewWorkflowRun, WorkflowRun, WorkflowRunStatus, WorkflowStep, WorkflowStepKind,
    WorkflowStepStatus,
};
use crate::error::AppResult;

const RUN_COLUMNS: &str = "id, name, version, script_hash, room_id, status, title, payload_json, \
                           result_json, error, created_at, updated_at, ended_at, trigger_id";
const STEP_COLUMNS: &str = "id, run_id, name, kind, status, input_json, result_json, error, \
                            started_at, finished_at";

#[derive(Debug, Clone)]
pub struct WorkflowStore {
    db: Db,
}

impl WorkflowStore {
    pub fn new(db: Db) -> Self {
        Self { db }
    }

    fn pool(&self) -> &SqlitePool {
        self.db.pool()
    }

    pub async fn create_run(&self, input: NewWorkflowRun<'_>) -> AppResult<WorkflowRun> {
        let now = now_ms();
        let payload = serde_json::to_string(input.payload)?;
        let result = sqlx::query(
            "INSERT INTO workflow_runs
                (name, version, script_hash, room_id, status, payload_json, created_at, updated_at,
                 trigger_id)
             VALUES (?, ?, ?, ?, 'running', ?, ?, ?, ?)",
        )
        .bind(input.name)
        .bind(input.version)
        .bind(input.script_hash)
        .bind(input.room_id)
        .bind(payload)
        .bind(now)
        .bind(now)
        .bind(input.trigger_id)
        .execute(self.pool())
        .await?;
        Ok(WorkflowRun {
            id: result.last_insert_rowid(),
            name: input.name.to_string(),
            version: input.version,
            script_hash: input.script_hash.to_string(),
            room_id: input.room_id,
            status: WorkflowRunStatus::Running,
            title: None,
            payload: input.payload.clone(),
            result: None,
            error: None,
            created_at: now,
            updated_at: now,
            ended_at: None,
            trigger_id: input.trigger_id,
        })
    }

    pub async fn get_run(&self, id: i64) -> AppResult<Option<WorkflowRun>> {
        let row = sqlx::query_as::<_, RunRow>(&format!(
            "SELECT {RUN_COLUMNS} FROM workflow_runs WHERE id = ?"
        ))
        .bind(id)
        .fetch_optional(self.pool())
        .await?;
        Ok(row.map(map_run_row))
    }

    pub async fn list_runs_by_room(&self, room_id: i64, limit: i64) -> AppResult<Vec<WorkflowRun>> {
        let rows = sqlx::query_as::<_, RunRow>(&format!(
            "SELECT {RUN_COLUMNS} FROM workflow_runs WHERE room_id = ?
              ORDER BY created_at DESC, id DESC LIMIT ?"
        ))
        .bind(room_id)
        .bind(limit)
        .fetch_all(self.pool())
        .await?;
        Ok(rows.into_iter().map(map_run_row).collect())
    }

    pub async fn list_runs(&self, limit: i64) -> AppResult<Vec<WorkflowRun>> {
        let rows = sqlx::query_as::<_, RunRow>(&format!(
            "SELECT {RUN_COLUMNS} FROM workflow_runs ORDER BY created_at DESC, id DESC LIMIT ?"
        ))
        .bind(limit)
        .fetch_all(self.pool())
        .await?;
        Ok(rows.into_iter().map(map_run_row).collect())
    }

    /// 需要人关注的工作流运行：暂停与失败，按创建时间倒序。
    pub async fn list_attention(&self, limit: i64) -> AppResult<Vec<WorkflowRun>> {
        let rows = sqlx::query_as::<_, RunRow>(&format!(
            "SELECT {RUN_COLUMNS} FROM workflow_runs
              WHERE status IN ('paused', 'failed')
              ORDER BY created_at DESC, id DESC LIMIT ?"
        ))
        .bind(limit)
        .fetch_all(self.pool())
        .await?;
        Ok(rows.into_iter().map(map_run_row).collect())
    }

    /// 从 `paused` 原子地转回 `running`；状态已变化时返回 false。
    pub async fn set_running(&self, id: i64) -> AppResult<bool> {
        let result = sqlx::query(
            "UPDATE workflow_runs SET status = 'running', error = NULL, ended_at = NULL,
                    updated_at = ? WHERE id = ? AND status = 'paused'",
        )
        .bind(now_ms())
        .bind(id)
        .execute(self.pool())
        .await?;
        Ok(result.rows_affected() > 0)
    }

    pub async fn set_title(&self, id: i64, title: &str) -> AppResult<()> {
        sqlx::query("UPDATE workflow_runs SET title = ?, updated_at = ? WHERE id = ?")
            .bind(title)
            .bind(now_ms())
            .bind(id)
            .execute(self.pool())
            .await?;
        Ok(())
    }

    /// 写入终态；只覆盖仍在运行/暂停的记录，避免并发完成或取消互相覆盖。
    pub async fn finish(
        &self,
        id: i64,
        status: WorkflowRunStatus,
        result: Option<&serde_json::Value>,
        error: Option<&str>,
    ) -> AppResult<bool> {
        let now = now_ms();
        let result_json = result.map(serde_json::to_string).transpose()?;
        let updated = sqlx::query(
            "UPDATE workflow_runs SET status = ?, result_json = ?, error = ?, updated_at = ?,
                    ended_at = ? WHERE id = ? AND status IN ('running', 'paused')",
        )
        .bind(status.as_str())
        .bind(result_json)
        .bind(error)
        .bind(now)
        .bind(now)
        .bind(id)
        .execute(self.pool())
        .await?;
        Ok(updated.rows_affected() > 0)
    }

    /// 暂停运行；只从 `running` 迁移，终态不会被改写。
    pub async fn pause(&self, id: i64, message: &str) -> AppResult<bool> {
        let updated = sqlx::query(
            "UPDATE workflow_runs SET status = 'paused', error = ?, updated_at = ?
              WHERE id = ? AND status = 'running'",
        )
        .bind(message)
        .bind(now_ms())
        .bind(id)
        .execute(self.pool())
        .await?;
        Ok(updated.rows_affected() > 0)
    }

    pub async fn pause_running_after_restart(&self) -> AppResult<u64> {
        let now = now_ms();
        let mut tx = self.pool().begin().await?;
        let runs = sqlx::query(
            "UPDATE workflow_runs SET status = 'paused', error = '进程重启，运行已暂停',
                    updated_at = ? WHERE status = 'running'",
        )
        .bind(now)
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "UPDATE workflow_steps SET status = 'failed', error = '进程重启，步骤中断',
                    finished_at = ? WHERE status = 'running'",
        )
        .bind(now)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(runs.rows_affected())
    }

    pub async fn step_of(&self, run_id: i64, name: &str) -> AppResult<Option<WorkflowStep>> {
        let row = sqlx::query_as::<_, StepRow>(&format!(
            "SELECT {STEP_COLUMNS} FROM workflow_steps WHERE run_id = ? AND name = ?"
        ))
        .bind(run_id)
        .bind(name)
        .fetch_optional(self.pool())
        .await?;
        Ok(row.map(map_step_row))
    }

    pub async fn steps_of(&self, run_id: i64) -> AppResult<Vec<WorkflowStep>> {
        let rows = sqlx::query_as::<_, StepRow>(&format!(
            "SELECT {STEP_COLUMNS} FROM workflow_steps WHERE run_id = ? ORDER BY id"
        ))
        .bind(run_id)
        .fetch_all(self.pool())
        .await?;
        Ok(rows.into_iter().map(map_step_row).collect())
    }

    /// 开始（或重试）一个命名步骤：已有行会被重置为 running。
    pub async fn start_step(
        &self,
        run_id: i64,
        name: &str,
        kind: WorkflowStepKind,
        input: Option<&serde_json::Value>,
    ) -> AppResult<()> {
        let input_json = input.map(serde_json::to_string).transpose()?;
        sqlx::query(
            "INSERT INTO workflow_steps (run_id, name, kind, status, input_json, started_at)
             VALUES (?, ?, ?, 'running', ?, ?)
             ON CONFLICT(run_id, name) DO UPDATE SET
                status = 'running',
                kind = excluded.kind,
                input_json = excluded.input_json,
                result_json = NULL,
                error = NULL,
                started_at = excluded.started_at,
                finished_at = NULL",
        )
        .bind(run_id)
        .bind(name)
        .bind(kind.as_str())
        .bind(input_json)
        .bind(now_ms())
        .execute(self.pool())
        .await?;
        Ok(())
    }

    /// 把步骤置为等待（ask/wait）；已有行按名称重置。
    pub async fn start_waiting_step(
        &self,
        run_id: i64,
        name: &str,
        kind: WorkflowStepKind,
        input: Option<&serde_json::Value>,
    ) -> AppResult<()> {
        let input_json = input.map(serde_json::to_string).transpose()?;
        sqlx::query(
            "INSERT INTO workflow_steps (run_id, name, kind, status, input_json, started_at)
             VALUES (?, ?, ?, 'waiting', ?, ?)
             ON CONFLICT(run_id, name) DO UPDATE SET
                status = 'waiting',
                kind = excluded.kind,
                input_json = excluded.input_json,
                result_json = NULL,
                error = NULL,
                finished_at = NULL",
        )
        .bind(run_id)
        .bind(name)
        .bind(kind.as_str())
        .bind(input_json)
        .bind(now_ms())
        .execute(self.pool())
        .await?;
        Ok(())
    }

    /// 写入 ask 答案；只有匹配的等待中 ask 步骤会被更新。
    pub async fn answer_step(
        &self,
        run_id: i64,
        name: &str,
        answer: &serde_json::Value,
    ) -> AppResult<bool> {
        let updated = sqlx::query(
            "UPDATE workflow_steps SET status = 'done', result_json = ?, error = NULL,
                    finished_at = ? WHERE run_id = ? AND name = ? AND kind = 'ask'
                    AND status = 'waiting'",
        )
        .bind(serde_json::to_string(answer)?)
        .bind(now_ms())
        .bind(run_id)
        .bind(name)
        .execute(self.pool())
        .await?;
        Ok(updated.rows_affected() > 0)
    }

    /// 写入 wait 信号 payload；只有匹配的等待中 wait 步骤会被更新。
    pub async fn signal_step(
        &self,
        run_id: i64,
        name: &str,
        payload: &serde_json::Value,
    ) -> AppResult<bool> {
        let updated = sqlx::query(
            "UPDATE workflow_steps SET status = 'done', result_json = ?, error = NULL,
                    finished_at = ? WHERE run_id = ? AND name = ? AND kind = 'wait'
                    AND status = 'waiting'",
        )
        .bind(serde_json::to_string(payload)?)
        .bind(now_ms())
        .bind(run_id)
        .bind(name)
        .execute(self.pool())
        .await?;
        Ok(updated.rows_affected() > 0)
    }

    /// 返回运行当前等待中的步骤；正常运行最多一个。
    pub async fn waiting_step_of(&self, run_id: i64) -> AppResult<Option<WorkflowStep>> {
        let row = sqlx::query_as::<_, StepRow>(&format!(
            "SELECT {STEP_COLUMNS} FROM workflow_steps
              WHERE run_id = ? AND status = 'waiting' ORDER BY id LIMIT 1"
        ))
        .bind(run_id)
        .fetch_optional(self.pool())
        .await?;
        Ok(row.map(map_step_row))
    }

    /// 取消等待中的运行时，把遗留等待步骤标记失败，避免界面继续要求输入。
    pub async fn fail_waiting_steps(&self, run_id: i64, message: &str) -> AppResult<()> {
        sqlx::query(
            "UPDATE workflow_steps SET status = 'failed', error = ?, finished_at = ?
              WHERE run_id = ? AND status = 'waiting'",
        )
        .bind(message)
        .bind(now_ms())
        .bind(run_id)
        .execute(self.pool())
        .await?;
        Ok(())
    }

    pub async fn finish_step(
        &self,
        run_id: i64,
        name: &str,
        result: &serde_json::Value,
    ) -> AppResult<()> {
        sqlx::query(
            "UPDATE workflow_steps SET status = 'done', result_json = ?, error = NULL,
                    finished_at = ? WHERE run_id = ? AND name = ?",
        )
        .bind(serde_json::to_string(result)?)
        .bind(now_ms())
        .bind(run_id)
        .bind(name)
        .execute(self.pool())
        .await?;
        Ok(())
    }

    pub async fn fail_step(&self, run_id: i64, name: &str, error: &str) -> AppResult<()> {
        sqlx::query(
            "UPDATE workflow_steps SET status = 'failed', error = ?, finished_at = ?
              WHERE run_id = ? AND name = ?",
        )
        .bind(error)
        .bind(now_ms())
        .bind(run_id)
        .bind(name)
        .execute(self.pool())
        .await?;
        Ok(())
    }
}

#[derive(sqlx::FromRow)]
struct RunRow {
    id: i64,
    name: String,
    version: i64,
    script_hash: String,
    room_id: i64,
    status: String,
    title: Option<String>,
    payload_json: Option<String>,
    result_json: Option<String>,
    error: Option<String>,
    created_at: i64,
    updated_at: i64,
    ended_at: Option<i64>,
    trigger_id: Option<i64>,
}

fn map_run_row(row: RunRow) -> WorkflowRun {
    WorkflowRun {
        id: row.id,
        name: row.name,
        version: row.version,
        script_hash: row.script_hash,
        room_id: row.room_id,
        status: WorkflowRunStatus::parse(&row.status).unwrap_or(WorkflowRunStatus::Failed),
        title: row.title,
        payload: parse_json(row.payload_json),
        result: row.result_json.and_then(|raw| serde_json::from_str(&raw).ok()),
        error: row.error,
        created_at: row.created_at,
        updated_at: row.updated_at,
        ended_at: row.ended_at,
        trigger_id: row.trigger_id,
    }
}

#[derive(sqlx::FromRow)]
struct StepRow {
    id: i64,
    run_id: i64,
    name: String,
    kind: String,
    status: String,
    input_json: Option<String>,
    result_json: Option<String>,
    error: Option<String>,
    started_at: i64,
    finished_at: Option<i64>,
}

fn map_step_row(row: StepRow) -> WorkflowStep {
    WorkflowStep {
        id: row.id,
        run_id: row.run_id,
        name: row.name,
        kind: WorkflowStepKind::parse(&row.kind).unwrap_or(WorkflowStepKind::Step),
        status: WorkflowStepStatus::parse(&row.status).unwrap_or(WorkflowStepStatus::Failed),
        input: row.input_json.and_then(|raw| serde_json::from_str(&raw).ok()),
        result: row.result_json.and_then(|raw| serde_json::from_str(&raw).ok()),
        error: row.error,
        started_at: row.started_at,
        finished_at: row.finished_at,
    }
}

fn parse_json(raw: Option<String>) -> serde_json::Value {
    raw.and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or(serde_json::Value::Null)
}
