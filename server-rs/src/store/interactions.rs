//! 交互（权限审批）持久化访问层。
//!
//! 运行期以 `InteractionHub` 的内存登记为权威；本层只负责跨端查询、
//! 重启恢复与无主重试所需的状态落盘。状态迁移一律使用
//! `WHERE status = 'pending'` 条件更新，先到者生效。

use sqlx::SqlitePool;

use crate::db::Db;
use crate::domain::interaction::{InteractionDecision, InteractionRequest, InteractionStatus};
use crate::domain::now_ms;
use crate::error::{AppError, AppResult};

const INTERACTION_COLUMNS: &str =
    "id, run_id, payload_json, status, decision_json, created_at, resolved_at";

/// 概览用的房间交互计数。
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct RoomInteractionCounts {
    pub room_id: i64,
    pub pending: i64,
    pub orphaned: i64,
}

/// 收件箱派生用的交互行：只带展示与分区需要的字段。
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct InteractionInboxRow {
    pub id: i64,
    pub room_id: i64,
    pub run_id: i64,
    pub agent_id: Option<i64>,
    pub kind: String,
    pub status: String,
    pub created_at: i64,
    pub resolved_at: Option<i64>,
}

#[derive(Debug, Clone, sqlx::FromRow)]
struct InteractionRow {
    id: i64,
    run_id: i64,
    payload_json: String,
    status: String,
    decision_json: Option<String>,
    created_at: i64,
    resolved_at: Option<i64>,
}

fn map_row(row: InteractionRow) -> AppResult<crate::domain::interaction::InteractionRecord> {
    let status = InteractionStatus::parse(&row.status)
        .ok_or_else(|| AppError::internal(format!("未知交互状态：{}", row.status)))?;
    let request: InteractionRequest = serde_json::from_str(&row.payload_json)?;
    let decision = row
        .decision_json
        .as_deref()
        .map(serde_json::from_str)
        .transpose()?;
    Ok(crate::domain::interaction::InteractionRecord {
        id: row.id,
        run_id: row.run_id,
        request,
        status,
        created_at: row.created_at,
        resolved_at: row.resolved_at,
        decision,
    })
}

#[derive(Debug, Clone)]
pub struct InteractionStore {
    db: Db,
}

impl InteractionStore {
    pub fn new(db: Db) -> Self {
        Self { db }
    }

    fn pool(&self) -> &SqlitePool {
        self.db.pool()
    }

    /// 登记（或幂等重置）一次 pending 交互，返回行 id。
    pub async fn insert_pending(
        &self,
        room_id: i64,
        run_id: i64,
        request: &InteractionRequest,
    ) -> AppResult<i64> {
        let payload = serde_json::to_string(request)?;
        sqlx::query(
            "INSERT INTO interactions
               (room_id, run_id, request_id, kind, payload_json, status,
                decision_json, created_at, resolved_at, expires_at)
             VALUES (?, ?, ?, ?, ?, 'pending', NULL, ?, NULL, ?)
             ON CONFLICT(run_id, request_id) DO UPDATE SET
               room_id = excluded.room_id,
               kind = excluded.kind,
               payload_json = excluded.payload_json,
               status = 'pending',
               decision_json = NULL,
               resolved_at = NULL,
               expires_at = excluded.expires_at",
        )
        .bind(room_id)
        .bind(run_id)
        .bind(&request.id)
        .bind(request.kind.as_str())
        .bind(payload)
        .bind(now_ms())
        .bind(request.expires_at)
        .execute(self.pool())
        .await?;
        Ok(sqlx::query_scalar(
            "SELECT id FROM interactions WHERE run_id = ? AND request_id = ?",
        )
        .bind(run_id)
        .bind(&request.id)
        .fetch_one(self.pool())
        .await?)
    }

