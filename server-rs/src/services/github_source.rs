//! GitHub 轮询：配置校验、拉取 issues/评论、准入研判与策略版本。
//!
//! 轮询以 `since` 游标做增量拉取，重复条目由 `(source_id, external_id)`
//! 唯一键去重。网络层抽象为 [`GithubClient`]，测试注入假实现；生产使用
//! reqwest。令牌只出现在请求头，不写日志、不进入错误文案。

use std::future::Future;
use std::pin::Pin;

use chrono::{DateTime, SecondsFormat, Utc};
use serde_json::{json, Value};

use crate::error::{AppError, AppResult};
use crate::services::remote_access::hash_token;

/// GitHub 公共 API；测试可替换为本地假实现。
pub const GITHUB_API_BASE: &str = "https://api.github.com";
/// 轮询间隔下限，避免误配置导致高频请求。
pub const MIN_POLL_SECS: u64 = 60;
/// 默认轮询间隔。
pub const DEFAULT_POLL_SECS: u64 = 300;

/// 来源配置（原始值，含明文令牌；只在服务内部使用）。
#[derive(Debug, Clone, PartialEq)]
pub struct GithubSourceConfig {
    pub repo: String,
    pub token: String,
    pub poll_secs: u64,
    pub allowlist: Vec<String>,
}

impl GithubSourceConfig {
    /// 解析并校验配置；`require_token=false` 用于更新时保留旧令牌。
    pub fn from_value(value: &Value, require_token: bool) -> AppResult<Self> {
        let object = value
            .as_object()
            .ok_or_else(|| AppError::validation("config 必须是 JSON 对象"))?;
        let repo = object
            .get("repo")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        validate_repo(repo)?;
        let token = object
            .get("token")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("")
            .to_string();
        if require_token && token.is_empty() {
            return Err(AppError::validation("token 必须是非空字符串"));
        }
        let poll_secs = match object.get("pollSecs") {
            None | Some(Value::Null) => DEFAULT_POLL_SECS,
            Some(value) => value
                .as_u64()
                .filter(|secs| *secs >= MIN_POLL_SECS)
                .ok_or_else(|| {
                    AppError::validation(format!("pollSecs 必须是不小于 {MIN_POLL_SECS} 的整数"))
                })?,
        };
        let mut allowlist = Vec::new();
        if let Some(value) = object.get("allowlist") {
            let items = value
                .as_array()
                .ok_or_else(|| AppError::validation("allowlist 必须是字符串数组"))?;
            for item in items {
                let text = item
                    .as_str()
                    .map(str::trim)
                    .ok_or_else(|| AppError::validation("allowlist 必须是字符串数组"))?;
                if text.is_empty() {
                    continue;
                }
                if !allowlist.iter().any(|existing| existing == text) {
                    allowlist.push(text.to_string());
                }
            }
        }
        Ok(Self {
            repo: repo.to_string(),
            token,
            poll_secs,
            allowlist,
        })
    }

    pub fn to_value(&self) -> Value {
        json!({
            "repo": self.repo,
            "token": self.token,
            "pollSecs": self.poll_secs,
            "allowlist": self.allowlist,
        })
    }
}

fn validate_repo(repo: &str) -> AppResult<()> {
    let mut parts = repo.split('/');
    let owner = parts.next().unwrap_or("");
    let name = parts.next().unwrap_or("");
    if owner.is_empty()
        || name.is_empty()
        || parts.next().is_some()
        || repo.chars().any(char::is_whitespace)
    {
        return Err(AppError::validation("repo 必须是 owner/name 格式"));
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq)]
pub struct GithubIssue {
    pub number: i64,
    pub title: String,
    pub body: String,
    pub url: String,
    pub actor: String,
    pub created_at: i64,
    pub is_pull_request: bool,
    pub raw: Value,
}

#[derive(Debug, Clone, PartialEq)]
pub struct GithubComment {
    pub id: i64,
    pub issue_number: i64,
    pub body: String,
    pub url: String,
    pub actor: String,
    pub created_at: i64,
    pub raw: Value,
}

#[derive(Debug, Clone, PartialEq)]
pub struct GithubFetchError {
    /// 403/429 且速率配额耗尽：本轮跳过，不推进游标。
    pub rate_limited: bool,
    pub message: String,
}

