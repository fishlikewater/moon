//! MCP stdio 服务：逐行 JSON-RPC 与六个只读/发消息工具。
//!
//! 传输只使用 stdin/stdout：stdout 每行一个 JSON-RPC 响应，诊断写 stderr。
//! 工具执行只经 [`ApiClient`] 访问本机 Moon API，不直连数据库。

use serde_json::{json, Map, Value};

use super::{to_pretty_json, ApiClient};

/// 客户端未声明协议版本时的回退值。
pub const DEFAULT_PROTOCOL_VERSION: &str = "2024-11-05";

/// `serverInfo.name`。
pub const SERVER_NAME: &str = "moon";

/// JSON-RPC 错误：协议层（未知方法/参数）与工具执行失败分层。
struct RpcError {
    code: i64,
    message: String,
}

impl RpcError {
    fn invalid_params(message: impl Into<String>) -> Self {
        Self {
            code: -32602,
            message: message.into(),
        }
    }

    fn internal(message: impl Into<String>) -> Self {
        Self {
            code: -32603,
            message: message.into(),
        }
    }
}

/// 工具清单：名称、描述与 JSON Schema。
pub fn tools() -> Vec<Value> {
    vec![
        json!({
            "name": "moon_status",
            "description": "查看 Moon 服务健康状态与版本",
            "inputSchema": {
                "type": "object",
                "properties": {},
            },
        }),
        json!({
            "name": "moon_list_rooms",
            "description": "列出 Moon 房间；缺省只返回普通房间",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "kind": {
                        "type": "string",
                        "enum": ["group", "direct"],
                        "description": "group 普通房间（默认），direct 直聊房间",
                    },
                },
            },
        }),
        json!({
            "name": "moon_list_agents",
            "description": "列出 Moon 智能体",
            "inputSchema": {
                "type": "object",
                "properties": {},
            },
        }),
        json!({
            "name": "moon_list_tasks",
            "description": "列出指定房间的任务",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "roomId": {
                        "type": "integer",
                        "description": "房间 ID",
                    },
                },
                "required": ["roomId"],
            },
        }),
        json!({
            "name": "moon_list_sessions",
            "description": "列出跨房间智能体会话",
            "inputSchema": {
                "type": "object",
                "properties": {},
            },
        }),
        json!({
            "name": "moon_send_message",
            "description": "向房间发送一条用户消息并返回投递结果",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "roomId": {
                        "type": "integer",
                        "description": "房间 ID",
                    },
                    "content": {
                        "type": "string",
                        "minLength": 1,
                        "description": "消息内容",
                    },
                    "idempotencyKey": {
                        "type": "string",
                        "minLength": 1,
                        "maxLength": 128,
                        "description": "可选的幂等键；同键重复提交不会重复启动运行",
                    },
                },
                "required": ["roomId", "content"],
            },
        }),
        json!({
            "name": "moon_report",
            "description": "汇报当前执行器运行的结构化状态；缺省使用运行环境里的 MOON_RUN_ID",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "runId": {
                        "type": "integer",
                        "minimum": 1,
                        "description": "运行 ID；缺省读取 MOON_RUN_ID",
                    },
                    "state": {
                        "type": "string",
                        "enum": ["progress", "waiting", "ready", "blocked", "failed", "dropped"],
                        "description": "汇报状态",
                    },
                    "summary": {
                        "type": "string",
                        "minLength": 1,
                        "maxLength": 2000,
                        "description": "状态摘要",
                    },
                },
                "required": ["state"],
            },
        }),
        json!({
            "name": "moon_ask",
            "description": "向人提出一个问题并等待回答；缺省使用运行环境里的 MOON_RUN_ID",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "runId": {
                        "type": "integer",
                        "minimum": 1,
                        "description": "运行 ID；缺省读取 MOON_RUN_ID",
                    },
                    "question": {
                        "type": "string",
                        "minLength": 1,
                        "description": "问题内容",
                    },
                    "options": {
                        "type": "array",
                        "items": { "type": "string", "minLength": 1 },
                        "maxItems": 20,
                        "description": "可选答案项；缺省等待自由文本回答",
                    },
                    "timeoutSecs": {
                        "type": "integer",
                        "minimum": 60,
                        "maximum": 3600,
                        "description": "等待秒数，默认 300",
                    },
                },
                "required": ["question"],
            },
        }),
        json!({
            "name": "moon_list_memories",
            "description": "列出指定智能体的受控记忆条目；默认只返回未撤销项",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "agentId": {
                        "type": "integer",
                        "description": "智能体 ID",
                    },
                    "includeRevoked": {
                        "type": "boolean",
                        "description": "为 true 时包含已撤销条目",
                    },
                },
                "required": ["agentId"],
            },
        }),
        json!({
            "name": "moon_add_memory",
            "description": "为智能体追加一条受控记忆；下一轮运行生效，不修改当前运行",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "agentId": {
                        "type": "integer",
                        "description": "智能体 ID",
                    },
                    "content": {
                        "type": "string",
                        "minLength": 1,
                        "maxLength": 2000,
                        "description": "记忆内容（最多 2,000 字符）",
                    },
                    "runId": {
                        "type": "integer",
                        "minimum": 1,
                        "description": "可选的来源运行 ID",
                    },
                },
                "required": ["agentId", "content"],
            },
        }),
        json!({
            "name": "moon_revoke_memory",
            "description": "撤销一条受控记忆并保留审计；重复撤销幂等",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "agentId": {
                        "type": "integer",
                        "description": "智能体 ID",
                    },
                    "entryId": {
                        "type": "integer",
                        "description": "记忆条目 ID",
                    },
                    "reason": {
                        "type": "string",
                        "maxLength": 500,
                        "description": "可选的撤销原因",
                    },
                },
                "required": ["agentId", "entryId"],
            },
        }),
    ]
}