    /// 把 pending 行迁移到终态；返回是否由本次调用完成迁移。
    pub async fn resolve_pending(
        &self,
        id: i64,
        status: InteractionStatus,
        decision: Option<&InteractionDecision>,
    ) -> AppResult<bool> {
        let decision_json = decision.map(serde_json::to_string).transpose()?;
        let result = sqlx::query(
            "UPDATE interactions
                SET status = ?, decision_json = ?, resolved_at = ?
              WHERE id = ? AND status = 'pending'",
        )
        .bind(status.as_str())
        .bind(decision_json)
        .bind(now_ms())
        .bind(id)
        .execute(self.pool())
        .await?;
        Ok(result.rows_affected() > 0)
    }

    /// 超时未答：把 pending 行标为 expired。
    pub async fn mark_expired(&self, id: i64) -> AppResult<bool> {
        self.resolve_pending(id, InteractionStatus::Expired, None)
            .await
    }

    /// 放弃无主/过期/取消的交互；pending 与已放弃行返回 false。
    pub async fn abandon(&self, id: i64) -> AppResult<bool> {
        let result = sqlx::query(
            "UPDATE interactions
                SET status = 'abandoned', resolved_at = ?
              WHERE id = ? AND status IN ('orphaned','expired','cancelled')",
        )
        .bind(now_ms())
        .bind(id)
        .execute(self.pool())
        .await?;
        Ok(result.rows_affected() > 0)
    }

    /// 运行结束：把该运行仍 pending 的行标为 orphaned，返回被改记录。
    pub async fn mark_orphaned(
        &self,
        room_id: i64,
        run_id: i64,
    ) -> AppResult<Vec<crate::domain::interaction::InteractionRecord>> {
        let rows = sqlx::query_as::<_, InteractionRow>(&format!(
            "SELECT {INTERACTION_COLUMNS} FROM interactions
              WHERE room_id = ? AND run_id = ? AND status = 'pending'
              ORDER BY id"
        ))
        .bind(room_id)
        .bind(run_id)
        .fetch_all(self.pool())
        .await?;

        let mut changed = Vec::new();
        for row in rows {
            let resolved_at = now_ms();
            let result = sqlx::query(
                "UPDATE interactions
                    SET status = 'orphaned', resolved_at = ?
                  WHERE id = ? AND status = 'pending'",
            )
            .bind(resolved_at)
            .bind(row.id)
            .execute(self.pool())
            .await?;
            if result.rows_affected() > 0 {
                let mut record = map_row(row)?;
                record.status = InteractionStatus::Orphaned;
                record.resolved_at = Some(resolved_at);
                changed.push(record);
            }
        }
        Ok(changed)
    }

    /// 进程启动恢复：把所有仍 pending 的行标为 orphaned，返回迁移行数。
    pub async fn mark_all_pending_orphaned(&self) -> AppResult<u64> {
        let result = sqlx::query(
            "UPDATE interactions
                SET status = 'orphaned', resolved_at = ?
              WHERE status = 'pending'",
        )
        .bind(now_ms())
        .execute(self.pool())
        .await?;
        Ok(result.rows_affected())
    }

    /// 按房间与状态列出记录；`created_at` 升序。
    pub async fn list(
        &self,
        room_id: i64,
        statuses: &[InteractionStatus],
    ) -> AppResult<Vec<crate::domain::interaction::InteractionRecord>> {
        if statuses.is_empty() {
            return Ok(Vec::new());
        }
        let placeholders = vec!["?"; statuses.len()].join(", ");
        let sql = format!(
            "SELECT {INTERACTION_COLUMNS} FROM interactions
              WHERE room_id = ? AND status IN ({placeholders})
              ORDER BY created_at ASC, id ASC"
        );
        let mut query = sqlx::query_as::<_, InteractionRow>(&sql).bind(room_id);
        for status in statuses {
            query = query.bind(status.as_str());
        }
        let rows = query.fetch_all(self.pool()).await?;
        rows.into_iter().map(map_row).collect()
    }

