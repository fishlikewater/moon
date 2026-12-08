//! 受控记忆写入、撤销与 prompt 读取。
//!
//! 校验集中在这里：路由只做参数解析，CLI/MCP 只调用 API；条目不改写
//! `MEMORY.md`，未撤销条目在下一轮运行参与 system prompt 组合。

use crate::domain::memory::{AgentMemoryEntry, MEMORY_SOURCES};
use crate::domain::now_ms;
use crate::error::{AppError, AppResult};
use crate::store::AgentMemoryStore;

/// 单条记忆字符上限。
pub const MEMORY_ENTRY_CHARS: usize = 2_000;

/// 每个智能体允许的未撤销条目上限。
pub const MEMORY_ACTIVE_LIMIT: i64 = 100;

/// `created_by` / `revoke_reason` 等审计文本的字符上限。
pub const MEMORY_AUDIT_TEXT_CHARS: usize = 500;

#[derive(Debug, Clone)]
pub struct AgentMemoryService {
    store: AgentMemoryStore,
}

impl AgentMemoryService {
    pub fn new(store: AgentMemoryStore) -> Self {
        Self { store }
    }

    /// 追加一条记忆；内容去首尾空白后保存。
    pub async fn add(
        &self,
        agent_id: i64,
        content: &str,
        source: Option<&str>,
        run_id: Option<i64>,
        created_by: Option<&str>,
    ) -> AppResult<AgentMemoryEntry> {
        let content = content.trim();
        if content.is_empty() {
            return Err(AppError::validation("记忆内容不能为空"));
        }
        if content.chars().count() > MEMORY_ENTRY_CHARS {
            return Err(AppError::validation(format!(
                "记忆内容超过 {MEMORY_ENTRY_CHARS} 字符上限"
            )));
        }
        let source = source.unwrap_or("api");
        if !MEMORY_SOURCES.contains(&source) {
            return Err(AppError::validation(
                "记忆来源必须是 api、cli 或 agent",
            ));
        }
        let created_by = created_by.map(str::trim).filter(|value| !value.is_empty());
        if let Some(created_by) = created_by {
            if created_by.chars().count() > MEMORY_AUDIT_TEXT_CHARS {
                return Err(AppError::validation(format!(
                    "createdBy 超过 {MEMORY_AUDIT_TEXT_CHARS} 字符上限"
                )));
            }
        }
        if self.store.count_active(agent_id).await? >= MEMORY_ACTIVE_LIMIT {
            return Err(AppError::validation(format!(
                "未撤销记忆条目已达 {MEMORY_ACTIVE_LIMIT} 条上限"
            )));
        }
        self.store
            .insert(agent_id, content, source, run_id, created_by, now_ms())
            .await
    }

    /// 软撤销；重复撤销返回既有条目且不覆盖首次撤销时间与原因。
    pub async fn revoke(
        &self,
        agent_id: i64,
        entry_id: i64,
        reason: Option<&str>,
    ) -> AppResult<AgentMemoryEntry> {
        let reason = reason.map(str::trim).filter(|value| !value.is_empty());
        if let Some(reason) = reason {
            if reason.chars().count() > MEMORY_AUDIT_TEXT_CHARS {
                return Err(AppError::validation(format!(
                    "撤销原因超过 {MEMORY_AUDIT_TEXT_CHARS} 字符上限"
                )));
            }
        }
        let existing = self
            .store
            .get(agent_id, entry_id)
            .await?
            .ok_or_else(|| AppError::not_found("记忆条目不存在"))?;
        if existing.revoked_at.is_some() {
            return Ok(existing);
        }
        self.store
            .revoke(agent_id, entry_id, now_ms(), reason)
            .await?;
        self.store
            .get(agent_id, entry_id)
            .await?
            .ok_or_else(|| AppError::not_found("记忆条目不存在"))
    }

    pub async fn list(
        &self,
        agent_id: i64,
        include_revoked: bool,
    ) -> AppResult<Vec<AgentMemoryEntry>> {
        self.store.list(agent_id, include_revoked).await
    }

