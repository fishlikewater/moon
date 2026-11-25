//! `moon` 命令行的共享底座：数据目录与端点解析、HTTP 客户端与统一错误。
//!
//! CLI 只面向本机：端点固定为 `http://127.0.0.1:<port>`，主令牌只从数据目录的
//! `endpoint.json` 读取，不提供命令行参数或远程地址入口。

use std::path::PathBuf;
use std::time::Duration;

use serde_json::Value;

use crate::access::ENDPOINT_FILE_NAME;
use crate::config::home_data_dir;

pub mod mcp;

/// 单次 HTTP 请求超时。
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);

/// 非 JSON 错误体在错误消息中的最大字符数。
const MAX_ERROR_BODY_CHARS: usize = 500;

/// CLI 统一错误：用法错误退出码 2，运行错误退出码 1。
#[derive(Debug, Clone)]
pub struct CliError {
    message: String,
    usage: bool,
}

impl CliError {
    pub fn usage(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            usage: true,
        }
    }

    pub fn runtime(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            usage: false,
        }
    }

    pub fn message(&self) -> &str {
        &self.message
    }

    pub fn is_usage(&self) -> bool {
        self.usage
    }
}

impl std::fmt::Display for CliError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for CliError {}

/// 本机端点：监听端口、主令牌与数据目录。
///
/// `Debug` 隐藏令牌，避免 `{:?}` 意外把凭据写入日志或错误输出。
#[derive(Clone)]
pub struct Endpoint {
    /// 固定为本机回环地址，端口来自 `endpoint.json`。
    pub base_url: String,
    pub data_dir: PathBuf,
    token: String,
}

impl std::fmt::Debug for Endpoint {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Endpoint")
            .field("base_url", &self.base_url)
            .field("data_dir", &self.data_dir)
            .field("token", &"<redacted>")
            .finish()
    }
}

impl Endpoint {
    pub fn token(&self) -> &str {
        &self.token
    }
}

/// 解析本机端点：`--data-dir` > `MOON_DATA_DIR` > `~/.moon`。
pub fn resolve_endpoint(data_dir: Option<PathBuf>) -> Result<Endpoint, CliError> {
    let data_dir = data_dir
        .or_else(|| std::env::var_os("MOON_DATA_DIR").map(PathBuf::from))
        .unwrap_or_else(home_data_dir);
    let path = data_dir.join(ENDPOINT_FILE_NAME);
    let raw = std::fs::read_to_string(&path).map_err(|error| {
        CliError::runtime(format!(
            "无法读取端点文件 {}：{error}。请先启动 Moon 桌面版或 moon-server，或用 --data-dir 指向其数据目录。",
            path.display()
        ))
    })?;
    let value: Value = serde_json::from_str(&raw).map_err(|error| {
        CliError::runtime(format!("端点文件格式无效 {}：{error}", path.display()))
    })?;
    let port = value
        .get("port")
        .and_then(Value::as_u64)
        .and_then(|port| u16::try_from(port).ok())
        .filter(|port| *port != 0)
        .ok_or_else(|| {
            CliError::runtime(format!("端点文件缺少有效端口：{}", path.display()))
        })?;
    let token = value
        .get("token")
        .and_then(Value::as_str)
        .filter(|token| is_valid_token(token))
        .ok_or_else(|| {
            CliError::runtime(format!("端点文件缺少有效令牌：{}", path.display()))
        })?;
    Ok(Endpoint {
        base_url: format!("http://127.0.0.1:{port}"),
        data_dir,
        token: token.to_string(),
    })
}