/// 逐行读取 stdin 并输出 JSON-RPC 响应，直到 stdin 关闭。
///
/// stdin/stdout 是阻塞句柄，整体放进 blocking 线程；每行解析与工具调用回到
/// 当前 tokio runtime 执行，避免为 `io-std` 改动依赖 feature。
pub async fn serve(client: ApiClient) -> Result<(), super::CliError> {
    let runtime = tokio::runtime::Handle::current();
    tokio::task::spawn_blocking(move || serve_blocking(client, runtime))
        .await
        .map_err(|error| super::CliError::runtime(format!("MCP 服务异常退出：{error}")))?
}

fn serve_blocking(
    client: ApiClient,
    runtime: tokio::runtime::Handle,
) -> Result<(), super::CliError> {
    use std::io::{BufRead, Write};

    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout();
    for line in stdin.lock().lines() {
        let line =
            line.map_err(|error| super::CliError::runtime(format!("读取 stdin 失败：{error}")))?;
        if line.trim().is_empty() {
            continue;
        }
        let Some(response) = runtime.block_on(handle_line(&line, &client)) else {
            continue;
        };
        let text = serde_json::to_string(&response)
            .map_err(|error| super::CliError::runtime(format!("生成响应失败：{error}")))?;
        stdout
            .write_all(text.as_bytes())
            .and_then(|()| stdout.write_all(b"\n"))
            .and_then(|()| stdout.flush())
            .map_err(|error| super::CliError::runtime(format!("写入 stdout 失败：{error}")))?;
    }
    Ok(())
}

/// 处理一行 JSON-RPC 消息；通知（无 id）返回 `None` 且不产生响应。
pub async fn handle_line(line: &str, client: &ApiClient) -> Option<Value> {
    let value: Value = match serde_json::from_str(line) {
        Ok(value) => value,
        Err(error) => {
            return Some(error_response(
                Value::Null,
                -32700,
                format!("JSON 解析失败：{error}"),
            ))
        }
    };
    let Some(object) = value.as_object() else {
        return Some(error_response(
            Value::Null,
            -32600,
            "请求必须是 JSON 对象",
        ));
    };
    let Some(id) = object.get("id").cloned() else {
        // 通知（如 notifications/initialized）：不发响应。
        return None;
    };
    let Some(method) = object.get("method").and_then(Value::as_str) else {
        return Some(error_response(id, -32600, "缺少 method"));
    };
    let params = object.get("params").cloned().unwrap_or(Value::Null);
    Some(dispatch(id, method, &params, client).await)
}

async fn dispatch(id: Value, method: &str, params: &Value, client: &ApiClient) -> Value {
    match method {
        "initialize" => {
            let version = params
                .get("protocolVersion")
                .and_then(Value::as_str)
                .unwrap_or(DEFAULT_PROTOCOL_VERSION);
            response(
                id,
                json!({
                    "protocolVersion": version,
                    "capabilities": { "tools": {} },
                    "serverInfo": {
                        "name": SERVER_NAME,
                        "version": env!("CARGO_PKG_VERSION"),
                    },
                }),
            )
        }
        "ping" => response(id, json!({})),
        "tools/list" => response(id, json!({ "tools": tools() })),
        "tools/call" => match call_tool(params, client).await {
            Ok(result) => response(id, result),
            Err(error) => error_response(id, error.code, error.message),
        },
        other => error_response(id, -32601, format!("未知方法：{other}")),
    }
}

