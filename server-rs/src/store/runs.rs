//! 运行记录访问层。

use sqlx::SqlitePool;

use crate::db::Db;
use crate::domain::now_ms;
use crate::domain::run::{AgentRun, ModelAttempt, RunFailureKind, RunStatus};
use crate::error::{AppError, AppResult};

const RUN_COLUMNS: &str = "id, room_id, agent_id, task_id, status, prompt, result, error, \
     failure_kind, token_count, context_size, model_id, model_price_micros, \
     model_attempts_json, harness_session_id, created_at, finished_at, checkpoint_before, \
     checkpoint_after, checkpoint_workspace";

#[derive(Debug, Clone)]
pub struct CreateRunInput {
    pub room_id: i64,
    pub agent_id: i64,
    pub task_id: Option<i64>,
    pub prompt: String,
    /// 创建时快照的模型 id；未配置模型时为空。
    pub model_id: Option<String>,
    /// 创建时快照的每百万 token 单价（美元 micros）；未配置时为空。
    pub model_price_micros: Option<i64>,
}

/// 运行只能从 `running` 进入终态，因此终态不接受 `running`。
#[derive(Debug, Clone)]
pub struct FinishRunInput {
    pub status: RunStatus,
    pub result: Option<String>,
    pub error: Option<String>,
    /// 失败分类；成功运行传 None。
    pub failure_kind: Option<RunFailureKind>,
    /// 本次运行的模型尝试链；终态写入。
    pub model_attempts: Vec<ModelAttempt>,
}

#[derive(Debug, Clone)]
pub struct RunStore {
    db: Db,
}

impl RunStore {
    pub fn new(db: Db) -> Self {
        Self { db }
    }

    fn pool(&self) -> &SqlitePool {
        self.db.pool()
    }

    /// 新建运行记录，初始状态固定为 `running`。
    pub async fn create(&self, input: CreateRunInput) -> AppResult<AgentRun> {
        let created_at = now_ms();
        let result = sqlx::query(
            "INSERT INTO agent_runs
               (room_id, agent_id, task_id, status, prompt, result, error,
                token_count, context_size, model_id, model_price_micros, created_at, finished_at)
             VALUES (?, ?, ?, 'running', ?, NULL, NULL, NULL, NULL, ?, ?, ?, NULL)",
        )
        .bind(input.room_id)
        .bind(input.agent_id)
        .bind(input.task_id)
        .bind(&input.prompt)
        .bind(&input.model_id)
        .bind(input.model_price_micros)
        .bind(created_at)
        .execute(self.pool())
        .await?;

        Ok(AgentRun {
            id: result.last_insert_rowid(),
            room_id: input.room_id,
            agent_id: input.agent_id,
            task_id: input.task_id,
            status: RunStatus::Running,
            prompt: input.prompt,
            result: None,
            error: None,
            failure_kind: None,
            token_count: None,
            context_size: None,
            model_id: input.model_id,
            model_price_micros: input.model_price_micros,
            model_attempts: Vec::new(),
            harness_session_id: None,
            created_at,
            finished_at: None,
            checkpoint_before: None,
            checkpoint_after: None,
            checkpoint_workspace: None,
            silent: false,
        })
    }

    /// 记录本次运行使用的 harness 会话 ID；会话在运行中途才确定。
    pub async fn attach_session(&self, id: i64, harness_session_id: &str) -> AppResult<()> {
        sqlx::query("UPDATE agent_runs SET harness_session_id = ? WHERE id = ?")
            .bind(harness_session_id)
            .bind(id)
            .execute(self.pool())
            .await?;
        Ok(())
    }

    /// 记录 harness 上报的用量；多次上报时只覆盖本次非空字段。
    pub async fn set_usage(
        &self,
        id: i64,
        token_count: Option<i64>,
        context_size: Option<i64>,
    ) -> AppResult<()> {
        sqlx::query(
            "UPDATE agent_runs
                SET token_count = COALESCE(?, token_count),
                    context_size = COALESCE(?, context_size)
              WHERE id = ?",
        )
        .bind(token_count)
        .bind(context_size)
        .bind(id)
        .execute(self.pool())
        .await?;
        Ok(())
    }

    /// 记录检查点所属工作区；任务 worktree 清理后回退据此 fail closed。
    pub async fn set_checkpoint_workspace(&self, id: i64, workspace: &str) -> AppResult<()> {
        sqlx::query(
            "UPDATE agent_runs SET checkpoint_workspace = ? WHERE id = ?",
        )
        .bind(workspace)
        .bind(id)
        .execute(self.pool())
        .await?;
        Ok(())
    }

