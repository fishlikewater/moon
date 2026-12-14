//! 房间 webhook 凭据与投递记录访问层。

use sqlx::SqlitePool;

use crate::db::Db;
use crate::domain::now_ms;
use crate::domain::webhook::RoomWebhook;
use crate::error::AppResult;

const WEBHOOK_COLUMNS: &str =
    "id, room_id, name, created_at, last_triggered_at, callback_url";

/// 回调配置（含明文签名密钥）；只供回调服务内部读取。
#[derive(Debug, Clone)]
pub struct WebhookCallback {
    pub room_id: i64,
    pub url: String,
    pub secret: String,
}
/// 占位超过该时长仍未写回 task_id，视为进程中断留下的陈旧占位。
pub const DELIVERY_STALE_MS: i64 = 120_000;

/// `claim_delivery` 的结果：占位成功、已完成的重复投递，或同一投递仍在处理。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeliveryClaim {
    Claimed,
    Duplicate(i64),
    InFlight,
}

#[derive(Debug, Clone)]
pub struct WebhookStore {
    db: Db,
}

impl WebhookStore {
    pub fn new(db: Db) -> Self {
        Self { db }
    }

    fn pool(&self) -> &SqlitePool {
        self.db.pool()
    }

    /// 记录凭据；调用方生成明文 token，这里只收哈希。
    pub async fn create(
        &self,
        room_id: i64,
        name: &str,
        token_hash: &str,
        callback_url: Option<&str>,
        callback_secret: Option<&str>,
    ) -> AppResult<RoomWebhook> {
        let created_at = now_ms();
        let result = sqlx::query(
            "INSERT INTO room_webhooks
               (room_id, name, token_hash, created_at, callback_url, callback_secret)
             VALUES (?, ?, ?, ?, ?, ?)",
        )
        .bind(room_id)
        .bind(name)
        .bind(token_hash)
        .bind(created_at)
        .bind(callback_url)
        .bind(callback_secret)
        .execute(self.pool())
        .await?;
        Ok(RoomWebhook {
            id: result.last_insert_rowid(),
            room_id,
            name: name.to_string(),
            created_at,
            last_triggered_at: None,
            callback_url: callback_url.map(str::to_string),
        })
    }

    /// 终态回调配置；未配置回调时返回 None。
    pub async fn callback_config(&self, id: i64) -> AppResult<Option<WebhookCallback>> {
        let row: Option<(i64, Option<String>, Option<String>)> = sqlx::query_as(
            "SELECT room_id, callback_url, callback_secret FROM room_webhooks WHERE id = ?",
        )
        .bind(id)
        .fetch_optional(self.pool())
        .await?;
        Ok(row.and_then(|(room_id, url, secret)| {
            Some(WebhookCallback {
                room_id,
                url: url?,
                secret: secret?,
            })
        }))
    }

    pub async fn list_by_room(&self, room_id: i64) -> AppResult<Vec<RoomWebhook>> {
        let rows = sqlx::query_as::<_, WebhookRow>(&format!(
            "SELECT {WEBHOOK_COLUMNS} FROM room_webhooks WHERE room_id = ? ORDER BY id"
        ))
        .bind(room_id)
        .fetch_all(self.pool())
        .await?;
        Ok(rows.into_iter().map(map_row).collect())
    }

    pub async fn get_by_id(&self, id: i64) -> AppResult<Option<RoomWebhook>> {
        let row = sqlx::query_as::<_, WebhookRow>(&format!(
            "SELECT {WEBHOOK_COLUMNS} FROM room_webhooks WHERE id = ?"
        ))
        .bind(id)
        .fetch_optional(self.pool())
        .await?;
        Ok(row.map(map_row))
    }

    /// 按 token 哈希查凭据；房间删除时行已级联删除，因此无需再查房间。
    pub async fn find_by_token_hash(&self, token_hash: &str) -> AppResult<Option<RoomWebhook>> {
        let row = sqlx::query_as::<_, WebhookRow>(&format!(
            "SELECT {WEBHOOK_COLUMNS} FROM room_webhooks WHERE token_hash = ?"
        ))
        .bind(token_hash)
        .fetch_optional(self.pool())
        .await?;
        Ok(row.map(map_row))
    }

    pub async fn remove(&self, id: i64) -> AppResult<bool> {
        let result = sqlx::query("DELETE FROM room_webhooks WHERE id = ?")
            .bind(id)
            .execute(self.pool())
            .await?;
        Ok(result.rows_affected() > 0)
    }

    pub async fn touch(&self, id: i64) -> AppResult<()> {
        sqlx::query("UPDATE room_webhooks SET last_triggered_at = ? WHERE id = ?")
            .bind(now_ms())
            .bind(id)
            .execute(self.pool())
            .await?;
        Ok(())
    }