impl GithubFetchError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            rate_limited: false,
            message: message.into(),
        }
    }

    fn rate_limited(message: impl Into<String>) -> Self {
        Self {
            rate_limited: true,
            message: message.into(),
        }
    }
}

pub type GithubFuture<'a, T> =
    Pin<Box<dyn Future<Output = Result<T, GithubFetchError>> + Send + 'a>>;

/// 可注入的 GitHub 读取接口；只暴露轮询所需的两类列表。
pub trait GithubClient: Send + Sync {
    fn list_issues<'a>(
        &'a self,
        config: &'a GithubSourceConfig,
        since_ms: Option<i64>,
    ) -> GithubFuture<'a, Vec<GithubIssue>>;

    fn list_comments<'a>(
        &'a self,
        config: &'a GithubSourceConfig,
        since_ms: Option<i64>,
    ) -> GithubFuture<'a, Vec<GithubComment>>;
}

/// 生产实现：reqwest + GitHub REST API。
pub struct ReqwestGithubClient {
    http: reqwest::Client,
    base_url: String,
}

impl ReqwestGithubClient {
    pub fn new() -> Self {
        let http = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(30))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self {
            http,
            base_url: GITHUB_API_BASE.to_string(),
        }
    }

    pub fn with_base_url(base_url: impl Into<String>) -> Self {
        Self {
            http: reqwest::Client::new(),
            base_url: base_url.into().trim_end_matches('/').to_string(),
        }
    }

    async fn get_json(
        &self,
        url: &str,
        token: &str,
        query: &[(&str, String)],
    ) -> Result<Value, GithubFetchError> {
        let response = self
            .http
            .get(url)
            .query(query)
            .header(reqwest::header::ACCEPT, "application/vnd.github+json")
            .header(reqwest::header::USER_AGENT, "moon-server")
            .header("X-GitHub-Api-Version", "2022-11-28")
            .bearer_auth(token)
            .send()
            .await
            .map_err(|error| GithubFetchError::new(format!("GitHub 请求失败：{error}")))?;
        let status = response.status();
        let remaining = response
            .headers()
            .get("x-ratelimit-remaining")
            .and_then(|value| value.to_str().ok())
            .unwrap_or("");
        if status == reqwest::StatusCode::FORBIDDEN || status == reqwest::StatusCode::TOO_MANY_REQUESTS
        {
            if remaining == "0" {
                return Err(GithubFetchError::rate_limited(
                    "GitHub 速率配额耗尽，本轮跳过",
                ));
            }
            return Err(GithubFetchError::new(format!(
                "GitHub 返回 HTTP {status}（检查 token 权限）"
            )));
        }
        if !status.is_success() {
            return Err(GithubFetchError::new(format!(
                "GitHub 返回 HTTP {status}"
            )));
        }
        response
            .json::<Value>()
            .await
            .map_err(|error| GithubFetchError::new(format!("GitHub 响应解析失败：{error}")))
    }
}

impl Default for ReqwestGithubClient {
    fn default() -> Self {
        Self::new()
    }
}

fn since_param(since_ms: Option<i64>) -> Option<String> {
    let ms = since_ms?;
    DateTime::<Utc>::from_timestamp_millis(ms)
        .map(|time| time.to_rfc3339_opts(SecondsFormat::Secs, true))
}

fn parse_time_ms(text: &str) -> i64 {
    DateTime::parse_from_rfc3339(text)
        .map(|time| time.timestamp_millis())
        .unwrap_or(0)
}

pub fn is_bot(actor: &str, actor_type: &str) -> bool {
    actor_type.eq_ignore_ascii_case("bot") || actor.ends_with("[bot]")
}

/// 白名单：空名单拒绝全部；`*` 允许全部；登录名大小写不敏感。
pub fn actor_allowed(allowlist: &[String], actor: &str) -> bool {
    if actor.trim().is_empty() {
        return false;
    }
    if allowlist.iter().any(|item| item == "*") {
        return true;
    }
    allowlist
        .iter()
        .any(|item| item.eq_ignore_ascii_case(actor))
}

