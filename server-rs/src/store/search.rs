//! 搜索访问层：三类 FTS5 查询与片段生成。
//!
//! 过滤口径与列表/收件箱一致：归档房间不参与检索；消息必须是未软删的
//! final 消息。FTS5 MATCH 表达式由 service 构造后绑定，本层不解析用户输入。

use regex::RegexBuilder;
use sqlx::SqlitePool;

use crate::db::Db;
use crate::domain::search::{SearchMessageHit, SearchSessionHit, SearchTaskHit};
use crate::error::AppResult;

/// 片段左侧/右侧上下文 token 数。
const SNIPPET_TOKENS: i64 = 12;

#[derive(Debug, Clone, sqlx::FromRow)]
struct MessageHitRow {
    message_id: i64,
    room_id: i64,
    room_name: String,
    room_type: String,
    sender_type: String,
    sender_name: Option<String>,
    snippet: String,
    created_at: i64,
}

#[derive(Debug, Clone, sqlx::FromRow)]
struct TaskHitRow {
    task_id: i64,
    room_id: i64,
    room_name: String,
    room_type: String,
    title: String,
    status: String,
    snippet: String,
    updated_at: i64,
}

#[derive(Debug, Clone, sqlx::FromRow)]
struct SessionHitRow {
    session_id: i64,
    room_id: i64,
    room_name: String,
    room_type: String,
    agent_id: i64,
    agent_name: String,
    harness: String,
    status: String,
    last_used_at: Option<i64>,
    created_at: i64,
    snippet: String,
}

#[derive(Debug, Clone)]
pub struct SearchStore {
    db: Db,
}

impl SearchStore {
    pub fn new(db: Db) -> Self {
        Self { db }
    }

    fn pool(&self) -> &SqlitePool {
        self.db.pool()
    }

    /// 消息命中：只检索未软删的 final 消息，按 bm25 相关度排序。
    pub async fn messages(
        &self,
        match_query: &str,
        room_id: Option<i64>,
        limit: i64,
    ) -> AppResult<Vec<SearchMessageHit>> {
        let mut sql = format!(
            "SELECT m.id AS message_id, m.room_id, r.name AS room_name,
                    r.room_type, m.sender_type, a.name AS sender_name,
                    snippet(messages_fts, 0, char(1), char(2), '…', {SNIPPET_TOKENS})
                      AS snippet,
                    m.created_at
               FROM messages_fts
               JOIN messages AS m ON m.id = messages_fts.rowid
               JOIN rooms AS r ON r.id = m.room_id
               LEFT JOIN agents AS a ON a.id = m.sender_agent_id
              WHERE messages_fts MATCH ?
                AND m.deleted_at IS NULL
                AND m.status = 'final'
                AND r.archived_at IS NULL"
        );
        if room_id.is_some() {
            sql.push_str(" AND m.room_id = ?");
        }
        sql.push_str(" ORDER BY bm25(messages_fts) LIMIT ?");

        let mut query = sqlx::query_as::<_, MessageHitRow>(&sql).bind(match_query);
        if let Some(room_id) = room_id {
            query = query.bind(room_id);
        }
        let rows = query.bind(limit).fetch_all(self.pool()).await?;
        Ok(rows
            .into_iter()
            .map(|row| SearchMessageHit {
                message_id: row.message_id,
                room_id: row.room_id,
                room_name: row.room_name,
                room_type: row.room_type,
                sender_type: row.sender_type,
                sender_name: row.sender_name,
                snippet: row.snippet,
                created_at: row.created_at,
            })
            .collect())
    }

    /// 任务命中：标题与描述都可检索，归档房间排除。
    pub async fn tasks(
        &self,
        match_query: &str,
        room_id: Option<i64>,
        limit: i64,
    ) -> AppResult<Vec<SearchTaskHit>> {
        let mut sql = format!(
            "SELECT t.id AS task_id, t.room_id, r.name AS room_name, r.room_type,
                    t.title, t.status,
                    snippet(tasks_fts, -1, char(1), char(2), '…', {SNIPPET_TOKENS})
                      AS snippet,
                    t.updated_at
               FROM tasks_fts
               JOIN tasks AS t ON t.id = tasks_fts.rowid
               JOIN rooms AS r ON r.id = t.room_id
              WHERE tasks_fts MATCH ?
                AND r.archived_at IS NULL"
        );
        if room_id.is_some() {
            sql.push_str(" AND t.room_id = ?");
        }
        sql.push_str(" ORDER BY bm25(tasks_fts) LIMIT ?");

        let mut query = sqlx::query_as::<_, TaskHitRow>(&sql).bind(match_query);
        if let Some(room_id) = room_id {
            query = query.bind(room_id);
        }
        let rows = query.bind(limit).fetch_all(self.pool()).await?;
        Ok(rows
            .into_iter()
            .map(|row| SearchTaskHit {
                task_id: row.task_id,
                room_id: row.room_id,
                room_name: row.room_name,
                room_type: row.room_type,
                title: row.title,
                status: row.status,
                snippet: row.snippet,
                updated_at: row.updated_at,
            })
            .collect())
    }