    /// 各房间待处理与无主交互计数；概览一次取回，避免逐房间查询。
    pub async fn counts_by_room(&self) -> AppResult<Vec<RoomInteractionCounts>> {
        Ok(sqlx::query_as::<_, RoomInteractionCounts>(
            "SELECT room_id,
                    SUM(CASE WHEN status = 'pending' THEN 1 ELSE 0 END) AS pending,
                    SUM(CASE WHEN status = 'orphaned' THEN 1 ELSE 0 END) AS orphaned
               FROM interactions
              WHERE status IN ('pending', 'orphaned')
              GROUP BY room_id",
        )
        .fetch_all(self.pool())
        .await?)
    }

    /// 跨房间待处理与无主交互；收件箱「需要你」按创建时间正序。
    pub async fn list_open(&self) -> AppResult<Vec<InteractionInboxRow>> {
        Ok(sqlx::query_as::<_, InteractionInboxRow>(
            "SELECT i.id, i.room_id, i.run_id, r.agent_id AS agent_id, i.kind,
                    i.status, i.created_at, i.resolved_at
               FROM interactions i
               LEFT JOIN agent_runs r ON r.id = i.run_id
              WHERE i.status IN ('pending', 'orphaned')
              ORDER BY i.created_at ASC, i.id ASC",
        )
        .fetch_all(self.pool())
        .await?)
    }

    /// 最近进入未答终态的交互；收件箱「已处理」按解决时间倒序。
    pub async fn list_terminal_recent(
        &self,
        limit: i64,
    ) -> AppResult<Vec<InteractionInboxRow>> {
        if limit <= 0 {
            return Ok(Vec::new());
        }
        Ok(sqlx::query_as::<_, InteractionInboxRow>(
            "SELECT i.id, i.room_id, i.run_id, r.agent_id AS agent_id, i.kind,
                    i.status, i.created_at, i.resolved_at
               FROM interactions i
               LEFT JOIN agent_runs r ON r.id = i.run_id
              WHERE i.status IN ('expired', 'cancelled', 'abandoned')
              ORDER BY COALESCE(i.resolved_at, i.created_at) DESC, i.id DESC
              LIMIT ?",
        )
        .bind(limit)
        .fetch_all(self.pool())
        .await?)
    }

    /// 按行 id 读取单条记录。
    pub async fn get(
        &self,
        id: i64,
    ) -> AppResult<Option<crate::domain::interaction::InteractionRecord>> {
        let row = sqlx::query_as::<_, InteractionRow>(&format!(
            "SELECT {INTERACTION_COLUMNS} FROM interactions WHERE id = ?"
        ))
        .bind(id)
        .fetch_optional(self.pool())
        .await?;
        row.map(map_row).transpose()
    }

    /// 按房间与行 id 读取；跨房间访问返回 `None`。
    pub async fn get_in_room(
        &self,
        room_id: i64,
        id: i64,
    ) -> AppResult<Option<crate::domain::interaction::InteractionRecord>> {
        let row = sqlx::query_as::<_, InteractionRow>(&format!(
            "SELECT {INTERACTION_COLUMNS} FROM interactions WHERE id = ? AND room_id = ?"
        ))
        .bind(id)
        .bind(room_id)
        .fetch_optional(self.pool())
        .await?;
        row.map(map_row).transpose()
    }

    /// 按运行与请求 id 读取；跨房间访问返回 `None`。
    ///
    /// 外部提问（`moon ask`）没有内存登记，只能按 `(room, run, request_id)`
    /// 定位，供回答与轮询使用。
    pub async fn get_by_request(
        &self,
        room_id: i64,
        run_id: i64,
        request_id: &str,
    ) -> AppResult<Option<crate::domain::interaction::InteractionRecord>> {
        let row = sqlx::query_as::<_, InteractionRow>(&format!(
            "SELECT {INTERACTION_COLUMNS} FROM interactions
              WHERE room_id = ? AND run_id = ? AND request_id = ?"
        ))
        .bind(room_id)
        .bind(run_id)
        .bind(request_id)
        .fetch_optional(self.pool())
        .await?;
        row.map(map_row).transpose()
    }

