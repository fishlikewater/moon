//! 收件箱覆盖状态：只记录 `done` / `snoozed`，不复制源数据。
//!
//! 源项（交互、运行、未读）仍由各自的 store 派生；本层只回答「该项被
//! 用户完成或稍后处理了吗」。`snoozed` 到期后由 service 按时间判断回到
//! 原分区，本层不做定时清理。

use sqlx::SqlitePool;

use crate::db::Db;
use crate::domain::now_ms;
use crate::error::AppResult;

pub const INBOX_STATUS_DONE: &str = "done";
pub const INBOX_STATUS_SNOOZED: &str = "snoozed";

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct InboxStateRow {
    pub item_key: String,
    pub status: String,
    pub snoozed_until: Option<i64>,
    pub updated_at: i64,
}

#[derive(Debug, Clone)]
pub struct InboxStateStore {
    db: Db,
}

impl InboxStateStore {
    pub fn new(db: Db) -> Self {
        Self { db }
    }

    fn pool(&self) -> &SqlitePool {
        self.db.pool()
    }

    pub async fn get(&self, item_key: &str) -> AppResult<Option<InboxStateRow>> {
        Ok(sqlx::query_as::<_, InboxStateRow>(
            "SELECT item_key, status, snoozed_until, updated_at
               FROM inbox_state
              WHERE item_key = ?",
        )
        .bind(item_key)
        .fetch_optional(self.pool())
        .await?)
    }

    /// 全部覆盖状态；收件箱派生一次取回，避免逐项查询。
    pub async fn list_all(&self) -> AppResult<Vec<InboxStateRow>> {
        Ok(sqlx::query_as::<_, InboxStateRow>(
            "SELECT item_key, status, snoozed_until, updated_at
               FROM inbox_state
              ORDER BY item_key",
        )
        .fetch_all(self.pool())
        .await?)
    }

    /// 标记完成；覆盖已有 snooze。
    pub async fn set_done(&self, item_key: &str) -> AppResult<InboxStateRow> {
        sqlx::query(
            "INSERT INTO inbox_state (item_key, status, snoozed_until, updated_at)
             VALUES (?, 'done', NULL, ?)
             ON CONFLICT(item_key) DO UPDATE SET
               status = 'done',
               snoozed_until = NULL,
               updated_at = excluded.updated_at",
        )
        .bind(item_key)
        .bind(now_ms())
        .execute(self.pool())
        .await?;
        self.require_row(item_key).await
    }

    /// 稍后处理；覆盖已有 done。
    pub async fn set_snoozed(
        &self,
        item_key: &str,
        snoozed_until: i64,
    ) -> AppResult<InboxStateRow> {
        sqlx::query(
            "INSERT INTO inbox_state (item_key, status, snoozed_until, updated_at)
             VALUES (?, 'snoozed', ?, ?)
             ON CONFLICT(item_key) DO UPDATE SET
               status = 'snoozed',
               snoozed_until = excluded.snoozed_until,
               updated_at = excluded.updated_at",
        )
        .bind(item_key)
        .bind(snoozed_until)
        .bind(now_ms())
        .execute(self.pool())
        .await?;
        self.require_row(item_key).await
    }

    async fn require_row(&self, item_key: &str) -> AppResult<InboxStateRow> {
        self.get(item_key)
            .await?
            .ok_or_else(|| crate::error::AppError::internal("收件箱状态写入后回读失败"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn store() -> InboxStateStore {
        let db = Db::open_in_memory().await.expect("in-memory db");
        InboxStateStore::new(db)
    }

    #[tokio::test]
    async fn done_and_snooze_overwrite_each_other() {
        let store = store().await;
        let done = store.set_done("interaction:1").await.expect("done");
        assert_eq!(done.status, INBOX_STATUS_DONE);
        assert_eq!(done.snoozed_until, None);

        let snoozed = store
            .set_snoozed("interaction:1", 1_700_000_000_000)
            .await
            .expect("snooze");
        assert_eq!(snoozed.status, INBOX_STATUS_SNOOZED);
        assert_eq!(snoozed.snoozed_until, Some(1_700_000_000_000));

        let done_again = store.set_done("interaction:1").await.expect("done again");
        assert_eq!(done_again.status, INBOX_STATUS_DONE);
        assert_eq!(done_again.snoozed_until, None, "done 必须清空稍后时间");
    }

    #[tokio::test]
    async fn repeated_writes_are_idempotent_and_listed() {
        let store = store().await;
        store.set_done("run:1:failed").await.expect("first");
        let second = store.set_done("run:1:failed").await.expect("second");
        assert_eq!(second.status, INBOX_STATUS_DONE);

        store
            .set_snoozed("room:2:unread", 42)
            .await
            .expect("snooze");
        let rows = store.list_all().await.expect("list");
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].item_key, "room:2:unread");
        assert_eq!(rows[1].item_key, "run:1:failed");
    }
}