    /// 用唯一约束占位投递：插入成功表示本次负责处理；冲突时按已完成的
    /// task_id 返回重复，或返回「仍在处理」避免并发重复创建任务。
    ///
    /// 进程在占位后崩溃会让 `task_id` 永远为 NULL。占位超过
    /// [`DELIVERY_STALE_MS`] 视为陈旧并允许重新占位，避免同一投递永久 409。
    pub async fn claim_delivery(
        &self,
        webhook_id: i64,
        delivery_id: &str,
    ) -> AppResult<DeliveryClaim> {
        let now = now_ms();
        if self
            .insert_delivery(webhook_id, delivery_id, now)
            .await?
        {
            return Ok(DeliveryClaim::Claimed);
        }
        match self.delivery_state(webhook_id, delivery_id).await? {
            Some((_, Some(task_id), _)) => Ok(DeliveryClaim::Duplicate(task_id)),
            Some((id, None, created_at)) if now.saturating_sub(created_at) >= DELIVERY_STALE_MS => {
                self.reclaim_delivery(id, webhook_id, delivery_id, now).await
            }
            _ => Ok(DeliveryClaim::InFlight),
        }
    }

    async fn insert_delivery(
        &self,
        webhook_id: i64,
        delivery_id: &str,
        created_at: i64,
    ) -> AppResult<bool> {
        let result = sqlx::query(
            "INSERT OR IGNORE INTO webhook_deliveries (webhook_id, delivery_id, created_at)
             VALUES (?, ?, ?)",
        )
        .bind(webhook_id)
        .bind(delivery_id)
        .bind(created_at)
        .execute(self.pool())
        .await?;
        Ok(result.rows_affected() == 1)
    }

    /// 返回占位行的 id、task_id 与创建时间；行不存在时为 None。
    async fn delivery_state(
        &self,
        webhook_id: i64,
        delivery_id: &str,
    ) -> AppResult<Option<(i64, Option<i64>, i64)>> {
        let row: Option<(i64, Option<i64>, i64)> = sqlx::query_as(
            "SELECT id, task_id, created_at FROM webhook_deliveries
              WHERE webhook_id = ? AND delivery_id = ?",
        )
        .bind(webhook_id)
        .bind(delivery_id)
        .fetch_optional(self.pool())
        .await?;
        Ok(row)
    }

    /// 删掉确认陈旧的那一行（按 id，避免误删并发写入的新占位），再重新占位。
    async fn reclaim_delivery(
        &self,
        row_id: i64,
        webhook_id: i64,
        delivery_id: &str,
        now: i64,
    ) -> AppResult<DeliveryClaim> {
        let deleted = sqlx::query(
            "DELETE FROM webhook_deliveries WHERE id = ? AND task_id IS NULL",
        )
        .bind(row_id)
        .execute(self.pool())
        .await?;
        if deleted.rows_affected() == 1
            && self.insert_delivery(webhook_id, delivery_id, now).await?
        {
            return Ok(DeliveryClaim::Claimed);
        }
        match self.delivery_state(webhook_id, delivery_id).await? {
            Some((_, Some(task_id), _)) => Ok(DeliveryClaim::Duplicate(task_id)),
            _ => Ok(DeliveryClaim::InFlight),
        }
    }

    /// 任务创建并激活后写回 task_id，后续同 delivery 直接返回该任务。
    pub async fn complete_delivery(
        &self,
        webhook_id: i64,
        delivery_id: &str,
        task_id: i64,
    ) -> AppResult<()> {
        sqlx::query(
            "UPDATE webhook_deliveries SET task_id = ?
              WHERE webhook_id = ? AND delivery_id = ?",
        )
        .bind(task_id)
        .bind(webhook_id)
        .bind(delivery_id)
        .execute(self.pool())
        .await?;
        Ok(())
    }

    /// 占位后创建/激活失败时释放，允许同一 delivery 重试。
    pub async fn release_delivery(&self, webhook_id: i64, delivery_id: &str) -> AppResult<()> {
        sqlx::query(
            "DELETE FROM webhook_deliveries
              WHERE webhook_id = ? AND delivery_id = ? AND task_id IS NULL",
        )
        .bind(webhook_id)
        .bind(delivery_id)
        .execute(self.pool())
        .await?;
        Ok(())
    }
}

#[derive(sqlx::FromRow)]
struct WebhookRow {
    id: i64,
    room_id: i64,
    name: String,
    created_at: i64,
    last_triggered_at: Option<i64>,
    callback_url: Option<String>,
}

fn map_row(row: WebhookRow) -> RoomWebhook {
    RoomWebhook {
        id: row.id,
        room_id: row.room_id,
        name: row.name,
        created_at: row.created_at,
        last_triggered_at: row.last_triggered_at,
        callback_url: row.callback_url,
    }
}