    /// 未撤销条目，按写入顺序；供 system prompt 组合。
    pub async fn active_for_prompt(&self, agent_id: i64) -> AppResult<Vec<AgentMemoryEntry>> {
        self.store.active(agent_id).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Db;
    use crate::error::ErrorCode;

    async fn service() -> AgentMemoryService {
        let db = Db::open_in_memory().await.expect("in-memory db");
        sqlx::query(
            "INSERT INTO agents (name, persona, harness, created_at)
             VALUES ('测试', '人设', 'fake', 0)",
        )
        .execute(db.pool())
        .await
        .expect("agent");
        AgentMemoryService::new(AgentMemoryStore::new(db))
    }

    #[tokio::test]
    async fn add_trims_and_persists_audit_fields() {
        let service = service().await;
        let entry = service
            .add(1, "  用户偏好中文  ", Some("cli"), Some(7), Some("agent:1"))
            .await
            .expect("entry");

        assert_eq!(entry.agent_id, 1);
        assert_eq!(entry.content, "用户偏好中文");
        assert_eq!(entry.source, "cli");
        assert_eq!(entry.run_id, Some(7));
        assert_eq!(entry.created_by.as_deref(), Some("agent:1"));
        assert!(entry.created_at > 0);
        assert_eq!(entry.revoked_at, None);
    }

    #[tokio::test]
    async fn add_rejects_blank_oversized_and_unknown_source() {
        let service = service().await;
        assert!(service.add(1, "   ", None, None, None).await.is_err());
        assert!(service
            .add(1, &"字".repeat(MEMORY_ENTRY_CHARS + 1), None, None, None)
            .await
            .is_err());
        assert!(service
            .add(1, "内容", Some("other"), None, None)
            .await
            .is_err());
        let trimmed = service
            .add(1, "内容", None, None, Some("  agent:1  "))
            .await
            .expect("trimmed createdBy");
        assert_eq!(trimmed.created_by.as_deref(), Some("agent:1"));
        let blank = service
            .add(1, "内容", None, None, Some("   "))
            .await
            .expect("blank createdBy");
        assert_eq!(blank.created_by, None);
        let error = service
            .add(
                1,
                "内容",
                None,
                None,
                Some(&"人".repeat(MEMORY_AUDIT_TEXT_CHARS + 1)),
            )
            .await
            .unwrap_err();
        assert_eq!(error.code, ErrorCode::ValidationFailed);
    }

    #[tokio::test]
    async fn add_rejects_over_active_limit() {
        let service = service().await;
        for index in 0..MEMORY_ACTIVE_LIMIT {
            service
                .add(1, &format!("条目 {index}"), None, None, None)
                .await
                .expect("entry");
        }
        let over = service.add(1, "第 101 条", None, None, None).await;
        assert!(over.is_err());

        // 撤销一条后释放额度。
        let entries = service.list(1, false).await.expect("entries");
        service
            .revoke(1, entries[0].id, Some("过期"))
            .await
            .expect("revoked");
        assert!(service.add(1, "第 101 条", None, None, None).await.is_ok());
    }

    #[tokio::test]
    async fn revoke_is_idempotent_and_scoped() {
        let service = service().await;
        let entry = service
            .add(1, "可撤销", None, None, None)
            .await
            .expect("entry");
        let first = service
            .revoke(1, entry.id, Some("用户要求"))
            .await
            .expect("first");
        assert!(first.revoked_at.is_some());
        assert_eq!(first.revoke_reason.as_deref(), Some("用户要求"));

        let second = service
            .revoke(1, entry.id, Some("再次撤销"))
            .await
            .expect("second");
        assert_eq!(second.revoked_at, first.revoked_at);
        assert_eq!(second.revoke_reason.as_deref(), Some("用户要求"));

        assert!(service.revoke(2, entry.id, None).await.is_err());
        assert!(service.revoke(1, 9999, None).await.is_err());
        let error = service
            .revoke(
                1,
                entry.id,
                Some(&"由".repeat(MEMORY_AUDIT_TEXT_CHARS + 1)),
            )
            .await
            .unwrap_err();
        assert_eq!(error.code, ErrorCode::ValidationFailed);
    }

    #[tokio::test]
    async fn list_defaults_to_active_and_can_include_revoked() {
        let service = service().await;
        let kept = service.add(1, "保留", None, None, None).await.expect("kept");
        let gone = service.add(1, "撤销", None, None, None).await.expect("gone");
        service.revoke(1, gone.id, None).await.expect("revoked");

        let active = service.list(1, false).await.expect("active");
        assert_eq!(active.len(), 1);
        assert_eq!(active[0].id, kept.id);

        let all = service.list(1, true).await.expect("all");
        assert_eq!(all.len(), 2);
        assert_eq!(all[1].id, gone.id);
        assert!(all[1].revoked_at.is_some());
    }
}