/// 令牌形状与守卫一致：64 位十六进制。
fn is_valid_token(token: &str) -> bool {
    token.len() == 64 && token.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// 只经本机端点的 JSON HTTP 客户端。
#[derive(Clone)]
pub struct ApiClient {
    base_url: String,
    token: String,
    http: reqwest::Client,
}

impl ApiClient {
    pub fn new(endpoint: &Endpoint) -> Result<Self, CliError> {
        let http = reqwest::Client::builder()
            .timeout(REQUEST_TIMEOUT)
            .build()
            .map_err(|error| CliError::runtime(format!("无法创建 HTTP 客户端：{error}")))?;
        Ok(Self {
            base_url: endpoint.base_url.clone(),
            token: endpoint.token.clone(),
            http,
        })
    }

    pub async fn get_json(&self, path: &str) -> Result<Value, CliError> {
        let (_, body) = self.send(reqwest::Method::GET, path, None).await?;
        Ok(body)
    }

    /// 本机端点前缀（不含令牌），供 MCP `moon_status` 展示。
    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    pub async fn post_json(&self, path: &str, body: &Value) -> Result<(u16, Value), CliError> {
        self.send(reqwest::Method::POST, path, Some(body)).await
    }

    async fn send(
        &self,
        method: reqwest::Method,
        path: &str,
        body: Option<&Value>,
    ) -> Result<(u16, Value), CliError> {
        let url = format!("{}{}", self.base_url, path);
        let mut request = self.http.request(method.clone(), &url).bearer_auth(&self.token);
        if let Some(body) = body {
            let payload = serde_json::to_vec(body)
                .map_err(|error| CliError::runtime(format!("无法序列化请求体：{error}")))?;
            request = request
                .header(reqwest::header::CONTENT_TYPE, "application/json")
                .body(payload);
        }
        let response = request.send().await.map_err(|error| {
            CliError::runtime(format!(
                "请求失败（{} {url}）：{error}",
                method.as_str()
            ))
        })?;
        let status = response.status();
        let text = response.text().await.map_err(|error| {
            CliError::runtime(format!(
                "读取响应失败（{} {url}）：{error}",
                method.as_str()
            ))
        })?;
        let body = if text.trim().is_empty() {
            Value::Null
        } else {
            serde_json::from_str(&text).unwrap_or(Value::Null)
        };
        if !status.is_success() {
            let message = body
                .pointer("/error/message")
                .and_then(Value::as_str)
                .map(str::to_string)
                .unwrap_or_else(|| truncate(&text, MAX_ERROR_BODY_CHARS));
            return Err(CliError::runtime(format!(
                "请求失败（{} {url}，HTTP {}）：{message}",
                method.as_str(),
                status.as_u16()
            )));
        }
        Ok((status.as_u16(), body))
    }
}

/// 输出缩进 JSON（`--json` 与 MCP 工具结果的统一序列化）。
pub fn to_pretty_json(value: &Value) -> Result<String, CliError> {
    serde_json::to_string_pretty(value)
        .map_err(|error| CliError::runtime(format!("无法生成 JSON 输出：{error}")))
}

fn truncate(text: &str, max_chars: usize) -> String {
    let trimmed = text.trim();
    if trimmed.chars().count() <= max_chars {
        return trimmed.to_string();
    }
    let truncated: String = trimmed.chars().take(max_chars).collect();
    format!("{truncated}…")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_endpoint(dir: &std::path::Path, value: &Value) {
        std::fs::write(
            dir.join(ENDPOINT_FILE_NAME),
            serde_json::to_string(value).unwrap(),
        )
        .unwrap();
    }

    #[test]
    fn resolve_endpoint_reads_port_and_token() {
        let dir = tempfile::tempdir().unwrap();
        let token = "a".repeat(64);
        write_endpoint(dir.path(), &serde_json::json!({ "port": 62092, "token": token }));
        let endpoint = resolve_endpoint(Some(dir.path().to_path_buf())).unwrap();
        assert_eq!(endpoint.base_url, "http://127.0.0.1:62092");
        assert_eq!(endpoint.token(), token);
        assert_eq!(endpoint.data_dir, dir.path());
    }

    #[test]
    fn missing_endpoint_reports_file_path() {
        let dir = tempfile::tempdir().unwrap();
        let error = resolve_endpoint(Some(dir.path().to_path_buf())).unwrap_err();
        assert!(!error.is_usage());
        assert!(error.message().contains("endpoint.json"));
        assert!(error.message().contains(&dir.path().display().to_string()));
    }

    #[test]
    fn invalid_token_or_port_is_rejected() {
        let dir = tempfile::tempdir().unwrap();
        write_endpoint(
            dir.path(),
            &serde_json::json!({ "port": 3000, "token": "not-a-token" }),
        );
        let token_error = resolve_endpoint(Some(dir.path().to_path_buf())).unwrap_err();
        assert!(token_error.message().contains("有效令牌"));

        write_endpoint(
            dir.path(),
            &serde_json::json!({ "port": 0, "token": "a".repeat(64) }),
        );
        let port_error = resolve_endpoint(Some(dir.path().to_path_buf())).unwrap_err();
        assert!(port_error.message().contains("有效端口"));
    }

    #[test]
    fn debug_repr_redacts_token() {
        let dir = tempfile::tempdir().unwrap();
        let token = "b".repeat(64);
        write_endpoint(
            dir.path(),
            &serde_json::json!({ "port": 3000, "token": token }),
        );
        let endpoint = resolve_endpoint(Some(dir.path().to_path_buf())).unwrap();
        let rendered = format!("{endpoint:?}");
        assert!(rendered.contains("<redacted>"), "{rendered}");
        assert!(!rendered.contains(&token), "{rendered}");
    }
}
