//! 工作流触发器凭据与投递记录访问层。

use sqlx::SqlitePool;

use crate::db::Db;
use crate::domain::now_ms;
use crate::domain::workflow::WorkflowTrigger;
use crate::error::AppResult;

const TRIGGER_COLUMNS: &str =
    "id, workflow_name, version, room_id, name, created_at, last_triggered_at, callback_url";

/// 回调配置（含明文签名密钥）；只供回调服务内部读取。
#[derive(Debug, Clone)]
pub struct TriggerCallback {
    pub room_id: i64,
    pub url: String,
    pub secret: String,
}
/// 占位超过该时长仍未写回 run_id，视为进程中断留下的陈旧占位。
pub const TRIGGER_DELIVERY_STALE_MS: i64 = 120_000;

/// `claim_delivery` 的结果：占位成功、已完成的重复投递，或同一投递仍在处理。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TriggerDeliveryClaim {
    Claimed,
    Duplicate(i64),
    InFlight,
}

#[derive(Debug, Clone)]
pub struct WorkflowTriggerStore {
    db: Db,
}

impl WorkflowTriggerStore {
    pub fn new(db: Db) -> Self {
        Self { db }
    }

    fn pool(&self) -> &SqlitePool {
        self.db.pool()
    }

    pub async fn create(
        &self,
        workflow_name: &str,
        version: i64,
        room_id: i64,
        name: &str,
        token_hash: &str,
        callback_url: Option<&str>,
        callback_secret: Option<&str>,
    ) -> AppResult<WorkflowTrigger> {
        let created_at = now_ms();
        let result = sqlx::query(
            "INSERT INTO workflow_triggers
                (workflow_name, version, room_id, name, token_hash, created_at,
                 callback_url, callback_secret)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(workflow_name)
        .bind(version)
        .bind(room_id)
        .bind(name)
        .bind(token_hash)
        .bind(created_at)
        .bind(callback_url)
        .bind(callback_secret)
        .execute(self.pool())
        .await?;
        Ok(WorkflowTrigger {
            id: result.last_insert_rowid(),
            workflow_name: workflow_name.to_string(),
            version,
            room_id,
            name: name.to_string(),
            created_at,
            last_triggered_at: None,
            callback_url: callback_url.map(str::to_string),
        })
    }

    /// 终态回调配置；未配置回调时返回 None。
    pub async fn callback_config(&self, id: i64) -> AppResult<Option<TriggerCallback>> {
        let row: Option<(i64, Option<String>, Option<String>)> = sqlx::query_as(
            "SELECT room_id, callback_url, callback_secret FROM workflow_triggers WHERE id = ?",
        )
        .bind(id)
        .fetch_optional(self.pool())
        .await?;
        Ok(row.and_then(|(room_id, url, secret)| {
            Some(TriggerCallback {
                room_id,
                url: url?,
                secret: secret?,
            })
        }))
    }

    pub async fn list_by_room(&self, room_id: i64) -> AppResult<Vec<WorkflowTrigger>> {
        let rows = sqlx::query_as::<_, TriggerRow>(&format!(
            "SELECT {TRIGGER_COLUMNS} FROM workflow_triggers WHERE room_id = ? ORDER BY id"
        ))
        .bind(room_id)
        .fetch_all(self.pool())
        .await?;
        Ok(rows.into_iter().map(map_row).collect())
    }

    pub async fn get_by_id(&self, id: i64) -> AppResult<Option<WorkflowTrigger>> {
        let row = sqlx::query_as::<_, TriggerRow>(&format!(
            "SELECT {TRIGGER_COLUMNS} FROM workflow_triggers WHERE id = ?"
        ))
        .bind(id)
        .fetch_optional(self.pool())
        .await?;
        Ok(row.map(map_row))
    }

    pub async fn find_by_token_hash(&self, token_hash: &str) -> AppResult<Option<WorkflowTrigger>> {
        let row = sqlx::query_as::<_, TriggerRow>(&format!(
            "SELECT {TRIGGER_COLUMNS} FROM workflow_triggers WHERE token_hash = ?"
        ))
        .bind(token_hash)
        .fetch_optional(self.pool())
        .await?;
        Ok(row.map(map_row))
    }

    pub async fn remove(&self, id: i64) -> AppResult<bool> {
        let result = sqlx::query("DELETE FROM workflow_triggers WHERE id = ?")
            .bind(id)
            .execute(self.pool())
            .await?;
        Ok(result.rows_affected() > 0)
    }

    pub async fn touch(&self, id: i64) -> AppResult<()> {
        sqlx::query("UPDATE workflow_triggers SET last_triggered_at = ? WHERE id = ?")
            .bind(now_ms())
            .bind(id)
            .execute(self.pool())
            .await?;
        Ok(())
    }

    /// 用唯一约束占位投递；陈旧占位按行 id 回收后重新占位。
    pub async fn claim_delivery(
        &self,
        trigger_id: i64,
        delivery_id: &str,
    ) -> AppResult<TriggerDeliveryClaim> {
        let now = now_ms();
        if self.insert_delivery(trigger_id, delivery_id, now).await? {
            return Ok(TriggerDeliveryClaim::Claimed);
        }
        match self.delivery_state(trigger_id, delivery_id).await? {
            Some((_, Some(run_id), _)) => Ok(TriggerDeliveryClaim::Duplicate(run_id)),
            Some((id, None, created_at))
                if now.saturating_sub(created_at) >= TRIGGER_DELIVERY_STALE_MS =>
            {
                self.reclaim_delivery(id, trigger_id, delivery_id, now).await
            }
            _ => Ok(TriggerDeliveryClaim::InFlight),
        }
    }

    async fn insert_delivery(
        &self,
        trigger_id: i64,
        delivery_id: &str,
        created_at: i64,
    ) -> AppResult<bool> {
        let result = sqlx::query(
            "INSERT OR IGNORE INTO workflow_trigger_deliveries
                (trigger_id, delivery_id, created_at) VALUES (?, ?, ?)",
        )
        .bind(trigger_id)
        .bind(delivery_id)
        .bind(created_at)
        .execute(self.pool())
        .await?;
        Ok(result.rows_affected() == 1)
    }

    async fn delivery_state(
        &self,
        trigger_id: i64,
        delivery_id: &str,
    ) -> AppResult<Option<(i64, Option<i64>, i64)>> {
        let row: Option<(i64, Option<i64>, i64)> = sqlx::query_as(
            "SELECT id, run_id, created_at FROM workflow_trigger_deliveries
              WHERE trigger_id = ? AND delivery_id = ?",
        )
        .bind(trigger_id)
        .bind(delivery_id)
        .fetch_optional(self.pool())
        .await?;
        Ok(row)
    }

    async fn reclaim_delivery(
        &self,
        row_id: i64,
        trigger_id: i64,
        delivery_id: &str,
        now: i64,
    ) -> AppResult<TriggerDeliveryClaim> {
        let deleted = sqlx::query(
            "DELETE FROM workflow_trigger_deliveries WHERE id = ? AND run_id IS NULL",
        )
        .bind(row_id)
        .execute(self.pool())
        .await?;
        if deleted.rows_affected() == 1
            && self.insert_delivery(trigger_id, delivery_id, now).await?
        {
            return Ok(TriggerDeliveryClaim::Claimed);
        }
        match self.delivery_state(trigger_id, delivery_id).await? {
            Some((_, Some(run_id), _)) => Ok(TriggerDeliveryClaim::Duplicate(run_id)),
            _ => Ok(TriggerDeliveryClaim::InFlight),
        }
    }

    pub async fn complete_delivery(
        &self,
        trigger_id: i64,
        delivery_id: &str,
        run_id: i64,
    ) -> AppResult<()> {
        sqlx::query(
            "UPDATE workflow_trigger_deliveries SET run_id = ?
              WHERE trigger_id = ? AND delivery_id = ?",
        )
        .bind(run_id)
        .bind(trigger_id)
        .bind(delivery_id)
        .execute(self.pool())
        .await?;
        Ok(())
    }

    pub async fn release_delivery(&self, trigger_id: i64, delivery_id: &str) -> AppResult<()> {
        sqlx::query(
            "DELETE FROM workflow_trigger_deliveries
              WHERE trigger_id = ? AND delivery_id = ? AND run_id IS NULL",
        )
        .bind(trigger_id)
        .bind(delivery_id)
        .execute(self.pool())
        .await?;
        Ok(())
    }
}

#[derive(sqlx::FromRow)]
struct TriggerRow {
    id: i64,
    workflow_name: String,
    version: i64,
    room_id: i64,
    name: String,
    created_at: i64,
    last_triggered_at: Option<i64>,
    callback_url: Option<String>,
}

fn map_row(row: TriggerRow) -> WorkflowTrigger {
    WorkflowTrigger {
        id: row.id,
        workflow_name: row.workflow_name,
        version: row.version,
        room_id: row.room_id,
        name: row.name,
        created_at: row.created_at,
        last_triggered_at: row.last_triggered_at,
        callback_url: row.callback_url,
    }
}
