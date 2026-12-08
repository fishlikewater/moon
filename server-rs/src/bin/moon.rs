//! `moon` 命令行入口：本机脚本通过数据目录端点调用 Moon API。
//!
//! 只面向本机主令牌；不提供令牌、远程地址或监听参数。

use std::path::PathBuf;

use moon_server::cli::{self, ApiClient, CliError};
use serde_json::{json, Value};

const USAGE_BODY: &str = "\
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
  --json            输出 JSON
  -h, --help        显示帮助";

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
    Memory {
        action: MemoryAction,
    },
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
    command: Command,
}

#[tokio::main]
async fn main() {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    match run(argv).await {
        Ok(()) => {}
        Err(error) => {
            eprintln!("moon: {error}");
            std::process::exit(if error.is_usage() { 2 } else { 1 });
        }
    }
}

async fn run(argv: Vec<String>) -> Result<(), CliError> {
    let options = parse_args(argv)?;
    if matches!(options.command, Command::Help) {
        println!("moon {} — Moon 本地命令行\n\n{USAGE_BODY}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    let endpoint = cli::resolve_endpoint(options.data_dir.clone())?;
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
        Command::Memory { action } => memory(&client, action, options.json).await,
        Command::Mcp => cli::mcp::serve(client).await,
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
    let mut positional = Vec::new();
    let mut iter = argv.into_iter();
    while let Some(argument) = iter.next() {
        match argument.as_str() {
            "--data-dir" => {
                let value = iter.next().ok_or_else(|| {
                    CliError::usage("--data-dir 需要一个目录参数")
                })?;
                data_dir = Some(PathBuf::from(value));
            }
            "--json" => json = true,
            "-h" | "--help" => {
                return Ok(Options {
                    data_dir,
                    json,
                    command: Command::Help,
                });
            }
            "--idempotency-key" => {
                let value = iter.next().ok_or_else(|| {
                    CliError::usage("--idempotency-key 需要一个键值")
                })?;
                if value.trim().is_empty() {
                    return Err(CliError::usage("--idempotency-key 不能为空"));
                }
                idempotency_key = Some(value);
            }
            "--include-revoked" => include_revoked = true,
            "--reason" => {
                let value = iter.next().ok_or_else(|| {
                    CliError::usage("--reason 需要一个文本参数")
                })?;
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
            let raw = rest.first().ok_or_else(|| {
                CliError::usage("tasks 需要一个房间 ID：moon tasks <roomId>")
            })?;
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
    Ok(Options {
        data_dir,
        json,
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
                return Err(CliError::usage("memory revoke 只接受智能体 ID 与条目 ID"));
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

async fn status(client: &ApiClient, endpoint: &cli::Endpoint, json: bool) -> Result<(), CliError> {
    let health = client.get_json("/api/health").await?;
    let ok = health.get("ok").and_then(Value::as_bool).unwrap_or(false);
    if json {
        println!(
            "{}",
            cli::to_pretty_json(&json!({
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
        println!("{}", cli::to_pretty_json(&rooms)?);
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
        println!("{}", cli::to_pretty_json(&agents)?);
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
        println!("{}", cli::to_pretty_json(&tasks)?);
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
        println!("{}", cli::to_pretty_json(&sessions)?);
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
            cli::to_pretty_json(&json!({ "status": status, "body": body }))?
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
                println!("{}", cli::to_pretty_json(&entries)?);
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
                println!("{}", cli::to_pretty_json(&body)?);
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
                println!("{}", cli::to_pretty_json(&body)?);
                return Ok(());
            }
            println!("已撤销记忆 #{entry_id}（智能体 {agent_id}）");
        }
    }
    Ok(())
}