/// 关键词规则：空规则放行；每行一个关键词，任一命中标题或正文即放行。
pub fn rules_match(rules_text: &str, title: &str, body: &str) -> bool {
    let keywords: Vec<String> = rules_text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_lowercase)
        .collect();
    if keywords.is_empty() {
        return true;
    }
    let haystack = format!("{title}\n{body}").to_lowercase();
    keywords.iter().any(|keyword| haystack.contains(keyword))
}

/// 确定性策略版本：模式 + 仓库 + 排序白名单 + 关键词规则。
pub fn policy_version(
    mode: crate::domain::source::SourceMode,
    config: &GithubSourceConfig,
    rules_text: &str,
) -> String {
    let mut allowlist: Vec<String> = config
        .allowlist
        .iter()
        .map(|item| item.to_lowercase())
        .collect();
    allowlist.sort();
    let canonical = format!(
        "{}|{}|{}|{}",
        mode.as_str(),
        config.repo,
        allowlist.join(","),
        rules_text
    );
    hash_token(&canonical)
}

impl GithubClient for ReqwestGithubClient {
    fn list_issues<'a>(
        &'a self,
        config: &'a GithubSourceConfig,
        since_ms: Option<i64>,
    ) -> GithubFuture<'a, Vec<GithubIssue>> {
        Box::pin(async move {
            let url = format!("{}/repos/{}/issues", self.base_url, config.repo);
            let mut query = vec![
                ("state", "all".to_string()),
                ("sort", "created".to_string()),
                ("direction", "asc".to_string()),
                ("per_page", "30".to_string()),
            ];
            if let Some(since) = since_param(since_ms) {
                query.push(("since", since));
            }
            let value = self.get_json(&url, &config.token, &query).await?;
            let items = value
                .as_array()
                .ok_or_else(|| GithubFetchError::new("GitHub issues 响应不是数组"))?;
            Ok(items.iter().filter_map(parse_issue).collect())
        })
    }

    fn list_comments<'a>(
        &'a self,
        config: &'a GithubSourceConfig,
        since_ms: Option<i64>,
    ) -> GithubFuture<'a, Vec<GithubComment>> {
        Box::pin(async move {
            let url = format!("{}/repos/{}/issues/comments", self.base_url, config.repo);
            let mut query = vec![
                ("sort", "created".to_string()),
                ("direction", "asc".to_string()),
                ("per_page", "50".to_string()),
            ];
            if let Some(since) = since_param(since_ms) {
                query.push(("since", since));
            }
            let value = self.get_json(&url, &config.token, &query).await?;
            let items = value
                .as_array()
                .ok_or_else(|| GithubFetchError::new("GitHub comments 响应不是数组"))?;
            Ok(items.iter().filter_map(parse_comment).collect())
        })
    }
}

fn actor_of(value: &Value) -> (String, String) {
    let user = value.get("user").cloned().unwrap_or(Value::Null);
    let login = user
        .get("login")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let kind = user
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    (login, kind)
}

pub fn parse_issue(value: &Value) -> Option<GithubIssue> {
    let number = value.get("number")?.as_i64()?;
    let (login, kind) = actor_of(value);
    if kind.eq_ignore_ascii_case("bot") || login.ends_with("[bot]") {
        return None;
    }
    Some(GithubIssue {
        number,
        title: value
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        body: value
            .get("body")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        url: value
            .get("html_url")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        actor: login,
        created_at: value
            .get("created_at")
            .and_then(Value::as_str)
            .map(parse_time_ms)
            .unwrap_or(0),
        is_pull_request: value
            .get("pull_request")
            .map(|item| !item.is_null())
            .unwrap_or(false),
        raw: value.clone(),
    })
}

pub fn issue_number_from_url(url: &str) -> Option<i64> {
    let tail = url.trim_end_matches('/').rsplit('/').next()?;
    tail.parse::<i64>().ok()
}