    /// 换路后把运行生效模型与单价改写为最终尝试的模型；单价未知时留空。
    pub async fn set_model(
        &self,
        id: i64,
        model_id: Option<&str>,
        model_price_micros: Option<i64>,
    ) -> AppResult<()> {
        sqlx::query(
            "UPDATE agent_runs
                SET model_id = ?, model_price_micros = ?
              WHERE id = ?",
        )
        .bind(model_id)
        .bind(model_price_micros)
        .bind(id)
        .execute(self.pool())
        .await?;
        Ok(())
    }

    /// 覆盖运行尝试链；用于换路时即时持久化，终态 `finish` 也会写入最终快照。
    pub async fn set_model_attempts(&self, id: i64, attempts: &[ModelAttempt]) -> AppResult<()> {
        let json = serde_json::to_string(attempts)
            .map_err(|error| AppError::internal(format!("模型尝试链序列化失败：{error}")))?;
        sqlx::query("UPDATE agent_runs SET model_attempts_json = ? WHERE id = ?")
            .bind(json)
            .bind(id)
            .execute(self.pool())
            .await?;
        Ok(())
    }

    /// 记录运行前后的检查点 SHA；为空时保留既有值，便于分两次写入。
    pub async fn set_checkpoints(
        &self,
        id: i64,
        before: Option<&str>,
        after: Option<&str>,
    ) -> AppResult<()> {
        sqlx::query(
            "UPDATE agent_runs
                SET checkpoint_before = COALESCE(?, checkpoint_before),
                    checkpoint_after = COALESCE(?, checkpoint_after)
              WHERE id = ?",
        )
        .bind(before)
        .bind(after)
        .bind(id)
        .execute(self.pool())
        .await?;
        Ok(())
    }

    pub async fn get_by_id(&self, id: i64) -> AppResult<Option<AgentRun>> {
        let row = sqlx::query_as::<_, RunRow>(&format!(
            "SELECT {RUN_COLUMNS} FROM agent_runs WHERE id = ?"
        ))
        .bind(id)
        .fetch_optional(self.pool())
        .await?;
        row.map(map_run_row).transpose()
    }

    /// 查找某成员在指定运行之后、prompt 完全一致的最早运行 id。
    ///
    /// 审批重跑用原 prompt 原样重放，靠这个查询把新运行与同成员的其它
    /// 排队任务区分开。
    pub async fn find_id_by_prompt_after(
        &self,
        room_id: i64,
        agent_id: i64,
        after_id: i64,
        prompt: &str,
    ) -> AppResult<Option<i64>> {
        Ok(sqlx::query_scalar::<_, i64>(
            "SELECT id FROM agent_runs
              WHERE room_id = ? AND agent_id = ? AND id > ? AND prompt = ?
              ORDER BY id LIMIT 1",
        )
        .bind(room_id)
        .bind(agent_id)
        .bind(after_id)
        .bind(prompt)
        .fetch_optional(self.pool())
        .await?)
    }

    pub async fn list_by_room(&self, room_id: i64) -> AppResult<Vec<AgentRun>> {
        let rows = sqlx::query_as::<_, RunRow>(&format!(
            "SELECT {RUN_COLUMNS} FROM agent_runs WHERE room_id = ? ORDER BY id"
        ))
        .bind(room_id)
        .fetch_all(self.pool())
        .await?;
        rows.into_iter().map(map_run_row).collect()
    }

    /// 房间最近运行：按创建时间倒序，供运行详情面板展示。
    pub async fn list_recent_by_room(
        &self,
        room_id: i64,
        limit: i64,
    ) -> AppResult<Vec<AgentRun>> {
        let rows = sqlx::query_as::<_, RunRow>(&format!(
            "SELECT {RUN_COLUMNS} FROM agent_runs
              WHERE room_id = ?
              ORDER BY created_at DESC, id DESC
              LIMIT ?"
        ))
        .bind(room_id)
        .bind(limit)
        .fetch_all(self.pool())
        .await?;
        rows.into_iter().map(map_run_row).collect()
    }

    /// 该智能体最近一次带完整检查点的运行；供交接摘要的文件段使用。
    pub async fn latest_with_checkpoints(
        &self,
        room_id: i64,
        agent_id: i64,
    ) -> AppResult<Option<AgentRun>> {
        let row = sqlx::query_as::<_, RunRow>(&format!(
            "SELECT {RUN_COLUMNS} FROM agent_runs
              WHERE room_id = ? AND agent_id = ?
                AND checkpoint_before IS NOT NULL AND checkpoint_after IS NOT NULL
              ORDER BY id DESC
              LIMIT 1"
        ))
        .bind(room_id)
        .bind(agent_id)
        .fetch_optional(self.pool())
        .await?;
        row.map(map_run_row).transpose()
    }