    /// 按运行与请求 id 条件迁移 pending 行；先到者生效。
    pub async fn resolve_pending_by_request(
        &self,
        room_id: i64,
        run_id: i64,
        request_id: &str,
        status: InteractionStatus,
        decision: Option<&InteractionDecision>,
    ) -> AppResult<bool> {
        let decision_json = decision.map(serde_json::to_string).transpose()?;
        let result = sqlx::query(
            "UPDATE interactions
                SET status = ?, decision_json = ?, resolved_at = ?
              WHERE room_id = ? AND run_id = ? AND request_id = ? AND status = 'pending'",
        )
        .bind(status.as_str())
        .bind(decision_json)
        .bind(now_ms())
        .bind(room_id)
        .bind(run_id)
        .bind(request_id)
        .execute(self.pool())
        .await?;
        Ok(result.rows_affected() > 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::interaction::{InteractionKind, InteractionOption};

    fn request(id: &str) -> InteractionRequest {
        InteractionRequest {
            id: id.to_string(),
            kind: InteractionKind::Permission,
            title: "Bash 请求授权".to_string(),
            detail: Some("需要运行 cargo test".to_string()),
            options: vec![InteractionOption {
                id: "allow".to_string(),
                label: "允许".to_string(),
                description: None,
                kind: "allow_once".to_string(),
            }],
            expires_at: now_ms() + 300_000,
        }
    }

    async fn store() -> InteractionStore {
        let db = Db::open_in_memory().await.expect("in-memory db");
        sqlx::raw_sql(
            "INSERT INTO agents (id, name, persona, harness, created_at)
             VALUES (1, '成员', '人设', 'fake', 1);
             INSERT INTO rooms (id, name, workspace_dir, created_at)
             VALUES (1, '房间', 'E:/tmp/room', 1);
             INSERT INTO agent_runs (id, room_id, agent_id, status, prompt, created_at)
             VALUES (1, 1, 1, 'running', '任务', 1);",
        )
        .execute(db.pool())
        .await
        .expect("fixture");
        InteractionStore::new(db)
    }

    #[tokio::test]
    async fn insert_pending_is_idempotent_per_run_request() {
        let store = store().await;
        let first = store
            .insert_pending(1, 1, &request("req-1"))
            .await
            .expect("insert");
        let again = store
            .insert_pending(1, 1, &request("req-1"))
            .await
            .expect("upsert");
        assert_eq!(first, again);
        let rows = store
            .list(1, &[InteractionStatus::Pending])
            .await
            .expect("list");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].status, InteractionStatus::Pending);
        assert_eq!(rows[0].request.title, "Bash 请求授权");
    }

    #[tokio::test]
    async fn resolve_only_applies_to_pending() {
        let store = store().await;
        let id = store
            .insert_pending(1, 1, &request("req-1"))
            .await
            .expect("insert");

        let decision = InteractionDecision::selected("allow");
        assert!(store
            .resolve_pending(id, InteractionStatus::Resolved, Some(&decision))
            .await
            .expect("resolve"));
        assert!(!store
            .resolve_pending(id, InteractionStatus::Cancelled, None)
            .await
            .expect("late resolve"));
        assert!(!store.mark_expired(id).await.expect("late expire"));
        let row = store.get(id).await.expect("get").expect("row");
        assert_eq!(row.status, InteractionStatus::Resolved);
        assert!(row.resolved_at.is_some());
    }

