//! 诊断只读聚合：一次查询拿到各表计数。

use serde::Serialize;
use sqlx::Row;

use crate::db::Db;
use crate::error::AppResult;

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosticsCounts {
    pub agents: i64,
    pub rooms: i64,
    pub archived_rooms: i64,
    pub messages: i64,
    pub sessions: i64,
    pub tasks: i64,
    pub workflow_runs: i64,
    pub agent_runs: i64,
    pub queue_jobs: i64,
    pub pending_interactions: i64,
    pub orphaned_interactions: i64,
}

#[derive(Debug, Clone)]
pub struct DiagnosticsStore {
    db: Db,
}

impl DiagnosticsStore {
    pub fn new(db: Db) -> Self {
        Self { db }
    }

    pub fn db(&self) -> &Db {
        &self.db
    }

    pub async fn counts(&self) -> AppResult<DiagnosticsCounts> {
        let row = sqlx::query(
            "SELECT
               (SELECT COUNT(*) FROM agents) AS agents,
               (SELECT COUNT(*) FROM rooms) AS rooms,
               (SELECT COUNT(*) FROM rooms WHERE archived_at IS NOT NULL) AS archived_rooms,
               (SELECT COUNT(*) FROM messages) AS messages,
               (SELECT COUNT(*) FROM agent_sessions) AS sessions,
               (SELECT COUNT(*) FROM tasks) AS tasks,
               (SELECT COUNT(*) FROM workflow_runs) AS workflow_runs,
               (SELECT COUNT(*) FROM agent_runs) AS agent_runs,
               (SELECT COUNT(*) FROM room_queue_jobs) AS queue_jobs,
               (SELECT COUNT(*) FROM interactions WHERE status = 'pending')
                 AS pending_interactions,
               (SELECT COUNT(*) FROM interactions WHERE status = 'orphaned')
                 AS orphaned_interactions",
        )
        .fetch_one(self.db.pool())
        .await?;

        Ok(DiagnosticsCounts {
            agents: row.try_get("agents")?,
            rooms: row.try_get("rooms")?,
            archived_rooms: row.try_get("archived_rooms")?,
            messages: row.try_get("messages")?,
            sessions: row.try_get("sessions")?,
            tasks: row.try_get("tasks")?,
            workflow_runs: row.try_get("workflow_runs")?,
            agent_runs: row.try_get("agent_runs")?,
            queue_jobs: row.try_get("queue_jobs")?,
            pending_interactions: row.try_get("pending_interactions")?,
            orphaned_interactions: row.try_get("orphaned_interactions")?,
        })
    }
}
