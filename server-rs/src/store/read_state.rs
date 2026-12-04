//! 房间读位：以消息 id 为权威，seq 只随同保存用于展示。
//!
//! 未读窗口与 `MessageStore::list_by_room` 保持一致：主线、未软删、
//! `id > history_start_message_id`；只统计 agent 的 reply。

use std::collections::{HashMap, HashSet};

use sqlx::SqlitePool;

use crate::db::Db;
use crate::domain::now_ms;
use crate::error::{AppError, AppResult};

/// 读位固定主体：本地用户。
pub const READ_STATE_PRINCIPAL: &str = "user";

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct ReadStateRow {
    pub room_id: i64,
    pub principal: String,
    pub last_read_seq: i64,
    pub last_read_message_id: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone)]
pub struct ReadStateStore {
    db: Db,
}

impl ReadStateStore {
    pub fn new(db: Db) -> Self {
        Self { db }
    }

    fn pool(&self) -> &SqlitePool {
        self.db.pool()
    }

    pub async fn get(
        &self,
        room_id: i64,
        principal: &str,
    ) -> AppResult<Option<ReadStateRow>> {
        let row = sqlx::query_as::<_, ReadStateRow>(
            "SELECT room_id, principal, last_read_seq, last_read_message_id, updated_at
               FROM room_read_state
              WHERE room_id = ? AND principal = ?",
        )
        .bind(room_id)
        .bind(principal)
        .fetch_optional(self.pool())
        .await?;
        Ok(row)
    }

    /// 单调推进读位；相同 message id 幂等，更小的水位不会回退。
    pub async fn advance(
        &self,
        room_id: i64,
        principal: &str,
        last_read_message_id: i64,
        last_read_seq: i64,
    ) -> AppResult<ReadStateRow> {
        sqlx::query(
            "INSERT INTO room_read_state
               (room_id, principal, last_read_seq, last_read_message_id, updated_at)
             VALUES (?, ?, ?, ?, ?)
             ON CONFLICT(room_id, principal) DO UPDATE SET
               last_read_seq = excluded.last_read_seq,
               last_read_message_id = excluded.last_read_message_id,
               updated_at = excluded.updated_at
             WHERE excluded.last_read_message_id > room_read_state.last_read_message_id",
        )
        .bind(room_id)
        .bind(principal)
        .bind(last_read_seq)
        .bind(last_read_message_id)
        .bind(now_ms())
        .execute(self.pool())
        .await?;
        self.get(room_id, principal)
            .await?
            .ok_or_else(|| AppError::internal("读位写入后回读失败"))
    }

    /// 未读计数：与 `list_by_room` 相同的可见窗口，只统计 agent 主线回复。
    pub async fn unread_count(
        &self,
        room_id: i64,
        last_read_message_id: i64,
    ) -> AppResult<i64> {
        Ok(sqlx::query_scalar(
            "SELECT COUNT(*) FROM messages
              WHERE room_id = ?
                AND id > ?
                AND sender_type = 'agent'
                AND kind = 'reply'
                AND thread_root_id IS NULL
                AND deleted_at IS NULL
                AND id > COALESCE(
                      (SELECT history_start_message_id FROM rooms WHERE id = ?), 0)",
        )
        .bind(room_id)
        .bind(last_read_message_id)
        .bind(room_id)
        .fetch_one(self.pool())
        .await?)
    }

    /// 全部房间读位；概览一次取回，避免按房间查询。
    pub async fn list(&self, principal: &str) -> AppResult<Vec<ReadStateRow>> {
        Ok(sqlx::query_as::<_, ReadStateRow>(
            "SELECT room_id, principal, last_read_seq, last_read_message_id, updated_at
               FROM room_read_state
              WHERE principal = ?
              ORDER BY room_id",
        )
        .bind(principal)
        .fetch_all(self.pool())
        .await?)
    }

    /// 各房间未读数：一次聚合查询，没有未读的房间计数为 0。
    pub async fn unread_counts(&self, principal: &str) -> AppResult<HashMap<i64, i64>> {
        let rows = sqlx::query_as::<_, (i64, i64)>(
            "SELECT r.id AS room_id, COUNT(m.id) AS unread
               FROM rooms r
               LEFT JOIN room_read_state s
                 ON s.room_id = r.id AND s.principal = ?
               LEFT JOIN messages m
                 ON m.room_id = r.id
                AND m.id > COALESCE(s.last_read_message_id, 0)
                AND m.sender_type = 'agent'
                AND m.kind = 'reply'
                AND m.thread_root_id IS NULL
                AND m.deleted_at IS NULL
                AND m.id > COALESCE(r.history_start_message_id, 0)
              GROUP BY r.id",
        )
        .bind(principal)
        .fetch_all(self.pool())
        .await?;
        Ok(rows.into_iter().collect())
    }

