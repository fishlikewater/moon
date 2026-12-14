//! `moon` 命令行的共享底座：数据目录与端点解析、HTTP 客户端与统一错误。
//!
//! CLI 只面向本机：端点固定为 `http://127.0.0.1:<port>`，主令牌只从数据目录的
//! `endpoint.json` 读取，不提供命令行参数或远程地址入口。

use std::path::PathBuf;
use std::time::Duration;

use serde_json::{json, Value};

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

/// 本机端点前缀（取自数据目录的 `endpoint.json`）；读取失败返回空串。
///
/// 只用于注入 `MOON_API_BASE` 等展示性环境变量，不携带令牌。
pub fn endpoint_base_url(data_dir: &std::path::Path) -> String {
    let path = data_dir.join(ENDPOINT_FILE_NAME);
    let port = std::fs::read_to_string(&path)
        .ok()
        .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
        .and_then(|value| value.get("port").and_then(Value::as_u64))
        .and_then(|port| u16::try_from(port).ok())
        .filter(|port| *port != 0);
    port.map(|port| format!("http://127.0.0.1:{port}"))
        .unwrap_or_default()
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

/// `moon` / `moon-server` 共用的 CLI 用法。
pub const USAGE_BODY: &str = "\
用法:
  moon [--data-dir <DIR>] [--json] <command> [args]

命令:
  status                         显示端点、数据目录与健康状态
  rooms [--kind group|direct]    列出房间（默认普通房间）
  agents                         列出智能体
  tasks <roomId>                 列出房间任务
  sessions                       列出跨房间会话
  send <roomId> <content...>     向房间发送用户消息
                                  （可加 --idempotency-key <key> 安全重试）
  report <state> [--summary TEXT] [--run <runId>]
                                 汇报执行器状态（progress|waiting|ready|
                                 blocked|failed|dropped）；缺省用 MOON_RUN_ID
  ask <question...> [--option A] [--timeout SECS] [--run <runId>]
                                 提出一个问题并等待回答；缺省用 MOON_RUN_ID
  mcp                            以 stdio 运行 MCP 服务
  memory list <agentId> [--include-revoked]
                                 列出受控记忆条目
  memory add <agentId> <content...>
                                 追加一条受控记忆
  memory revoke <agentId> <entryId> [--reason <text>]
                                 撤销一条受控记忆

选项:
  --data-dir <DIR>  数据目录（默认 MOON_DATA_DIR 或 ~/.moon）
  --idempotency-key <KEY>  send 的幂等键；同键重复提交不重复启动运行
  --include-revoked  memory list 同时返回已撤销条目
  --reason <text>   memory revoke 的撤销原因
  --run <runId>     report/ask 的运行 ID（默认读取 MOON_RUN_ID）
  --summary <text>  report 的状态摘要
  --option <label>  ask 的可选答案项（可重复）
  --timeout <secs>  ask 的等待秒数（服务端夹取 60–3600，默认 300）
  --json            输出 JSON
  -h, --help        显示帮助";

const ASK_POLL_INTERVAL: Duration = Duration::from_millis(1000);
const ASK_TIMEOUT_SLACK_SECS: i64 = 15;

/// 子命令解析结果。
#[derive(Debug)]
enum Command {
    Status,
    Rooms { kind: Option<String> },
    Agents,
    Tasks { room_id: i64 },
    Sessions,
    Send {
        room_id: i64,
        content: String,
        idempotency_key: Option<String>,
    },
    Report {
        state: String,
        summary: Option<String>,
    },
    Ask {
        question: String,
        options: Vec<String>,
        timeout_secs: Option<i64>,
    },
    Memory { action: MemoryAction },
    Mcp,
    Help,
}

#[derive(Debug)]
enum MemoryAction {
    List {
        agent_id: i64,
        include_revoked: bool,
    },
    Add {
        agent_id: i64,
        content: String,
    },
    Revoke {
        agent_id: i64,
        entry_id: i64,
        reason: Option<String>,
    },
}

#[derive(Debug)]
struct Options {
    data_dir: Option<PathBuf>,
    json: bool,
    run_id: Option<i64>,
    command: Command,
}

/// `moon` 命令行入口；`moon-server` 以同样参数直接转发到这里。
pub async fn run(argv: Vec<String>) -> Result<(), CliError> {
    let options = parse_args(argv)?;
    if matches!(options.command, Command::Help) {
        println!(
            "moon {} — Moon 本地命令行\n\n{USAGE_BODY}",
            env!("CARGO_PKG_VERSION")
        );
        return Ok(());
    }
    let endpoint = resolve_endpoint(options.data_dir.clone())?;
    let client = ApiClient::new(&endpoint)?;
    match options.command {
        Command::Status => status(&client, &endpoint, options.json).await,
        Command::Rooms { kind } => rooms(&client, kind, options.json).await,
        Command::Agents => agents(&client, options.json).await,
        Command::Tasks { room_id } => tasks(&client, room_id, options.json).await,
        Command::Sessions => sessions(&client, options.json).await,
        Command::Send {
            room_id,
            content,
            idempotency_key,
        } => send(&client, room_id, &content, idempotency_key, options.json).await,
        Command::Report { state, summary } => {
            let run_id = require_run_id(options.run_id)?;
            let body = submit_report(&client, run_id, &state, summary.as_deref()).await?;
            if options.json {
                println!("{}", to_pretty_json(&body)?);
            } else {
                println!("已汇报：run={run_id} state={state}");
            }
            Ok(())
        }
        Command::Ask {
            question,
            options: choices,
            timeout_secs,
        } => {
            let run_id = require_run_id(options.run_id)?;
            let record =
                ask_question(&client, run_id, &question, &choices, timeout_secs).await?;
            if options.json {
                println!("{}", to_pretty_json(&record)?);
                return Ok(());
            }
            println!("{}", decision_text(&record));
            Ok(())
        }
        Command::Memory { action } => memory(&client, action, options.json).await,
        Command::Mcp => mcp::serve(client).await,
        Command::Help => Ok(()),
    }
}

fn parse_args(argv: Vec<String>) -> Result<Options, CliError> {
    let mut data_dir = None;
    let mut json = false;
    let mut kind = None;
    let mut idempotency_key = None;
    let mut include_revoked = false;
    let mut reason: Option<String> = None;
    let mut run_id: Option<i64> = None;
    let mut summary: Option<String> = None;
    let mut timeout_secs: Option<i64> = None;
    let mut question_options: Vec<String> = Vec::new();
    let mut positional = Vec::new();
    let mut iter = argv.into_iter();
    while let Some(argument) = iter.next() {
        match argument.as_str() {
            "--data-dir" => {
                let value = iter
                    .next()
                    .ok_or_else(|| CliError::usage("--data-dir 需要一个目录参数"))?;
                data_dir = Some(PathBuf::from(value));
            }
            "--json" => json = true,
            "-h" | "--help" => {
                return Ok(Options {
                    data_dir,
                    json,
                    run_id,
                    command: Command::Help,
                });
            }
            "--idempotency-key" => {
                let value = iter
                    .next()
                    .ok_or_else(|| CliError::usage("--idempotency-key 需要一个键值"))?;
                if value.trim().is_empty() {
                    return Err(CliError::usage("--idempotency-key 不能为空"));
                }
                idempotency_key = Some(value);
            }
            "--include-revoked" => include_revoked = true,
            "--reason" => {
                let value = iter
                    .next()
                    .ok_or_else(|| CliError::usage("--reason 需要一个文本参数"))?;
                if value.trim().is_empty() {
                    return Err(CliError::usage("--reason 不能为空"));
                }
                reason = Some(value);
            }
            "--kind" => {
                let value = iter
                    .next()
                    .ok_or_else(|| CliError::usage("--kind 需要 group 或 direct"))?;
                kind = Some(value);
            }
            "--run" => {
                let value = iter
                    .next()
                    .ok_or_else(|| CliError::usage("--run 需要一个运行 ID"))?;
                run_id = Some(parse_positive_id(&value, "运行")?);
            }
            "--summary" => {
                let value = iter
                    .next()
                    .ok_or_else(|| CliError::usage("--summary 需要一个文本参数"))?;
                if value.trim().is_empty() {
                    return Err(CliError::usage("--summary 不能为空"));
                }
                summary = Some(value);
            }
            "--timeout" => {
                let value = iter
                    .next()
                    .ok_or_else(|| CliError::usage("--timeout 需要整数秒"))?;
                timeout_secs = Some(parse_positive_id(&value, "超时秒数")?);
            }
            "--option" => {
                let value = iter
                    .next()
                    .ok_or_else(|| CliError::usage("--option 需要一个答案项"))?;
                if value.trim().is_empty() {
                    return Err(CliError::usage("--option 不能为空"));
                }
                question_options.push(value);
            }
            other if other.starts_with('-') => {
                return Err(CliError::usage(format!("未知参数：{other}")));
            }
            other => positional.push(other.to_string()),
        }
    }
    let has_idempotency_key = idempotency_key.is_some();
    let Some(name) = positional.first().cloned() else {
        return Err(CliError::usage("缺少子命令，使用 --help 查看用法"));
    };
    let rest = &positional[1..];
    let command = match name.as_str() {
        "status" => {
            require_no_arguments(rest)?;
            Command::Status
        }
        "rooms" => {
            require_no_arguments(rest)?;
            let kind = match kind.as_deref() {
                None => None,
                Some(value @ ("group" | "direct")) => Some(value.to_string()),
                Some(other) => {
                    return Err(CliError::usage(format!(
                        "--kind 必须是 group 或 direct：{other}"
                    )));
                }
            };
            Command::Rooms { kind }
        }
        "agents" => {
            require_no_arguments(rest)?;
            Command::Agents
        }
        "tasks" => {
            let raw = rest
                .first()
                .ok_or_else(|| CliError::usage("tasks 需要一个房间 ID：moon tasks <roomId>"))?;
            if rest.len() > 1 {
                return Err(CliError::usage("tasks 只接受一个房间 ID"));
            }
            Command::Tasks {
                room_id: parse_positive_id(raw, "房间")?,
            }
        }
        "sessions" => {
            require_no_arguments(rest)?;
            Command::Sessions
        }
        "mcp" => {
            require_no_arguments(rest)?;
            Command::Mcp
        }
        "send" => {
            if rest.len() < 2 {
                return Err(CliError::usage(
                    "send 需要房间 ID 与消息内容：moon send <roomId> <content...>",
                ));
            }
            Command::Send {
                room_id: parse_positive_id(&rest[0], "房间")?,
                content: rest[1..].join(" "),
                idempotency_key,
            }
        }
        "report" => {
            let state = rest
                .first()
                .ok_or_else(|| {
                    CliError::usage(
                        "report 需要一个状态：moon report <progress|waiting|ready|blocked|failed|dropped>",
                    )
                })?
                .clone();
            if rest.len() > 1 {
                return Err(CliError::usage("report 只接受一个状态参数"));
            }
            Command::Report {
                state,
                summary: summary.clone(),
            }
        }
        "ask" => {
            if rest.is_empty() {
                return Err(CliError::usage("ask 需要问题内容：moon ask \"<question>\""));
            }
            Command::Ask {
                question: rest.join(" "),
                options: question_options.clone(),
                timeout_secs,
            }
        }
        "memory" => Command::Memory {
            action: parse_memory(rest, include_revoked, reason.clone())?,
        },
        other => return Err(CliError::usage(format!("未知子命令：{other}"))),
    };
    if kind.is_some() && !matches!(&command, Command::Rooms { .. }) {
        return Err(CliError::usage("--kind 只用于 rooms 子命令"));
    }
    if has_idempotency_key && !matches!(&command, Command::Send { .. }) {
        return Err(CliError::usage("--idempotency-key 只用于 send 子命令"));
    }
    if include_revoked
        && !matches!(
            &command,
            Command::Memory {
                action: MemoryAction::List { .. }
            }
        )
    {
        return Err(CliError::usage("--include-revoked 只用于 memory list"));
    }
    if reason.is_some()
        && !matches!(
            &command,
            Command::Memory {
                action: MemoryAction::Revoke { .. }
            }
        )
    {
        return Err(CliError::usage("--reason 只用于 memory revoke"));
    }
    if summary.is_some() && !matches!(&command, Command::Report { .. }) {
        return Err(CliError::usage("--summary 只用于 report 子命令"));
    }
    if (!question_options.is_empty() || timeout_secs.is_some())
        && !matches!(&command, Command::Ask { .. })
    {
        return Err(CliError::usage("--option/--timeout 只用于 ask 子命令"));
    }
    if run_id.is_some()
        && !matches!(&command, Command::Report { .. } | Command::Ask { .. })
    {
        return Err(CliError::usage("--run 只用于 report/ask 子命令"));
    }
    Ok(Options {
        data_dir,
        json,
        run_id,
        command,
    })
}

fn require_no_arguments(rest: &[String]) -> Result<(), CliError> {
    if rest.is_empty() {
        Ok(())
    } else {
        Err(CliError::usage(format!("多余参数：{}", rest.join(" "))))
    }
}

fn parse_positive_id(raw: &str, label: &str) -> Result<i64, CliError> {
    raw.parse::<i64>()
        .ok()
        .filter(|value| *value > 0)
        .ok_or_else(|| CliError::usage(format!("{label} ID 必须是正整数：{raw}")))
}

/// 运行 ID：显式参数优先，否则读取运行环境。
pub(crate) fn require_run_id(explicit: Option<i64>) -> Result<i64, CliError> {
    if let Some(run_id) = explicit {
        return Ok(run_id);
    }
    std::env::var("MOON_RUN_ID")
        .ok()
        .and_then(|raw| raw.trim().parse::<i64>().ok())
        .filter(|run_id| *run_id > 0)
        .ok_or_else(|| {
            CliError::usage("缺少运行 ID：传 --run <runId> 或在运行环境内使用 MOON_RUN_ID")
        })
}

/// 提交运行汇报；返回服务端响应。
pub(crate) async fn submit_report(
    client: &ApiClient,
    run_id: i64,
    state: &str,
    summary: Option<&str>,
) -> Result<Value, CliError> {
    let mut payload = json!({ "state": state });
    if let Some(summary) = summary {
        payload["summary"] = json!(summary);
    }
    let (status, body) = client
        .post_json(&format!("/api/runs/{run_id}/report"), &payload)
        .await?;
    if status != 200 {
        return Err(CliError::runtime(format!(
            "汇报返回非预期状态：HTTP {status}"
        )));
    }
    Ok(body)
}

/// 创建提问并轮询答案；超时、取消或过期都返回运行错误。
pub(crate) async fn ask_question(
    client: &ApiClient,
    run_id: i64,
    question: &str,
    options: &[String],
    timeout_secs: Option<i64>,
) -> Result<Value, CliError> {
    let mut payload = json!({ "question": question });
    if !options.is_empty() {
        payload["options"] = json!(options);
    }
    if let Some(secs) = timeout_secs {
        payload["timeoutSecs"] = json!(secs);
    }
    let (status, created) = client
        .post_json(&format!("/api/runs/{run_id}/questions"), &payload)
        .await?;
    if status != 200 {
        return Err(CliError::runtime(format!(
            "创建提问返回非预期状态：HTTP {status}"
        )));
    }
    let request_id = created
        .get("id")
        .and_then(Value::as_str)
        .ok_or_else(|| CliError::runtime("创建提问响应缺少 id"))?
        .to_string();
    let wait_secs = timeout_secs.unwrap_or(300);
    let deadline = tokio::time::Instant::now()
        + std::time::Duration::from_secs((wait_secs + ASK_TIMEOUT_SLACK_SECS).max(1) as u64);
    loop {
        let record = client
            .get_json(&format!("/api/runs/{run_id}/questions/{request_id}"))
            .await?;
        let status = record
            .get("status")
            .and_then(Value::as_str)
            .unwrap_or("pending")
            .to_string();
        if status != "pending" {
            return finish_question(record, &status);
        }
        if tokio::time::Instant::now() >= deadline {
            return Err(CliError::runtime("等待回答超时"));
        }
        tokio::time::sleep(ASK_POLL_INTERVAL).await;
    }
}

fn finish_question(record: Value, status: &str) -> Result<Value, CliError> {
    match status {
        "resolved" => Ok(record),
        "expired" => Err(CliError::runtime("提问已过期，未获得回答")),
        "cancelled" => Err(CliError::runtime("提问已被取消")),
        "declined" => Err(CliError::runtime("提问已被拒绝")),
        "orphaned" | "abandoned" => Err(CliError::runtime("提问已被放弃")),
        other => Err(CliError::runtime(format!("未知提问状态：{other}"))),
    }
}

/// 从提问记录里取出可打印的答案文本。
fn decision_text(record: &Value) -> String {
    let decision = record.get("decision");
    let kind = decision
        .and_then(|value| value.get("type"))
        .and_then(Value::as_str);
    match kind {
        Some("answered") => decision
            .and_then(|value| value.get("text"))
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        Some("selected") => {
            let option_id = decision
                .and_then(|value| value.get("optionId"))
                .and_then(Value::as_str)
                .unwrap_or_default();
            record
                .pointer("/request/options")
                .and_then(Value::as_array)
                .and_then(|options| {
                    options.iter().find(|option| {
                        option.get("id").and_then(Value::as_str) == Some(option_id)
                    })
                })
                .and_then(|option| option.get("label"))
                .and_then(Value::as_str)
                .map(str::to_string)
                .unwrap_or_else(|| option_id.to_string())
        }
        _ => String::new(),
    }
}

fn parse_memory(
    rest: &[String],
    include_revoked: bool,
    reason: Option<String>,
) -> Result<MemoryAction, CliError> {
    let Some(action) = rest.first() else {
        return Err(CliError::usage(
            "memory 需要 list、add 或 revoke：moon memory <list|add|revoke> ...",
        ));
    };
    match action.as_str() {
        "list" => {
            let raw = rest.get(1).ok_or_else(|| {
                CliError::usage("memory list 需要智能体 ID：moon memory list <agentId>")
            })?;
            if rest.len() > 2 {
                return Err(CliError::usage("memory list 只接受一个智能体 ID"));
            }
            Ok(MemoryAction::List {
                agent_id: parse_positive_id(raw, "智能体")?,
                include_revoked,
            })
        }
        "add" => {
            if rest.len() < 3 {
                return Err(CliError::usage(
                    "memory add 需要智能体 ID 与内容：moon memory add <agentId> <content...>",
                ));
            }
            Ok(MemoryAction::Add {
                agent_id: parse_positive_id(&rest[1], "智能体")?,
                content: rest[2..].join(" "),
            })
        }
        "revoke" => {
            let agent = rest.get(1).ok_or_else(|| {
                CliError::usage(
                    "memory revoke 需要智能体 ID 与条目 ID：moon memory revoke <agentId> <entryId>",
                )
            })?;
            let entry = rest.get(2).ok_or_else(|| {
                CliError::usage(
                    "memory revoke 需要智能体 ID 与条目 ID：moon memory revoke <agentId> <entryId>",
                )
            })?;
            if rest.len() > 3 {
                return Err(CliError::usage(
                    "memory revoke 只接受智能体 ID 与条目 ID",
                ));
            }
            Ok(MemoryAction::Revoke {
                agent_id: parse_positive_id(agent, "智能体")?,
                entry_id: parse_positive_id(entry, "记忆条目")?,
                reason,
            })
        }
        other => Err(CliError::usage(format!(
            "未知 memory 动作：{other}（可用 list、add、revoke）"
        ))),
    }
}

async fn status(
    client: &ApiClient,
    endpoint: &Endpoint,
    json: bool,
) -> Result<(), CliError> {
    let health = client.get_json("/api/health").await?;
    let ok = health.get("ok").and_then(Value::as_bool).unwrap_or(false);
    if json {
        println!(
            "{}",
            to_pretty_json(&json!({
                "ok": ok,
                "version": env!("CARGO_PKG_VERSION"),
                "baseUrl": &endpoint.base_url,
                "dataDir": &endpoint.data_dir,
            }))?
        );
        return Ok(());
    }
    println!("Moon {}", env!("CARGO_PKG_VERSION"));
    println!("端点 {}", endpoint.base_url);
    println!("数据目录 {}", endpoint.data_dir.display());
    println!("健康 {}", if ok { "正常" } else { "异常" });
    Ok(())
}

async fn rooms(client: &ApiClient, kind: Option<String>, json: bool) -> Result<(), CliError> {
    let path = match kind {
        Some(kind) => format!("/api/rooms?kind={kind}"),
        None => "/api/rooms".to_string(),
    };
    let rooms = client.get_json(&path).await?;
    if json {
        println!("{}", to_pretty_json(&rooms)?);
        return Ok(());
    }
    for room in rooms.as_array().map(Vec::as_slice).unwrap_or_default() {
        println!(
            "{}\t{}\t{}\t{} 位成员",
            room.get("id").and_then(Value::as_i64).unwrap_or_default(),
            room.get("name").and_then(Value::as_str).unwrap_or(""),
            room.get("roomType").and_then(Value::as_str).unwrap_or(""),
            room.get("memberIds")
                .and_then(Value::as_array)
                .map_or(0, Vec::len),
        );
    }
    Ok(())
}

async fn agents(client: &ApiClient, json: bool) -> Result<(), CliError> {
    let agents = client.get_json("/api/agents").await?;
    if json {
        println!("{}", to_pretty_json(&agents)?);
        return Ok(());
    }
    for agent in agents.as_array().map(Vec::as_slice).unwrap_or_default() {
        println!(
            "{}\t{}\t{}",
            agent.get("id").and_then(Value::as_i64).unwrap_or_default(),
            agent.get("name").and_then(Value::as_str).unwrap_or(""),
            agent
                .get("harness")
                .and_then(Value::as_str)
                .unwrap_or(""),
        );
    }
    Ok(())
}

async fn tasks(client: &ApiClient, room_id: i64, json: bool) -> Result<(), CliError> {
    let tasks = client
        .get_json(&format!("/api/rooms/{room_id}/tasks"))
        .await?;
    if json {
        println!("{}", to_pretty_json(&tasks)?);
        return Ok(());
    }
    for task in tasks.as_array().map(Vec::as_slice).unwrap_or_default() {
        println!(
            "{}\t{}\t{}",
            task.get("id").and_then(Value::as_i64).unwrap_or_default(),
            task.get("status").and_then(Value::as_str).unwrap_or(""),
            task.get("title").and_then(Value::as_str).unwrap_or(""),
        );
    }
    Ok(())
}

async fn sessions(client: &ApiClient, json: bool) -> Result<(), CliError> {
    let sessions = client.get_json("/api/sessions").await?;
    if json {
        println!("{}", to_pretty_json(&sessions)?);
        return Ok(());
    }
    for session in sessions.as_array().map(Vec::as_slice).unwrap_or_default() {
        println!(
            "{}\t{}\t{}\t{}",
            session.get("id").and_then(Value::as_i64).unwrap_or_default(),
            session
                .get("roomName")
                .and_then(Value::as_str)
                .unwrap_or(""),
            session
                .get("agentName")
                .and_then(Value::as_str)
                .unwrap_or(""),
            session.get("status").and_then(Value::as_str).unwrap_or(""),
        );
    }
    Ok(())
}

async fn send(
    client: &ApiClient,
    room_id: i64,
    content: &str,
    idempotency_key: Option<String>,
    json: bool,
) -> Result<(), CliError> {
    let mut payload = json!({ "content": content });
    if let Some(key) = idempotency_key.as_deref() {
        payload["idempotencyKey"] = json!(key);
    }
    let (status, body) = client
        .post_json(&format!("/api/rooms/{room_id}/messages"), &payload)
        .await?;
    // 202：新消息已接受；200：同一幂等键的重放。
    if status != 202 && status != 200 {
        return Err(CliError::runtime(format!(
            "发送消息返回非预期状态：HTTP {status}"
        )));
    }
    let replayed = body
        .get("idempotentReplay")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if json {
        println!(
            "{}",
            to_pretty_json(&json!({ "status": status, "body": body }))?
        );
        return Ok(());
    }
    let message_id = body
        .pointer("/userMessage/id")
        .and_then(Value::as_i64)
        .map(|id| id.to_string())
        .unwrap_or_else(|| "null".to_string());
    println!(
        "已发送：messageId={message_id} roomId={room_id}{}",
        if replayed { "（重放）" } else { "" }
    );
    Ok(())
}

async fn memory(client: &ApiClient, action: MemoryAction, json: bool) -> Result<(), CliError> {
    match action {
        MemoryAction::List {
            agent_id,
            include_revoked,
        } => {
            let path = if include_revoked {
                format!("/api/agents/{agent_id}/memories?includeRevoked=1")
            } else {
                format!("/api/agents/{agent_id}/memories")
            };
            let entries = client.get_json(&path).await?;
            if json {
                println!("{}", to_pretty_json(&entries)?);
                return Ok(());
            }
            for entry in entries.as_array().map(Vec::as_slice).unwrap_or_default() {
                let revoked = entry.get("revokedAt").and_then(Value::as_i64);
                println!(
                    "{}\t{}\t{}\t{}{}",
                    entry.get("id").and_then(Value::as_i64).unwrap_or_default(),
                    entry
                        .get("source")
                        .and_then(Value::as_str)
                        .unwrap_or_default(),
                    entry
                        .get("createdAt")
                        .and_then(Value::as_i64)
                        .unwrap_or_default(),
                    if revoked.is_some() { "[已撤销] " } else { "" },
                    entry
                        .get("content")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                );
            }
        }
        MemoryAction::Add { agent_id, content } => {
            let payload = json!({ "content": content, "source": "cli" });
            let (status, body) = client
                .post_json(&format!("/api/agents/{agent_id}/memories"), &payload)
                .await?;
            if status != 201 {
                return Err(CliError::runtime(format!(
                    "添加记忆返回非预期状态：HTTP {status}"
                )));
            }
            if json {
                println!("{}", to_pretty_json(&body)?);
                return Ok(());
            }
            println!(
                "已添加记忆 #{}（智能体 {agent_id}）",
                body.get("id").and_then(Value::as_i64).unwrap_or_default()
            );
        }
        MemoryAction::Revoke {
            agent_id,
            entry_id,
            reason,
        } => {
            let mut payload = json!({});
            if let Some(reason) = reason {
                payload["reason"] = json!(reason);
            }
            let (_, body) = client
                .post_json(
                    &format!("/api/agents/{agent_id}/memories/{entry_id}/revoke"),
                    &payload,
                )
                .await?;
            if json {
                println!("{}", to_pretty_json(&body)?);
                return Ok(());
            }
            println!("已撤销记忆 #{entry_id}（智能体 {agent_id}）");
        }
    }
    Ok(())
}

#[cfg(test)]
mod command_tests {
    use super::*;

    fn parse(argv: &[&str]) -> Result<Options, CliError> {
        parse_args(argv.iter().map(|value| value.to_string()).collect())
    }

    #[test]
    fn report_accepts_state_and_summary() {
        let options = parse(&["report", "ready", "--summary", "完成"]).unwrap();
        match options.command {
            Command::Report { state, summary } => {
                assert_eq!(state, "ready");
                assert_eq!(summary.as_deref(), Some("完成"));
            }
            _ => panic!("应为 report"),
        }
        assert!(parse(&["report"]).unwrap_err().is_usage());
        assert!(parse(&["report", "ready", "extra"]).unwrap_err().is_usage());
        assert!(parse(&["report", "ready", "--option", "A"])
            .unwrap_err()
            .is_usage());
    }

    #[test]
    fn ask_collects_options_and_timeout() {
        let options = parse(&[
            "ask", "继续吗", "--option", "继续", "--option", "停止", "--timeout", "120",
        ])
        .unwrap();
        match options.command {
            Command::Ask {
                question,
                options,
                timeout_secs,
            } => {
                assert_eq!(question, "继续吗");
                assert_eq!(options, vec!["继续".to_string(), "停止".to_string()]);
                assert_eq!(timeout_secs, Some(120));
            }
            _ => panic!("应为 ask"),
        }
        assert!(parse(&["ask"]).unwrap_err().is_usage());
        assert!(parse(&["ask", "问题", "--summary", "x"])
            .unwrap_err()
            .is_usage());
    }

    #[test]
    fn decision_text_reads_answer_and_option_label() {
        let answered = json!({
            "decision": { "type": "answered", "text": "好的" },
        });
        assert_eq!(decision_text(&answered), "好的");

        let selected = json!({
            "decision": { "type": "selected", "optionId": "option-2" },
            "request": {
                "options": [
                    { "id": "option-1", "label": "继续" },
                    { "id": "option-2", "label": "停止" }
                ]
            }
        });
        assert_eq!(decision_text(&selected), "停止");
    }

    #[test]
    fn finish_question_maps_terminal_statuses() {
        let record = json!({ "status": "resolved" });
        assert!(finish_question(record.clone(), "resolved").is_ok());
        for status in ["expired", "cancelled", "declined", "orphaned", "abandoned"] {
            let error = finish_question(record.clone(), status).unwrap_err();
            assert!(!error.is_usage(), "{status} 应为运行错误");
        }
    }
}
