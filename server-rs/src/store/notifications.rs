//! 通知查询：运行结束/失败与待处理交互，排除归档房间。
//!
//! 只读派生，不写运行或交互状态；`since` 是严格大于的时间水位。

use sqlx::SqlitePool;

use crate::db::Db;
use crate::domain::notification::{NotificationItem, NotificationKind};
use crate::error::AppResult;

#[derive(Debug, sqlx::FromRow)]
struct RunNotificationRow {
    id: i64,
    room_id: i64,
    agent_id: i64,
    status: String,
    room_name: String,
    agent_name: String,
    created_at: i64,
}

#[derive(Debug, sqlx::FromRow)]
struct InteractionNotificationRow {
    id: i64,
    room_id: i64,
    agent_id: i64,
    room_name: String,
    agent_name: String,
    created_at: i64,
}

#[derive(Debug, Clone)]
pub struct NotificationStore {
    db: Db,
}

impl NotificationStore {
    pub fn new(db: Db) -> Self {
        Self { db }
    }

    fn pool(&self) -> &SqlitePool {
        self.db.pool()
    }

    /// 自 `since` 之后发生的运行结束、失败与待处理交互，按时间升序合并。
    pub async fn list_since(&self, since: i64, limit: i64) -> AppResult<Vec<NotificationItem>> {
        let runs = sqlx::query_as::<_, RunNotificationRow>(
            "SELECT r.id, r.room_id, r.agent_id, r.status,
                    rm.name AS room_name, a.name AS agent_name,
                    r.finished_at AS created_at
               FROM agent_runs r
               JOIN rooms rm ON rm.id = r.room_id
               JOIN agents a ON a.id = r.agent_id
              WHERE r.status IN ('succeeded', 'failed')
                AND r.finished_at > ?
                AND rm.archived_at IS NULL
              ORDER BY r.finished_at ASC
              LIMIT ?",
        )
        .bind(since)
        .bind(limit)
        .fetch_all(self.pool())
        .await?;

        let interactions = sqlx::query_as::<_, InteractionNotificationRow>(
            "SELECT i.id, i.room_id, r.agent_id,
                    rm.name AS room_name, a.name AS agent_name,
                    i.created_at
               FROM interactions i
               JOIN rooms rm ON rm.id = i.room_id
               JOIN agent_runs r ON r.id = i.run_id
               JOIN agents a ON a.id = r.agent_id
              WHERE i.status IN ('pending', 'orphaned')
                AND i.created_at > ?
                AND rm.archived_at IS NULL
              ORDER BY i.created_at ASC
              LIMIT ?",
        )
        .bind(since)
        .bind(limit)
        .fetch_all(self.pool())
        .await?;

        let mut items: Vec<NotificationItem> = runs
            .into_iter()
            .map(|row| NotificationItem {
                key: format!("run:{}:{}", row.id, row.status),
                kind: if row.status == "succeeded" {
                    NotificationKind::RunFinished
                } else {
                    NotificationKind::RunFailed
                },
                room_id: row.room_id,
                room_name: row.room_name,
                agent_id: row.agent_id,
                agent_name: row.agent_name,
                created_at: row.created_at,
            })
            .chain(interactions.into_iter().map(|row| NotificationItem {
                key: format!("interaction:{}", row.id),
                kind: NotificationKind::NeedsYou,
                room_id: row.room_id,
                room_name: row.room_name,
                agent_id: row.agent_id,
                agent_name: row.agent_name,
                created_at: row.created_at,
            }))
            .collect();

        items.sort_by_key(|item| (item.created_at, item.key.clone()));
        items.truncate(limit as usize);
        Ok(items)
    }
}
