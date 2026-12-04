//! 搜索：消息/任务/会话的全文命中与分组响应。
//!
//! 片段中的命中区间用 `\u{1}`/`\u{2}` 标记，前端负责转换为可高亮片段；
//! 字段与 `shared/src/index.ts` 的 camelCase 契约一致。

use serde::Serialize;

use crate::error::{AppError, AppResult};

/// FTS5 `snippet()` 的命中起始标记；普通正文几乎不会包含该控制字符。
pub const SNIPPET_MATCH_START: char = '\u{1}';
/// FTS5 `snippet()` 的命中结束标记。
pub const SNIPPET_MATCH_END: char = '\u{2}';

/// 搜索范围；缺省 all 时返回三类分组。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchKind {
    All,
    Messages,
    Tasks,
    Sessions,
}

impl SearchKind {
    pub const ALL: [Self; 4] = [Self::All, Self::Messages, Self::Tasks, Self::Sessions];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Messages => "messages",
            Self::Tasks => "tasks",
            Self::Sessions => "sessions",
        }
    }

    pub fn parse(value: &str) -> AppResult<Self> {
        match value {
            "all" => Ok(Self::All),
            "messages" => Ok(Self::Messages),
            "tasks" => Ok(Self::Tasks),
            "sessions" => Ok(Self::Sessions),
            _ => Err(AppError::validation(format!(
                "kind 必须是 {} 之一",
                Self::ALL.map(Self::as_str).join(" | ")
            ))),
        }
    }

    pub const fn includes_messages(self) -> bool {
        matches!(self, Self::All | Self::Messages)
    }

    pub const fn includes_tasks(self) -> bool {
        matches!(self, Self::All | Self::Tasks)
    }

    pub const fn includes_sessions(self) -> bool {
        matches!(self, Self::All | Self::Sessions)
    }
}

/// 消息命中：`messageId` 供房间页定位，`roomType` 决定跳转路由。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchMessageHit {
    pub message_id: i64,
    pub room_id: i64,
    pub room_name: String,
    pub room_type: String,
    pub sender_type: String,
    pub sender_name: Option<String>,
    pub snippet: String,
    pub created_at: i64,
}

/// 任务命中：标题单独返回，片段可能来自描述。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchTaskHit {
    pub task_id: i64,
    pub room_id: i64,
    pub room_name: String,
    pub room_type: String,
    pub title: String,
    pub status: String,
    pub snippet: String,
    pub updated_at: i64,
}

/// 会话命中：索引房间名、智能体名、harness 与会话 ID。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchSessionHit {
    pub session_id: i64,
    pub room_id: i64,
    pub room_name: String,
    pub room_type: String,
    pub agent_id: i64,
    pub agent_name: String,
    pub harness: String,
    pub status: String,
    pub last_used_at: Option<i64>,
    pub created_at: i64,
    pub snippet: String,
}

/// 一次搜索的完整响应；未请求的分组为空数组。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchResponse {
    pub query: String,
    pub messages: Vec<SearchMessageHit>,
    pub tasks: Vec<SearchTaskHit>,
    pub sessions: Vec<SearchSessionHit>,
}

impl SearchResponse {
    pub fn empty(query: impl Into<String>) -> Self {
        Self {
            query: query.into(),
            messages: Vec::new(),
            tasks: Vec::new(),
            sessions: Vec::new(),
        }
    }
}