/// 执行工具：参数/未知工具是协议错误；工具背后 HTTP 失败落在 `isError`。
async fn call_tool(params: &Value, client: &ApiClient) -> Result<Value, RpcError> {
    let name = params
        .get("name")
        .and_then(Value::as_str)
        .ok_or_else(|| RpcError::invalid_params("tools/call 缺少 name"))?;
    let arguments = params
        .get("arguments")
        .cloned()
        .unwrap_or_else(|| json!({}));
    let arguments = arguments
        .as_object()
        .ok_or_else(|| RpcError::invalid_params("arguments 必须是对象"))?;

    let outcome = match name {
        "moon_status" => {
            client.get_json("/api/health").await.map(|health| {
                json!({
                    "ok": health.get("ok").and_then(Value::as_bool).unwrap_or(false),
                    "version": env!("CARGO_PKG_VERSION"),
                    "baseUrl": client.base_url(),
                })
            })
        }
        "moon_list_rooms" => match optional_kind(arguments)? {
            Some(kind) => client.get_json(&format!("/api/rooms?kind={kind}")).await,
            None => client.get_json("/api/rooms").await,
        },
        "moon_list_agents" => client.get_json("/api/agents").await,
        "moon_list_tasks" => {
            let room_id = required_room_id(arguments)?;
            client
                .get_json(&format!("/api/rooms/{room_id}/tasks"))
                .await
        }
        "moon_list_sessions" => client.get_json("/api/sessions").await,
        "moon_send_message" => {
            let room_id = required_room_id(arguments)?;
            let content = required_content(arguments)?;
            let mut payload = json!({ "content": content });
            if let Some(key) = optional_idempotency_key(arguments)? {
                payload["idempotencyKey"] = json!(key);
            }
            client
                .post_json(&format!("/api/rooms/{room_id}/messages"), &payload)
                .await
                .map(|(status, body)| json!({ "status": status, "body": body }))
        }
        "moon_report" => {
            let run_id = super::require_run_id(optional_positive_int(arguments, "runId")?)
                .map_err(|error| RpcError::invalid_params(error.message().to_string()))?;
            let state = required_string(arguments, "state")?;
            let summary = optional_nonempty_string(arguments, "summary")?;
            super::submit_report(client, run_id, state, summary).await
        }
        "moon_ask" => {
            let run_id = super::require_run_id(optional_positive_int(arguments, "runId")?)
                .map_err(|error| RpcError::invalid_params(error.message().to_string()))?;
            let question = required_content(arguments)?;
            let options = optional_string_array(arguments, "options")?;
            let timeout_secs = optional_positive_int(arguments, "timeoutSecs")?;
            super::ask_question(
                client,
                run_id,
                question,
                &options,
                timeout_secs,
            )
            .await
        }
        "moon_list_memories" => {
            let agent_id = required_agent_id(arguments)?;
            let path = if optional_include_revoked(arguments)? {
                format!("/api/agents/{agent_id}/memories?includeRevoked=1")
            } else {
                format!("/api/agents/{agent_id}/memories")
            };
            client.get_json(&path).await
        }
        "moon_add_memory" => {
            let agent_id = required_agent_id(arguments)?;
            let content = required_content(arguments)?;
            let mut payload = json!({ "content": content, "source": "agent" });
            if let Some(run_id) = optional_positive_int(arguments, "runId")? {
                payload["runId"] = json!(run_id);
            }
            client
                .post_json(&format!("/api/agents/{agent_id}/memories"), &payload)
                .await
                .map(|(status, body)| json!({ "status": status, "body": body }))
        }
        "moon_revoke_memory" => {
            let agent_id = required_agent_id(arguments)?;
            let entry_id = required_positive_int(arguments, "entryId")?;
            let mut payload = json!({});
            if let Some(reason) = optional_nonempty_string(arguments, "reason")? {
                payload["reason"] = json!(reason);
            }
            client
                .post_json(
                    &format!("/api/agents/{agent_id}/memories/{entry_id}/revoke"),
                    &payload,
                )
                .await
                .map(|(status, body)| json!({ "status": status, "body": body }))
        }
        other => {
            return Err(RpcError::invalid_params(format!(
                "未知工具：{other}"
            )));
        }
    };

    match outcome {
        Ok(value) => {
            let text = to_pretty_json(&value)
                .map_err(|error| RpcError::internal(error.message().to_string()))?;
            Ok(json!({
                "content": [{ "type": "text", "text": text }],
                "isError": false,
            }))
        }
        Err(error) => Ok(json!({
            "content": [{ "type": "text", "text": error.message() }],
            "isError": true,
        })),
    }
}