    pub async fn list_by_task(&self, task_id: i64) -> AppResult<Vec<AgentRun>> {
        let rows = sqlx::query_as::<_, RunRow>(&format!(
            "SELECT {RUN_COLUMNS} FROM agent_runs WHERE task_id = ? ORDER BY id"
        ))
        .bind(task_id)
        .fetch_all(self.pool())
        .await?;
        rows.into_iter().map(map_run_row).collect()
    }

    pub async fn list_by_status(&self, status: RunStatus) -> AppResult<Vec<AgentRun>> {
        let rows = sqlx::query_as::<_, RunRow>(&format!(
            "SELECT {RUN_COLUMNS} FROM agent_runs WHERE status = ? ORDER BY id"
        ))
        .bind(status.as_str())
        .fetch_all(self.pool())
        .await?;
        rows.into_iter().map(map_run_row).collect()
    }

    /// 结束运行并记录终态时间；未传入的 result/error 保持原值。
    pub async fn finish(
        &self,
        id: i64,
        input: FinishRunInput,
    ) -> AppResult<Option<AgentRun>> {
        let Some(existing) = self.get_by_id(id).await? else {
            return Ok(None);
        };

        let finished_at = now_ms();
        let result = input.result.or(existing.result.clone());
        let error = input.error.or(existing.error.clone());
        let attempts_json = serde_json::to_string(&input.model_attempts)
            .map_err(|error| AppError::internal(format!("模型尝试链序列化失败：{error}")))?;

        sqlx::query(
            "UPDATE agent_runs
                SET status = ?, result = ?, error = ?, failure_kind = ?,
                    model_attempts_json = ?, finished_at = ?
              WHERE id = ?",
        )
        .bind(input.status.as_str())
        .bind(&result)
        .bind(&error)
        .bind(input.failure_kind.map(RunFailureKind::as_str))
        .bind(attempts_json)
        .bind(finished_at)
        .bind(id)
        .execute(self.pool())
        .await?;

        Ok(Some(AgentRun {
            status: input.status,
            result,
            error,
            failure_kind: input.failure_kind,
            model_attempts: input.model_attempts,
            finished_at: Some(finished_at),
            ..existing
        }))
    }
}

#[derive(sqlx::FromRow)]
struct RunRow {
    id: i64,
    room_id: i64,
    agent_id: i64,
    task_id: Option<i64>,
    status: String,
    prompt: String,
    result: Option<String>,
    error: Option<String>,
    failure_kind: Option<String>,
    token_count: Option<i64>,
    context_size: Option<i64>,
    model_id: Option<String>,
    model_price_micros: Option<i64>,
    model_attempts_json: Option<String>,
    harness_session_id: Option<String>,
    created_at: i64,
    finished_at: Option<i64>,
    checkpoint_before: Option<String>,
    checkpoint_after: Option<String>,
    checkpoint_workspace: Option<String>,
}

fn map_run_row(row: RunRow) -> AppResult<AgentRun> {
    let status = RunStatus::parse(&row.status)
        .ok_or_else(|| AppError::internal(format!("agent_runs.status 非法：{}", row.status)))?;
    let model_attempts = match row.model_attempts_json.as_deref() {
        None => Vec::new(),
        Some(raw) => serde_json::from_str::<Vec<ModelAttempt>>(raw).map_err(|error| {
            AppError::internal(format!("agent_runs.model_attempts_json 非法：{error}"))
        })?,
    };
    Ok(AgentRun {
        id: row.id,
        room_id: row.room_id,
        agent_id: row.agent_id,
        task_id: row.task_id,
        status,
        prompt: row.prompt,
        result: row.result,
        error: row.error,
        failure_kind: row
            .failure_kind
            .as_deref()
            .and_then(RunFailureKind::parse),
        token_count: row.token_count,
        context_size: row.context_size,
        model_id: row.model_id,
        model_price_micros: row.model_price_micros,
        model_attempts,
        harness_session_id: row.harness_session_id,
        created_at: row.created_at,
        finished_at: row.finished_at,
        checkpoint_before: row.checkpoint_before,
        checkpoint_after: row.checkpoint_after,
        checkpoint_workspace: row.checkpoint_workspace,
        silent: false,
    })
}