    /// 读位之后存在未软删失败消息的房间。
    pub async fn failed_rooms(&self, principal: &str) -> AppResult<HashSet<i64>> {
        let rows = sqlx::query_scalar::<_, i64>(
            "SELECT DISTINCT m.room_id
               FROM messages m
               LEFT JOIN room_read_state s
                 ON s.room_id = m.room_id AND s.principal = ?
              WHERE m.status = 'failed'
                AND m.deleted_at IS NULL
                AND m.id > COALESCE(s.last_read_message_id, 0)",
        )
        .bind(principal)
        .fetch_all(self.pool())
        .await?;
        Ok(rows.into_iter().collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn store() -> ReadStateStore {
        let db = Db::open_in_memory().await.expect("in-memory db");
        sqlx::raw_sql(
            "INSERT INTO agents (id, name, persona, harness, created_at)
             VALUES (1, '成员', '人设', 'fake', 1);
             INSERT INTO rooms (id, name, workspace_dir, created_at)
             VALUES (1, '读位房', 'E:/tmp/read-state', 1);",
        )
        .execute(db.pool())
        .await
        .expect("fixture");
        ReadStateStore::new(db)
    }

    async fn insert_message(
        store: &ReadStateStore,
        id: i64,
        seq: i64,
        sender_type: &str,
        kind: &str,
        thread_root_id: Option<i64>,
        deleted_at: Option<i64>,
    ) {
        sqlx::query(
            "INSERT INTO messages
               (id, room_id, seq, sender_type, sender_agent_id, status, kind,
                content, thread_root_id, deleted_at, created_at)
             VALUES (?, 1, ?, ?, 1, 'final', ?, '内容', ?, ?, 1)",
        )
        .bind(id)
        .bind(seq)
        .bind(sender_type)
        .bind(kind)
        .bind(thread_root_id)
        .bind(deleted_at)
        .execute(store.pool())
        .await
        .expect("message");
    }

    #[tokio::test]
    async fn advance_is_monotonic_and_idempotent() {
        let store = store().await;
        let first = store
            .advance(1, READ_STATE_PRINCIPAL, 10, 3)
            .await
            .expect("first");
        assert_eq!(first.last_read_message_id, 10);
        assert_eq!(first.last_read_seq, 3);

        let again = store
            .advance(1, READ_STATE_PRINCIPAL, 10, 3)
            .await
            .expect("idempotent");
        assert_eq!(again.updated_at, first.updated_at, "相同水位不刷新时间");

        let older = store
            .advance(1, READ_STATE_PRINCIPAL, 7, 2)
            .await
            .expect("older");
        assert_eq!(older.last_read_message_id, 10, "更小水位不回退");
        assert_eq!(older.last_read_seq, 3, "seq 跟随权威 id 不回退");
    }

    #[tokio::test]
    async fn unread_count_only_counts_visible_mainline_agent_replies() {
        let store = store().await;
        // id=10 是读位；之后的消息才进入未读窗口。
        insert_message(&store, 10, 1, "agent", "reply", None, None).await;
        insert_message(&store, 11, 2, "agent", "reply", None, None).await;
        insert_message(&store, 12, 3, "user", "reply", None, None).await;
        insert_message(&store, 13, 4, "agent", "progress", None, None).await;
        insert_message(&store, 14, 5, "agent", "reply", Some(10), None).await;
        insert_message(&store, 15, 6, "agent", "reply", None, Some(99)).await;
        insert_message(&store, 16, 7, "system", "reply", None, None).await;

        let unread = store
            .unread_count(1, 10)
            .await
            .expect("unread");
        assert_eq!(unread, 1, "只统计主线未软删的 agent reply");
    }

    #[tokio::test]
    async fn unread_count_uses_message_id_when_seq_reuses_after_cleanup() {
        let store = store().await;
        insert_message(&store, 9, 9, "agent", "reply", None, None).await;
        insert_message(&store, 10, 10, "agent", "reply", None, None).await;
        store
            .advance(1, READ_STATE_PRINCIPAL, 10, 10)
            .await
            .expect("read to 10");

        // 历史清理后 seq 从 2 重新计数，但新消息 id 仍大于读位。
        insert_message(&store, 21, 2, "agent", "reply", None, None).await;
        let unread = store
            .unread_count(1, 10)
            .await
            .expect("unread");
        assert_eq!(unread, 1, "seq 复用不得把新消息判成已读");
    }

    #[tokio::test]
    async fn unread_count_respects_history_start_watermark() {
        let store = store().await;
        sqlx::query("UPDATE rooms SET history_start_message_id = 20 WHERE id = 1")
            .execute(store.pool())
            .await
            .expect("watermark");
        insert_message(&store, 19, 1, "agent", "reply", None, None).await;
        insert_message(&store, 21, 2, "agent", "reply", None, None).await;

        let unread = store
            .unread_count(1, 0)
            .await
            .expect("unread");
        assert_eq!(unread, 1, "水位之前的历史不计未读");
    }
}
