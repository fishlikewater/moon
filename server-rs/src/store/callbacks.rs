//! 终态回调投递记录访问层。
//!
//! 投递是不可变事件的一次复制：入队时冻结 URL、密钥与载荷；重试只更新
//! 状态与退避时间。签名密钥不参与序列化。

use serde::Serialize;
use serde_json::Value;
use sqlx::SqlitePool;

use crate::db::Db;
use crate::domain::now_ms;
use crate::error::AppResult;

/// 单批取出的到期投递上限。
pub const CALLBACK_BATCH_LIMIT: i64 = 20;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CallbackDelivery {
    pub id: i64,
    pub room_id: i64,
    pub hook_kind: String,
    pub hook_id: i64,
    pub target_kind: String,
    pub target_id: i64,
    pub url: String,
    /// 签名密钥；仅服务内部使用，任何响应都不包含。
    #[serde(skip_serializing)]
    pub secret: String,
    pub payload: Value,
    pub status: String,
    pub attempts: i64,
    pub next_at: i64,
    pub last_error: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone)]
pub struct CreateCallbackInput {
    pub room_id: i64,
    pub hook_kind: String,
    pub hook_id: i64,
    pub target_kind: String,
    pub target_id: i64,
    pub url: String,
    pub secret: String,
    pub payload: Value,
}

#[derive(Debug, Clone)]
pub struct CallbackStore {
    db: Db,
}

impl CallbackStore {
    pub fn new(db: Db) -> Self {
        Self { db }
    }

    fn pool(&self) -> &SqlitePool {
        self.db.pool()
    }

    /// 入队即到期：`next_at` 取当前时间，首轮循环立即尝试。
    pub async fn enqueue(&self, input: CreateCallbackInput) -> AppResult<CallbackDelivery> {
        let now = now_ms();
        let payload_json = serde_json::to_string(&input.payload)?;
        let result = sqlx::query(
            "INSERT INTO callback_deliveries
               (room_id, hook_kind, hook_id, target_kind, target_id, url, secret,
                payload_json, status, attempts, next_at, created_at, updated_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, 'pending', 0, ?, ?, ?)",
        )
        .bind(input.room_id)
        .bind(&input.hook_kind)
        .bind(input.hook_id)
        .bind(&input.target_kind)
        .bind(input.target_id)
        .bind(&input.url)
        .bind(&input.secret)
        .bind(payload_json)
        .bind(now)
        .bind(now)
        .bind(now)
        .execute(self.pool())
        .await?;
        self.get_by_id(result.last_insert_rowid())
            .await?
            .ok_or_else(|| crate::error::AppError::constraint("回调投递写入后读取失败"))
    }

    pub async fn get_by_id(&self, id: i64) -> AppResult<Option<CallbackDelivery>> {
        let row = sqlx::query_as::<_, DeliveryRow>(
            "SELECT id, room_id, hook_kind, hook_id, target_kind, target_id, url, secret,
                    payload_json, status, attempts, next_at, last_error, created_at, updated_at
               FROM callback_deliveries WHERE id = ?",
        )
        .bind(id)
        .fetch_optional(self.pool())
        .await?;
        Ok(row.and_then(map_row))
    }

    pub async fn due(&self, now: i64) -> AppResult<Vec<CallbackDelivery>> {
        let rows = sqlx::query_as::<_, DeliveryRow>(
            "SELECT id, room_id, hook_kind, hook_id, target_kind, target_id, url, secret,
                    payload_json, status, attempts, next_at, last_error, created_at, updated_at
               FROM callback_deliveries
              WHERE status = 'pending' AND next_at <= ?
              ORDER BY next_at, id LIMIT ?",
        )
        .bind(now)
        .bind(CALLBACK_BATCH_LIMIT)
        .fetch_all(self.pool())
        .await?;
        Ok(rows.into_iter().filter_map(map_row).collect())
    }

    /// 条件认领：只有仍待发送且已到期才能拿到执行权。
    pub async fn claim(&self, id: i64, now: i64) -> AppResult<bool> {
        let result = sqlx::query(
            "UPDATE callback_deliveries SET updated_at = ?
              WHERE id = ? AND status = 'pending' AND next_at <= ?",
        )
        .bind(now)
        .bind(id)
        .bind(now)
        .execute(self.pool())
        .await?;
        Ok(result.rows_affected() == 1)
    }

    pub async fn mark_sent(&self, id: i64, attempts: i64) -> AppResult<()> {
        sqlx::query(
            "UPDATE callback_deliveries
                SET status = 'sent', attempts = ?, last_error = NULL, updated_at = ?
              WHERE id = ?",
        )
        .bind(attempts)
        .bind(now_ms())
        .bind(id)
        .execute(self.pool())
        .await?;
        Ok(())
    }

    pub async fn schedule_retry(
        &self,
        id: i64,
        attempts: i64,
        next_at: i64,
        error: &str,
    ) -> AppResult<()> {
        sqlx::query(
            "UPDATE callback_deliveries
                SET attempts = ?, next_at = ?, last_error = ?, updated_at = ?
              WHERE id = ?",
        )
        .bind(attempts)
        .bind(next_at)
        .bind(error)
        .bind(now_ms())
        .bind(id)
        .execute(self.pool())
        .await?;
        Ok(())
    }

    pub async fn mark_failed(&self, id: i64, attempts: i64, error: &str) -> AppResult<()> {
        sqlx::query(
            "UPDATE callback_deliveries
                SET status = 'failed', attempts = ?, last_error = ?, updated_at = ?
              WHERE id = ?",
        )
        .bind(attempts)
        .bind(error)
        .bind(now_ms())
        .bind(id)
        .execute(self.pool())
        .await?;
        Ok(())
    }

    pub async fn list_by_room(&self, room_id: i64, limit: i64) -> AppResult<Vec<CallbackDelivery>> {
        let rows = sqlx::query_as::<_, DeliveryRow>(
            "SELECT id, room_id, hook_kind, hook_id, target_kind, target_id, url, secret,
                    payload_json, status, attempts, next_at, last_error, created_at, updated_at
               FROM callback_deliveries
              WHERE room_id = ? ORDER BY id DESC LIMIT ?",
        )
        .bind(room_id)
        .bind(limit)
        .fetch_all(self.pool())
        .await?;
        Ok(rows.into_iter().filter_map(map_row).collect())
    }
}

#[derive(Debug, sqlx::FromRow)]
struct DeliveryRow {
    id: i64,
    room_id: i64,
    hook_kind: String,
    hook_id: i64,
    target_kind: String,
    target_id: i64,
    url: String,
    secret: String,
    payload_json: String,
    status: String,
    attempts: i64,
    next_at: i64,
    last_error: Option<String>,
    created_at: i64,
    updated_at: i64,
}

fn map_row(row: DeliveryRow) -> Option<CallbackDelivery> {
    Some(CallbackDelivery {
        id: row.id,
        room_id: row.room_id,
        hook_kind: row.hook_kind,
        hook_id: row.hook_id,
        target_kind: row.target_kind,
        target_id: row.target_id,
        url: row.url,
        secret: row.secret,
        payload: serde_json::from_str(&row.payload_json).ok()?,
        status: row.status,
        attempts: row.attempts,
        next_at: row.next_at,
        last_error: row.last_error,
        created_at: row.created_at,
        updated_at: row.updated_at,
    })
}
