//! 搜索服务：参数语义、MATCH 表达式构造与分组查询。
//!
//! 用户输入永远作为 FTS5 字符串字面量绑定：按空白切分、内部双引号转义，
//! 用 AND 组合。trigram tokenizer 负责 3 字符以上的子串检索；更短的查询
//! （中文两字最常见）走大小写不敏感的 LIKE 子串路径，避免整段汉字被
//! 当作单个 token 导致的漏检。

use crate::domain::search::{SearchKind, SearchResponse};
use crate::error::AppResult;
use crate::store::SearchStore;

/// 缺省每组返回条数。
pub const DEFAULT_LIMIT: i64 = 10;
/// 每组返回条数上限；超出按上限截断。
pub const MAX_LIMIT: i64 = 50;
/// 单次查询最多的 AND 词数，避免超长 MATCH 表达式。
const MAX_TERMS: usize = 8;
/// 短于该字符数的查询走 LIKE 子串路径；trigram 只能索引 3 字符以上片段。
const MIN_FTS_CHARS: usize = 3;

#[derive(Debug, Clone)]
pub struct SearchParams {
    pub q: String,
    pub kind: SearchKind,
    pub room_id: Option<i64>,
    pub limit: i64,
}

pub struct SearchService {
    store: SearchStore,
}

impl SearchService {
    pub fn new(store: SearchStore) -> Self {
        Self { store }
    }

    /// 空查询直接返回空分组，不访问索引。
    pub async fn query(&self, params: SearchParams) -> AppResult<SearchResponse> {
        let query = params.q.trim().to_string();
        if query.is_empty() {
            return Ok(SearchResponse::empty(query));
        }
        let limit = params.limit.clamp(1, MAX_LIMIT);
        let short = query.chars().count() < MIN_FTS_CHARS;
        let match_query = if short {
            None
        } else {
            build_match_query(&query)
        };
        let mut response = SearchResponse::empty(query.clone());
        if params.kind.includes_messages() {
            response.messages = match &match_query {
                Some(expression) => {
                    self.store
                        .messages(expression, params.room_id, limit)
                        .await?
                }
                None => {
                    self.store
                        .messages_like(&query, params.room_id, limit)
                        .await?
                }
            };
        }
        if params.kind.includes_tasks() {
            response.tasks = match &match_query {
                Some(expression) => {
                    self.store.tasks(expression, params.room_id, limit).await?
                }
                None => {
                    self.store
                        .tasks_like(&query, params.room_id, limit)
                        .await?
                }
            };
        }
        if params.kind.includes_sessions() {
            response.sessions = match &match_query {
                Some(expression) => {
                    self.store
                        .sessions(expression, params.room_id, limit)
                        .await?
                }
                None => {
                    self.store
                        .sessions_like(&query, params.room_id, limit)
                        .await?
                }
            };
        }
        Ok(response)
    }
}

/// 把用户输入转换为 FTS5 查询；全部为空白时返回 None。
fn build_match_query(raw: &str) -> Option<String> {
    let terms: Vec<String> = raw
        .split_whitespace()
        .filter(|term| !term.is_empty())
        .take(MAX_TERMS)
        .map(|term| format!("\"{}\"", term.replace('"', "\"\"")))
        .collect();
    if terms.is_empty() {
        None
    } else {
        Some(terms.join(" AND "))
    }
}

#[cfg(test)]
mod tests {
    use super::build_match_query;

    #[test]
    fn escapes_quotes_and_joins_terms() {
        assert_eq!(
            build_match_query("部署 \"说明\""),
            Some("\"部署\" AND \"\"\"说明\"\"\"".to_string())
        );
    }

    #[test]
    fn empty_or_whitespace_returns_none() {
        assert_eq!(build_match_query(""), None);
        assert_eq!(build_match_query("   "), None);
    }

    #[test]
    fn caps_terms_at_eight() {
        let raw = (1..=10)
            .map(|index| format!("t{index}"))
            .collect::<Vec<_>>()
            .join(" ");
        let query = build_match_query(&raw).unwrap();
        assert_eq!(query.matches(" AND ").count(), 7);
    }
}
