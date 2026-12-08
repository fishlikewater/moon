//! 受控记忆条目访问层。

use sqlx::{Row, SqlitePool};

use crate::db::Db;
use crate::domain::memory::AgentMemoryEntry;
use crate::error::AppResult;

const ENTRY_COLUMNS: &str = "id, agent_id, content, source, run_id, created_by, \
                             created_at, revoked_at, revoke_reason";

#[derive(Debug, Clone)]
pub struct AgentMemoryStore {
    db: Db,
}

impl AgentMemoryStore {
    pub fn new(db: Db) -> Self {
        Self { db }
    }

    fn pool(&self) -> &SqlitePool {
        self.db.pool()
    }

    pub async fn insert(
        &self,
        agent_id: i64,
        content: &str,
        source: &str,
        run_id: Option<i64>,
        created_by: Option<&str>,
        created_at: i64,
    ) -> AppResult<AgentMemoryEntry> {
        let result = sqlx::query(
            "INSERT INTO agent_memory_entries
               (agent_id, content, source, run_id, created_by, created_at)
             VALUES (?, ?, ?, ?, ?, ?)",
        )
        .bind(agent_id)
        .bind(content)
        .bind(source)
        .bind(run_id)
        .bind(created_by)
        .bind(created_at)
        .execute(self.pool())
        .await?;
        Ok(AgentMemoryEntry {
            id: result.last_insert_rowid(),
            agent_id,
            content: content.to_string(),
            source: source.to_string(),
            run_id,
            created_by: created_by.map(str::to_string),
            created_at,
            revoked_at: None,
            revoke_reason: None,
        })
    }

    pub async fn list(
        &self,
        agent_id: i64,
        include_revoked: bool,
    ) -> AppResult<Vec<AgentMemoryEntry>> {
        let sql = if include_revoked {
            format!(
                "SELECT {ENTRY_COLUMNS} FROM agent_memory_entries
                 WHERE agent_id = ? ORDER BY id ASC"
            )
        } else {
            format!(
                "SELECT {ENTRY_COLUMNS} FROM agent_memory_entries
                 WHERE agent_id = ? AND revoked_at IS NULL ORDER BY id ASC"
            )
        };
        let rows = sqlx::query(&sql)
            .bind(agent_id)
            .fetch_all(self.pool())
            .await?;
        rows.into_iter().map(row_to_entry).collect()
    }

    /// 未撤销条目；供 system prompt 组合。
    pub async fn active(&self, agent_id: i64) -> AppResult<Vec<AgentMemoryEntry>> {
        self.list(agent_id, false).await
    }

    pub async fn count_active(&self, agent_id: i64) -> AppResult<i64> {
        let row = sqlx::query(
            "SELECT COUNT(*) AS count FROM agent_memory_entries
             WHERE agent_id = ? AND revoked_at IS NULL",
        )
        .bind(agent_id)
        .fetch_one(self.pool())
        .await?;
        Ok(row.get::<i64, _>("count"))
    }

    pub async fn get(&self, agent_id: i64, entry_id: i64) -> AppResult<Option<AgentMemoryEntry>> {
        let row = sqlx::query(&format!(
            "SELECT {ENTRY_COLUMNS} FROM agent_memory_entries
             WHERE agent_id = ? AND id = ?"
        ))
        .bind(agent_id)
        .bind(entry_id)
        .fetch_optional(self.pool())
        .await?;
        row.map(row_to_entry).transpose()
    }

    /// 只撤销仍有效的条目；返回是否实际更新，用于幂等判断。
    pub async fn revoke(
        &self,
        agent_id: i64,
        entry_id: i64,
        revoked_at: i64,
        reason: Option<&str>,
    ) -> AppResult<bool> {
        let result = sqlx::query(
            "UPDATE agent_memory_entries
             SET revoked_at = ?, revoke_reason = ?
             WHERE agent_id = ? AND id = ? AND revoked_at IS NULL",
        )
        .bind(revoked_at)
        .bind(reason)
        .bind(agent_id)
        .bind(entry_id)
        .execute(self.pool())
        .await?;
        Ok(result.rows_affected() > 0)
    }
}

fn row_to_entry(row: sqlx::sqlite::SqliteRow) -> AppResult<AgentMemoryEntry> {
    Ok(AgentMemoryEntry {
        id: row.try_get("id")?,
        agent_id: row.try_get("agent_id")?,
        content: row.try_get("content")?,
        source: row.try_get("source")?,
        run_id: row.try_get("run_id")?,
        created_by: row.try_get("created_by")?,
        created_at: row.try_get("created_at")?,
        revoked_at: row.try_get("revoked_at")?,
        revoke_reason: row.try_get("revoke_reason")?,
    })
}