fn optional_kind(arguments: &Map<String, Value>) -> Result<Option<&'static str>, RpcError> {
    match arguments.get("kind") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(kind)) if kind == "group" => Ok(Some("group")),
        Some(Value::String(kind)) if kind == "direct" => Ok(Some("direct")),
        Some(other) => Err(RpcError::invalid_params(format!(
            "kind 必须是 group 或 direct：{other}"
        ))),
    }
}

fn optional_idempotency_key(
    arguments: &Map<String, Value>,
) -> Result<Option<&str>, RpcError> {
    match arguments.get("idempotencyKey") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(key)) if !key.trim().is_empty() && key.chars().count() <= 128 => {
            Ok(Some(key))
        }
        Some(other) => Err(RpcError::invalid_params(format!(
            "idempotencyKey 必须是 1–128 字符的字符串：{other}"
        ))),
    }
}

fn required_agent_id(arguments: &Map<String, Value>) -> Result<i64, RpcError> {
    required_positive_int(arguments, "agentId")
}

fn required_positive_int(
    arguments: &Map<String, Value>,
    key: &str,
) -> Result<i64, RpcError> {
    let value = arguments
        .get(key)
        .ok_or_else(|| RpcError::invalid_params(format!("缺少 {key}")))?;
    let parsed = match value {
        Value::Number(number) => number.as_i64(),
        Value::String(raw) => raw.parse::<i64>().ok(),
        _ => None,
    };
    parsed
        .filter(|id| *id > 0)
        .ok_or_else(|| RpcError::invalid_params(format!("{key} 必须是正整数：{value}")))
}

fn optional_positive_int(
    arguments: &Map<String, Value>,
    key: &str,
) -> Result<Option<i64>, RpcError> {
    match arguments.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(_) => required_positive_int(arguments, key).map(Some),
    }
}

fn optional_include_revoked(arguments: &Map<String, Value>) -> Result<bool, RpcError> {
    match arguments.get("includeRevoked") {
        None | Some(Value::Null) => Ok(false),
        Some(Value::Bool(value)) => Ok(*value),
        Some(other) => Err(RpcError::invalid_params(format!(
            "includeRevoked 必须是布尔值：{other}"
        ))),
    }
}

fn optional_nonempty_string<'a>(
    arguments: &'a Map<String, Value>,
    key: &str,
) -> Result<Option<&'a str>, RpcError> {
    match arguments.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(value)) if !value.trim().is_empty() => Ok(Some(value)),
        Some(other) => Err(RpcError::invalid_params(format!(
            "{key} 必须是非空字符串：{other}"
        ))),
    }
}

fn required_room_id(arguments: &Map<String, Value>) -> Result<i64, RpcError> {
    let value = arguments
        .get("roomId")
        .ok_or_else(|| RpcError::invalid_params("缺少 roomId"))?;
    let parsed = match value {
        Value::Number(number) => number.as_i64(),
        Value::String(raw) => raw.parse::<i64>().ok(),
        _ => None,
    };
    parsed
        .filter(|id| *id > 0)
        .ok_or_else(|| RpcError::invalid_params(format!("roomId 必须是正整数：{value}")))
}

fn required_content(arguments: &Map<String, Value>) -> Result<&str, RpcError> {
    let content = arguments
        .get("content")
        .and_then(Value::as_str)
        .ok_or_else(|| RpcError::invalid_params("缺少 content"))?;
    if content.trim().is_empty() {
        return Err(RpcError::invalid_params("content 不能为空"));
    }
    Ok(content)
}

fn required_string<'a>(arguments: &'a Map<String, Value>, key: &str) -> Result<&'a str, RpcError> {
    arguments
        .get(key)
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| RpcError::invalid_params(format!("{key} 必须是非空字符串")))
}

fn optional_string_array(
    arguments: &Map<String, Value>,
    key: &str,
) -> Result<Vec<String>, RpcError> {
    let Some(value) = arguments.get(key) else {
        return Ok(Vec::new());
    };
    if value.is_null() {
        return Ok(Vec::new());
    }
    let items = value
        .as_array()
        .ok_or_else(|| RpcError::invalid_params(format!("{key} 必须是字符串数组")))?;
    let mut result = Vec::with_capacity(items.len());
    for item in items {
        let text = item
            .as_str()
            .filter(|text| !text.trim().is_empty())
            .ok_or_else(|| RpcError::invalid_params(format!("{key} 必须是非空字符串数组")))?;
        result.push(text.to_string());
    }
    Ok(result)
}

fn response(id: Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

fn error_response(id: Value, code: i64, message: impl Into<String>) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": { "code": code, "message": message.into() },
    })
}