    /// 会话命中：索引房间名/智能体名/harness；归档房间排除，归档会话保留。
    pub async fn sessions(
        &self,
        match_query: &str,
        room_id: Option<i64>,
        limit: i64,
    ) -> AppResult<Vec<SearchSessionHit>> {
        let mut sql = format!(
            "SELECT s.id AS session_id, s.room_id, r.name AS room_name,
                    r.room_type, s.agent_id, COALESCE(a.name, '') AS agent_name,
                    s.harness, s.status, s.last_used_at, s.created_at,
                    snippet(sessions_fts, -1, char(1), char(2), '…', {SNIPPET_TOKENS})
                      AS snippet
               FROM sessions_fts
               JOIN agent_sessions AS s ON s.id = sessions_fts.rowid
               JOIN rooms AS r ON r.id = s.room_id
               LEFT JOIN agents AS a ON a.id = s.agent_id
              WHERE sessions_fts MATCH ?
                AND r.archived_at IS NULL"
        );
        if room_id.is_some() {
            sql.push_str(" AND s.room_id = ?");
        }
        sql.push_str(" ORDER BY bm25(sessions_fts), s.last_used_at DESC LIMIT ?");

        let mut query = sqlx::query_as::<_, SessionHitRow>(&sql).bind(match_query);
        if let Some(room_id) = room_id {
            query = query.bind(room_id);
        }
        let rows = query.bind(limit).fetch_all(self.pool()).await?;
        Ok(rows
            .into_iter()
            .map(|row| SearchSessionHit {
                session_id: row.session_id,
                room_id: row.room_id,
                room_name: row.room_name,
                room_type: row.room_type,
                agent_id: row.agent_id,
                agent_name: row.agent_name,
                harness: row.harness,
                status: row.status,
                last_used_at: row.last_used_at,
                created_at: row.created_at,
                snippet: row.snippet,
            })
            .collect())
    }
}

/// 2 字符查询的片段上下文（字符数）。
const LIKE_SNIPPET_CONTEXT: usize = 24;

#[derive(Debug, Clone, sqlx::FromRow)]
struct MessageLikeRow {
    message_id: i64,
    room_id: i64,
    room_name: String,
    room_type: String,
    sender_type: String,
    sender_name: Option<String>,
    content: String,
    created_at: i64,
}

#[derive(Debug, Clone, sqlx::FromRow)]
struct TaskLikeRow {
    task_id: i64,
    room_id: i64,
    room_name: String,
    room_type: String,
    title: String,
    status: String,
    description: String,
    updated_at: i64,
}

#[derive(Debug, Clone, sqlx::FromRow)]
struct SessionLikeRow {
    session_id: i64,
    room_id: i64,
    room_name: String,
    room_type: String,
    agent_id: i64,
    agent_name: String,
    harness: String,
    harness_session_id: Option<String>,
    status: String,
    last_used_at: Option<i64>,
    created_at: i64,
}

impl SearchStore {
    /// 短查询的消息子串检索；大小写不敏感，片段在 Rust 侧生成。
    pub async fn messages_like(
        &self,
        needle: &str,
        room_id: Option<i64>,
        limit: i64,
    ) -> AppResult<Vec<SearchMessageHit>> {
        let mut sql = String::from(
            "SELECT m.id AS message_id, m.room_id, r.name AS room_name,
                    r.room_type, m.sender_type, a.name AS sender_name,
                    m.content, m.created_at
               FROM messages AS m
               JOIN rooms AS r ON r.id = m.room_id
               LEFT JOIN agents AS a ON a.id = m.sender_agent_id
              WHERE instr(lower(m.content), lower(?)) > 0
                AND m.deleted_at IS NULL
                AND m.status = 'final'
                AND r.archived_at IS NULL",
        );
        if room_id.is_some() {
            sql.push_str(" AND m.room_id = ?");
        }
        sql.push_str(" ORDER BY m.created_at DESC LIMIT ?");

        let mut query = sqlx::query_as::<_, MessageLikeRow>(&sql).bind(needle);
        if let Some(room_id) = room_id {
            query = query.bind(room_id);
        }
        let rows = query.bind(limit).fetch_all(self.pool()).await?;
        Ok(rows
            .into_iter()
            .map(|row| SearchMessageHit {
                message_id: row.message_id,
                room_id: row.room_id,
                room_name: row.room_name,
                room_type: row.room_type,
                sender_type: row.sender_type,
                sender_name: row.sender_name,
                snippet: like_snippet(&row.content, needle),
                created_at: row.created_at,
            })
            .collect())
    }