    #[tokio::test]
    async fn marked_orphaned_rows_are_returned_once() {
        let store = store().await;
        store
            .insert_pending(1, 1, &request("req-1"))
            .await
            .expect("first");
        store
            .insert_pending(1, 1, &request("req-2"))
            .await
            .expect("second");

        let changed = store.mark_orphaned(1, 1).await.expect("orphan");
        assert_eq!(changed.len(), 2);
        assert!(changed
            .iter()
            .all(|record| record.status == InteractionStatus::Orphaned));

        let again = store.mark_orphaned(1, 1).await.expect("repeat");
        assert!(again.is_empty(), "重复 orphan 化不应再返回记录");

        let rows = store
            .list(1, &[InteractionStatus::Pending])
            .await
            .expect("list pending");
        assert!(rows.is_empty());
    }

    #[tokio::test]
    async fn abandon_only_terminal_unanswered_states() {
        let store = store().await;
        let id = store
            .insert_pending(1, 1, &request("req-1"))
            .await
            .expect("insert");
        assert!(
            !store.abandon(id).await.expect("pending abandon"),
            "pending 交互仍可应答，不能被放弃"
        );
        assert!(
            store.mark_expired(id).await.expect("expire"),
            "pending 应可过期"
        );
        assert!(store.abandon(id).await.expect("abandon expired"));
        assert!(
            !store.abandon(id).await.expect("repeat abandon"),
            "重复放弃返回 false"
        );
        let row = store.get_in_room(1, id).await.expect("get").expect("row");
        assert_eq!(row.status, InteractionStatus::Abandoned);
        assert!(
            store.get_in_room(2, id).await.expect("cross room").is_none(),
            "跨房间读取必须为空"
        );
    }

    #[tokio::test]
    async fn startup_orphans_all_pending_and_list_filters_status() {
        let store = store().await;
        store
            .insert_pending(1, 1, &request("req-1"))
            .await
            .expect("first");
        let resolved = store
            .insert_pending(1, 1, &request("req-2"))
            .await
            .expect("second");
        store
            .resolve_pending(resolved, InteractionStatus::Resolved, None)
            .await
            .expect("resolve");

        assert_eq!(
            store.list(1, &[InteractionStatus::Pending]).await.unwrap().len(),
            1
        );
        assert_eq!(
            store.mark_all_pending_orphaned().await.expect("startup"),
            1
        );
        let orphaned = store
            .list(1, &[InteractionStatus::Orphaned])
            .await
            .expect("orphaned");
        assert_eq!(orphaned.len(), 1);
        assert_eq!(orphaned[0].request.id, "req-1");
        assert!(store.list(1, &[]).await.expect("empty filter").is_empty());
    }

    #[tokio::test]
    async fn inbox_queries_split_open_and_terminal() {
        let store = store().await;
        let first = store
            .insert_pending(1, 1, &request("req-1"))
            .await
            .expect("first");
        let second = store
            .insert_pending(1, 1, &request("req-2"))
            .await
            .expect("second");
        let third = store
            .insert_pending(1, 1, &request("req-3"))
            .await
            .expect("third");
        for (id, created_at) in [(first, 200), (second, 100), (third, 300)] {
            sqlx::query("UPDATE interactions SET created_at = ? WHERE id = ?")
                .bind(created_at)
                .bind(id)
                .execute(store.pool())
                .await
                .expect("created_at");
        }
        store.mark_expired(third).await.expect("expire third");

        let open = store.list_open().await.expect("open");
        assert_eq!(
            open.iter().map(|row| row.id).collect::<Vec<_>>(),
            vec![second, first],
            "待处理按创建时间正序，终态不进入"
        );
        assert!(open.iter().all(|row| row.status == "pending"));
        assert!(open.iter().all(|row| row.room_id == 1 && row.run_id == 1));

        let terminal = store.list_terminal_recent(10).await.expect("terminal");
        assert_eq!(terminal.len(), 1);
        assert_eq!(terminal[0].id, third);
        assert_eq!(terminal[0].status, "expired");
        assert!(store
            .list_terminal_recent(0)
            .await
            .expect("zero limit")
            .is_empty());
    }
}
