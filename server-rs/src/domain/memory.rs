//! 受控记忆条目：运行时追加、可审计、可撤销。
//!
//! 与人工维护的 `MEMORY.md` 分离：条目独立持久化，撤销只改状态，
//! 不触碰 profile 文件；未撤销条目在下一轮运行参与 system prompt 组合。

use serde::Serialize;

/// 允许的写入来源；`api` 为 HTTP 直接写入，`cli`/`agent` 为受控命令通道。
pub const MEMORY_SOURCES: [&str; 3] = ["api", "cli", "agent"];

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentMemoryEntry {
    pub id: i64,
    pub agent_id: i64,
    pub content: String,
    pub source: String,
    pub run_id: Option<i64>,
    pub created_by: Option<String>,
    pub created_at: i64,
    pub revoked_at: Option<i64>,
    pub revoke_reason: Option<String>,
}