pub fn parse_comment(value: &Value) -> Option<GithubComment> {
    let id = value.get("id")?.as_i64()?;
    let (login, kind) = actor_of(value);
    if is_bot(&login, &kind) {
        return None;
    }
    let issue_number = value
        .get("issue_url")
        .and_then(Value::as_str)
        .and_then(issue_number_from_url)?;
    Some(GithubComment {
        id,
        issue_number,
        body: value
            .get("body")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        url: value
            .get("html_url")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        actor: login,
        created_at: value
            .get("created_at")
            .and_then(Value::as_str)
            .map(parse_time_ms)
            .unwrap_or(0),
        raw: value.clone(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::source::SourceMode;

    fn config() -> GithubSourceConfig {
        GithubSourceConfig {
            repo: "octo/moon".to_string(),
            token: "secret-token".to_string(),
            poll_secs: 60,
            allowlist: vec!["alice".to_string(), "*".to_string()],
        }
    }

    #[test]
    fn config_requires_repo_format_and_min_interval() {
        let ok = GithubSourceConfig::from_value(
            &json!({"repo":"octo/moon","token":"t","pollSecs":60,"allowlist":["*"]}),
            true,
        )
        .unwrap();
        assert_eq!(ok.poll_secs, 60);

        for repo in ["octo", "octo/", "/moon", "a/b/c", "a b/c"] {
            assert!(
                GithubSourceConfig::from_value(
                    &json!({"repo":repo,"token":"t","pollSecs":60}),
                    true
                )
                .is_err(),
                "{repo}"
            );
        }
        assert!(GithubSourceConfig::from_value(
            &json!({"repo":"a/b","token":"t","pollSecs":59}),
            true
        )
        .is_err());
        assert!(GithubSourceConfig::from_value(
            &json!({"repo":"a/b","token":" ","pollSecs":60}),
            true
        )
        .is_err());
    }

    #[test]
    fn allowlist_and_rules_gate() {
        assert!(actor_allowed(&["*".to_string()], "anyone"));
        assert!(actor_allowed(&["Alice".to_string()], "alice"));
        assert!(!actor_allowed(&[], "alice"));
        assert!(!actor_allowed(&["bob".to_string()], "alice"));
        assert!(!actor_allowed(&["*".to_string()], ""));

        assert!(rules_match("", "标题", "正文"));
        assert!(rules_match("登录\n崩溃", "修复登录", ""));
        assert!(rules_match("登录", "", "偶发登录崩溃"));
        assert!(!rules_match("登录\n崩溃", "优化文档", "无"));
    }

    #[test]
    fn policy_version_is_stable_and_mode_sensitive() {
        let config = config();
        let first = policy_version(SourceMode::Auto, &config, "登录");
        let second = policy_version(SourceMode::Auto, &config, "登录");
        assert_eq!(first, second);
        assert_ne!(first, policy_version(SourceMode::Observe, &config, "登录"));
        assert_ne!(first, policy_version(SourceMode::Auto, &config, "崩溃"));
    }

    #[test]
    fn parses_issue_comment_and_skips_bots_and_prs_flag() {
        let issue = json!({
            "number": 12,
            "title": "登录崩溃",
            "body": "复现步骤",
            "html_url": "https://github.com/octo/moon/issues/12",
            "user": {"login": "alice", "type": "User"},
            "created_at": "2026-01-02T03:04:05Z"
        });
        let parsed = parse_issue(&issue).unwrap();
        assert_eq!(parsed.number, 12);
        assert_eq!(parsed.actor, "alice");
        assert!(!parsed.is_pull_request);
        assert_eq!(parsed.created_at, 1_767_323_045_000);

        let pr = json!({
            "number": 13,
            "title": "PR",
            "user": {"login": "alice", "type": "User"},
            "pull_request": {"url": "x"}
        });
        assert!(parse_issue(&pr).unwrap().is_pull_request);

        let bot = json!({
            "number": 14,
            "user": {"login": "dependabot[bot]", "type": "Bot"}
        });
        assert!(parse_issue(&bot).is_none());

        let comment = json!({
            "id": 99,
            "body": "还有问题",
            "html_url": "https://github.com/octo/moon/issues/12#issuecomment-99",
            "issue_url": "https://api.github.com/repos/octo/moon/issues/12",
            "user": {"login": "bob", "type": "User"},
            "created_at": "2026-01-02T04:00:00Z"
        });
        let parsed = parse_comment(&comment).unwrap();
        assert_eq!(parsed.issue_number, 12);
        assert_eq!(parsed.actor, "bob");
    }
}