    /// 短查询的任务子串检索；标题优先作为片段来源。
    pub async fn tasks_like(
        &self,
        needle: &str,
        room_id: Option<i64>,
        limit: i64,
    ) -> AppResult<Vec<SearchTaskHit>> {
        let mut sql = String::from(
            "SELECT t.id AS task_id, t.room_id, r.name AS room_name, r.room_type,
                    t.title, t.status, t.description, t.updated_at
               FROM tasks AS t
               JOIN rooms AS r ON r.id = t.room_id
              WHERE (instr(lower(t.title), lower(?)) > 0
                     OR instr(lower(t.description), lower(?)) > 0)
                AND r.archived_at IS NULL",
        );
        if room_id.is_some() {
            sql.push_str(" AND t.room_id = ?");
        }
        sql.push_str(" ORDER BY t.updated_at DESC LIMIT ?");

        let mut query = sqlx::query_as::<_, TaskLikeRow>(&sql)
            .bind(needle)
            .bind(needle);
        if let Some(room_id) = room_id {
            query = query.bind(room_id);
        }
        let rows = query.bind(limit).fetch_all(self.pool()).await?;
        Ok(rows
            .into_iter()
            .map(|row| {
                let snippet_source = if row.title.to_lowercase().contains(&needle.to_lowercase()) {
                    row.title.clone()
                } else {
                    row.description.clone()
                };
                SearchTaskHit {
                    task_id: row.task_id,
                    room_id: row.room_id,
                    room_name: row.room_name,
                    room_type: row.room_type,
                    title: row.title,
                    status: row.status,
                    snippet: like_snippet(&snippet_source, needle),
                    updated_at: row.updated_at,
                }
            })
            .collect())
    }

    /// 短查询的会话子串检索；房间名/智能体名/harness/会话 ID 都参与。
    pub async fn sessions_like(
        &self,
        needle: &str,
        room_id: Option<i64>,
        limit: i64,
    ) -> AppResult<Vec<SearchSessionHit>> {
        let mut sql = String::from(
            "SELECT s.id AS session_id, s.room_id, r.name AS room_name,
                    r.room_type, s.agent_id, COALESCE(a.name, '') AS agent_name,
                    s.harness, s.harness_session_id, s.status,
                    s.last_used_at, s.created_at
               FROM agent_sessions AS s
               JOIN rooms AS r ON r.id = s.room_id
               LEFT JOIN agents AS a ON a.id = s.agent_id
              WHERE (instr(lower(r.name), lower(?)) > 0
                     OR instr(lower(COALESCE(a.name, '')), lower(?)) > 0
                     OR instr(lower(s.harness), lower(?)) > 0
                     OR instr(lower(COALESCE(s.harness_session_id, '')), lower(?)) > 0)
                AND r.archived_at IS NULL",
        );
        if room_id.is_some() {
            sql.push_str(" AND s.room_id = ?");
        }
        sql.push_str(" ORDER BY s.last_used_at DESC, s.id DESC LIMIT ?");

        let mut query = sqlx::query_as::<_, SessionLikeRow>(&sql)
            .bind(needle)
            .bind(needle)
            .bind(needle)
            .bind(needle);
        if let Some(room_id) = room_id {
            query = query.bind(room_id);
        }
        let rows = query.bind(limit).fetch_all(self.pool()).await?;
        Ok(rows
            .into_iter()
            .map(|row| {
                let haystack = format!(
                    "{} · {} · {} · {}",
                    row.room_name,
                    row.agent_name,
                    row.harness,
                    row.harness_session_id.as_deref().unwrap_or("")
                );
                SearchSessionHit {
                    session_id: row.session_id,
                    room_id: row.room_id,
                    room_name: row.room_name,
                    room_type: row.room_type,
                    agent_id: row.agent_id,
                    agent_name: row.agent_name,
                    harness: row.harness,
                    status: row.status,
                    last_used_at: row.last_used_at,
                    created_at: row.created_at,
                    snippet: like_snippet(&haystack, needle),
                }
            })
            .collect())
    }
}

/// 大小写不敏感地截取命中上下文，并用 `\u{1}`/`\u{2}` 标记命中区间。
fn like_snippet(text: &str, needle: &str) -> String {
    let pattern = regex::escape(needle);
    let found = RegexBuilder::new(&pattern)
        .case_insensitive(true)
        .build()
        .ok()
        .and_then(|regex| regex.find(text));
    let Some(found) = found else {
        return text.chars().take(LIKE_SNIPPET_CONTEXT * 2).collect();
    };
    let before = &text[..found.start()];
    let start = before
        .char_indices()
        .rev()
        .nth(LIKE_SNIPPET_CONTEXT - 1)
        .map(|(index, _)| index)
        .unwrap_or(0);
    let after = &text[found.end()..];
    let end = after
        .char_indices()
        .nth(LIKE_SNIPPET_CONTEXT)
        .map(|(index, _)| found.end() + index)
        .unwrap_or(text.len());

    let mut snippet = String::new();
    if start > 0 {
        snippet.push('…');
    }
    snippet.push_str(&text[start..found.start()]);
    snippet.push('\u{1}');
    snippet.push_str(found.as_str());
    snippet.push('\u{2}');
    snippet.push_str(&text[found.end()..end]);
    if end < text.len() {
        snippet.push('…');
    }
    snippet
}
