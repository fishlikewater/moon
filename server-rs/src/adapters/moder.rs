//! Moder Core MBP/1 stdio harness adapter (Windows x64 / Linux x64 / macOS arm64).

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{json, Map, Value};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::ChildStdin;
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;
use tokio::time::Instant;
use tokio_stream::wrappers::ReceiverStream;

use super::locate::{LocateSource, LocatedProgram};
use super::types::{EventStream, HarnessAdapter};
use super::{resolve_moon_provider, Cleanup};
use crate::domain::agent::{HarnessKind, ModelConfig};
use crate::domain::interaction::{
    default_expires_at, InteractionBroker, InteractionDecision, InteractionKind, InteractionOption,
    InteractionRequest,
};
use crate::domain::provider::{ApiProvider, ProviderProtocol};
use crate::domain::room::RoomPermissionMode;
use crate::domain::run_event::{RunEvent, RunInput};
use crate::error::{AppError, AppResult};
use crate::store::ApiProviderStore;

const MAX_FRAME_BYTES: usize = 8 * 1024 * 1024;
const CANCEL_POLL_INTERVAL: Duration = Duration::from_millis(25);
const INTERRUPT_GRACE: Duration = Duration::from_secs(2);
const STDERR_TAIL_BYTES: usize = 4096;
const TURN_FAILED_MARKER: &str = "turn task failed";

static SESSION_COUNTER: AtomicU64 = AtomicU64::new(0);
static REQUEST_COUNTER: AtomicU64 = AtomicU64::new(0);

pub struct ModerAdapter {
    providers: Option<ApiProviderStore>,
}

impl ModerAdapter {
    pub fn new(providers: Option<ApiProviderStore>) -> Self {
        Self { providers }
    }
}

impl HarnessAdapter for ModerAdapter {
    fn kind(&self) -> HarnessKind {
        HarnessKind::Moder
    }

    fn run(&self, input: RunInput) -> EventStream {
        self.run_with_interactions(input, None, None)
    }

    fn run_with_interactions(
        &self,
        input: RunInput,
        interactions: Option<Arc<dyn InteractionBroker>>,
        cancel: Option<Arc<AtomicBool>>,
    ) -> EventStream {
        let provider_store = self.providers.clone();
        let (sender, receiver) = mpsc::channel(64);
        tokio::spawn(async move {
            if let Err(error) =
                run_moder(input, provider_store, interactions, cancel, sender.clone()).await
            {
                let _ = sender.send(Err(error)).await;
            }
        });
        Box::pin(ReceiverStream::new(receiver))
    }
}

async fn run_moder(
    input: RunInput,
    provider_store: Option<ApiProviderStore>,
    interactions: Option<Arc<dyn InteractionBroker>>,
    cancel: Option<Arc<AtomicBool>>,
    sender: mpsc::Sender<AppResult<RunEvent>>,
) -> AppResult<()> {
    if moder_platform_layout(std::env::consts::OS, std::env::consts::ARCH).is_none() {
        return Err(AppError::harness_unsupported(format!(
            "Moder Core 当前发布物支持 Windows x64、Linux x64 与 macOS arm64；当前平台 {} {} 暂无可用运行时",
            std::env::consts::OS,
            std::env::consts::ARCH
        )));
    }

    let run_deadline = input.timeout.map(|timeout| Instant::now() + timeout);
    let provider_store = provider_store.ok_or_else(|| {
        AppError::harness_run_failed("Moder 需要 Moon 模型供应商；请先配置并启用一个供应商模型")
    })?;
    let (provider, model_id) = select_provider(&provider_store, input.config.as_ref()).await?;
    let binary = locate_moder_program(None);
    if !Path::new(&binary.program).is_file() {
        return Err(AppError::harness_run_failed(format!(
            "未找到 Moder Core 可执行文件：{}；已尝试：{}",
            binary.program,
            binary.searched.join(", ")
        )));
    }

    let workspace_root = canonical_directory(&input.workspace_dir, "工作区")?;
    let additional_dirs = input
        .additional_directories
        .iter()
        .map(|directory| canonical_directory(directory, "附加工作区"))
        .collect::<AppResult<Vec<_>>>()?;
    let (session_root, _session_cleanup) = session_root(&input)?;
    let permission_mode = input.permission_mode;

    let mut child_command = crate::process::command(&binary.program);
    child_command
        .args(["serve", "--stdio"])
        .current_dir(&workspace_root)
        .env("MODER_SESSION_ROOT", &session_root)
        .kill_on_drop(true)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (key, value) in super::moon_env_pairs(&input) {
        child_command.env(key, value);
    }
    let mut child = child_command.spawn().map_err(|error| {
        AppError::harness_run_failed(format!(
            "无法启动 Moder Core（{}）：{}",
            binary.program, error
        ))
    })?;
    let stdin = child
        .stdin
        .take()
        .ok_or_else(|| AppError::harness_run_failed("Moder Core stdin 初始化失败"))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| AppError::harness_run_failed("Moder Core stdout 初始化失败"))?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| AppError::harness_run_failed("Moder Core stderr 初始化失败"))?;
    let mut stderr_monitor = spawn_stderr_monitor(stderr);
    let context = RunContext {
        interactions,
        cancel,
        permission_mode,
        deadline: run_deadline,
        sender,
        api_key: provider.api_key.clone(),
        turn_failed: stderr_monitor.subscribe(),
    };
    let result = run_protocol(
        input,
        provider,
        model_id,
        workspace_root,
        additional_dirs,
        BufReader::new(stdout),
        stdin,
        &context,
    )
    .await;

    crate::process::terminate_tree(&mut child).await;
    let _ = child.wait().await;
    let stderr_tail = stderr_monitor.finish().await;
    result.map_err(|error| {
        let stderr_tail = sanitize_sensitive(&stderr_tail, &context.api_key);
        if stderr_tail.trim().is_empty() {
            AppError::harness_run_failed(sanitize_sensitive(&error.message, &context.api_key))
        } else {
            AppError::harness_run_failed(format!(
                "{}；Moder Core 诊断：{}",
                sanitize_sensitive(&error.message, &context.api_key),
                stderr_tail.trim()
            ))
        }
    })
}

struct RunContext {
    interactions: Option<Arc<dyn InteractionBroker>>,
    cancel: Option<Arc<AtomicBool>>,
    permission_mode: Option<RoomPermissionMode>,
    deadline: Option<Instant>,
    sender: mpsc::Sender<AppResult<RunEvent>>,
    api_key: String,
    turn_failed: watch::Receiver<bool>,
}

async fn run_protocol(
    input: RunInput,
    provider: ApiProvider,
    model_id: String,
    workspace_root: String,
    additional_dirs: Vec<String>,
    mut reader: impl AsyncBufRead + Unpin,
    mut writer: ChildStdin,
    context: &RunContext,
) -> AppResult<()> {
    let initialize = rpc_request(
        &mut reader,
        &mut writer,
        context,
        "initialize",
        json!({
            "protocolVersion": "mbp/1",
            "clientInfo": {"name": "moon", "version": env!("CARGO_PKG_VERSION")},
            "capabilities": {
                "pluginTools": false,
                "hostInteractions": context.interactions.is_some()
            }
        }),
    )
    .await?;
    if initialize["protocolVersion"] != "mbp/1" {
        return Err(AppError::harness_run_failed(
            "Moder Core 返回不兼容的 MBP 协议版本",
        ));
    }

    rpc_request(
        &mut reader,
        &mut writer,
        context,
        "config/providers/set",
        provider_payload(&provider),
    )
    .await?;
    rpc_request(
        &mut reader,
        &mut writer,
        context,
        "workspace/configure",
        json!({
            "workspaceId": "moon-workspace",
            "root": workspace_root,
            "additionalDirs": additional_dirs,
            "permissionMode": permission_mode(context.permission_mode)
        }),
    )
    .await?;

    let requested_session_id = input
        .session
        .as_ref()
        .and_then(|session| session.harness_session_id.as_deref())
        .filter(|session_id| is_safe_core_session_id(session_id))
        .map(str::to_string)
        .unwrap_or_else(new_session_id);
    let session_id = match rpc_request(
        &mut reader,
        &mut writer,
        context,
        "session/load",
        json!({"sessionId": requested_session_id}),
    )
    .await
    {
        Ok(_) => {
            rpc_request(
                &mut reader,
                &mut writer,
                context,
                "session/setMode",
                json!({
                    "sessionId": requested_session_id,
                    "mode": permission_mode(context.permission_mode)
                }),
            )
            .await?;
            requested_session_id
        }
        Err(_) => {
            let created = rpc_request(
                &mut reader,
                &mut writer,
                context,
                "session/create",
                json!({
                    "sessionId": requested_session_id,
                    "workspaceId": "moon-workspace",
                    "mode": permission_mode(context.permission_mode),
                    "kind": "root",
                    "title": "Moon session",
                    "titleGenerationEnabled": false
                }),
            )
            .await?;
            created_session_id(&created).ok_or_else(|| {
                AppError::harness_run_failed("Moder Core 创建会话时未返回有效 sessionId")
            })?
        }
    };
    emit(context, RunEvent::Session(session_id.clone())).await?;

    let system_context = turn_system_context(input.system_prompt.as_deref());
    let turn = rpc_request(
        &mut reader,
        &mut writer,
        context,
        "turn/start",
        json!({
            "sessionId": session_id,
            "input": {"text": input.prompt, "attachments": []},
            "model": {"providerId": format!("moon-{}", provider.id), "modelId": model_id},
            "mode": permission_mode(context.permission_mode),
            "systemContext": system_context
        }),
    )
    .await?;
    let session_id = turn["sessionId"].as_str().unwrap_or_default().to_string();
    let turn_id = turn["turnId"]
        .as_str()
        .filter(|value| !value.is_empty())
        .ok_or_else(|| AppError::harness_run_failed("Moder Core 未返回 turnId"))?
        .to_string();
    consume_turn(&mut reader, &mut writer, context, &session_id, &turn_id).await
}

async fn rpc_request(
    reader: &mut (impl AsyncBufRead + Unpin),
    writer: &mut ChildStdin,
    context: &RunContext,
    method: &str,
    params: Value,
) -> AppResult<Value> {
    let id = format!("moon-{}", REQUEST_COUNTER.fetch_add(1, Ordering::Relaxed));
    write_frame(
        writer,
        &json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}),
    )
    .await?;
    loop {
        let message = controlled_read(reader, context).await?;
        if message.get("id") == Some(&Value::String(id.clone())) {
            if let Some(error) = message.get("error") {
                let code = error
                    .get("code")
                    .and_then(Value::as_i64)
                    .unwrap_or_default();
                let detail = error
                    .get("message")
                    .and_then(Value::as_str)
                    .map(|message| sanitize_sensitive(message, &context.api_key))
                    .unwrap_or_else(|| "请求被拒绝".to_string());
                return Err(AppError::harness_run_failed(format!(
                    "Moder Core 请求 {method} 失败（{code}）：{detail}"
                )));
            }
            return message.get("result").cloned().ok_or_else(|| {
                AppError::harness_run_failed(format!("Moder Core 请求 {method} 缺少 result"))
            });
        }
        if message.get("method").and_then(Value::as_str).is_some() {
            handle_incoming_message(&message, writer, context).await?;
        }
    }
}

async fn consume_turn(
    reader: &mut (impl AsyncBufRead + Unpin),
    writer: &mut ChildStdin,
    context: &RunContext,
    session_id: &str,
    turn_id: &str,
) -> AppResult<()> {
    let mut final_text: Option<String> = None;
    let mut interrupt_sent_at = None;
    let mut timed_out = false;
    let mut turn_failed = context.turn_failed.clone();
    loop {
        tokio::select! {
            biased;
            message = read_frame(reader) => {
                let message = message?;
                if message.get("method").and_then(Value::as_str) == Some("turn/completed") {
                    let params = message.get("params").unwrap_or(&Value::Null);
                    if params.get("turnId").and_then(Value::as_str) != Some(turn_id) {
                        continue;
                    }
                    let reason = params.get("stopReason").and_then(Value::as_str).unwrap_or("error");
                    return match reason {
                        "end_turn" => {
                            if let Some(text) = final_text {
                                if !text.is_empty() {
                                    emit(context, RunEvent::Final(text)).await?;
                                }
                            }
                            Ok(())
                        }
                        "cancelled" => Ok(()),
                        "max_steps" => Err(AppError::harness_run_failed("Moder Core 已达到最大执行步数")),
                        _ => {
                            let detail = params.get("error").and_then(|error| error.get("message")).and_then(Value::as_str).unwrap_or("Moder Core 运行失败");
                            Err(AppError::harness_run_failed(sanitize_sensitive(detail, &context.api_key)))
                        }
                    };
                }
                if message.get("method").and_then(Value::as_str) == Some("message/completed") {
                    final_text = completed_assistant_text(message.get("params").unwrap_or(&Value::Null)).or(final_text);
                    continue;
                }
                handle_incoming_message(&message, writer, context).await?;
                if let Some(method) = message.get("method").and_then(Value::as_str) {
                    if let Some(event) = map_notification(method, message.get("params").unwrap_or(&Value::Null)) {
                        emit(context, event).await?;
                    }
                }
            }
            _ = wait_for_turn_failure(&mut turn_failed) => {
                return Err(AppError::harness_run_failed(
                    "Moder Core 回合异常中止且未返回完成事件",
                ));
            }
            _ = wait_for_cancel(context.cancel.clone()), if context.cancel.is_some() && interrupt_sent_at.is_none() => {
                write_interrupt(writer, session_id, turn_id).await?;
                interrupt_sent_at = Some(Instant::now() + INTERRUPT_GRACE);
            }
            _ = wait_for_deadline(context.deadline), if context.deadline.is_some() && interrupt_sent_at.is_none() => {
                timed_out = true;
                write_interrupt(writer, session_id, turn_id).await?;
                interrupt_sent_at = Some(Instant::now() + INTERRUPT_GRACE);
            }
            _ = tokio::time::sleep_until(interrupt_sent_at.unwrap_or_else(|| Instant::now() + Duration::from_secs(365 * 24 * 60 * 60))), if interrupt_sent_at.is_some() => {
                return if timed_out {
                    Err(AppError::harness_run_failed("Moder Core 运行超时，已终止子进程"))
                } else {
                    Ok(())
                };
            }
        }
    }
}

async fn handle_incoming_message(
    message: &Value,
    writer: &mut ChildStdin,
    context: &RunContext,
) -> AppResult<()> {
    let Some(method) = message.get("method").and_then(Value::as_str) else {
        return Ok(());
    };
    let Some(id) = message.get("id").cloned() else {
        return Ok(());
    };
    let params = message.get("params").unwrap_or(&Value::Null);
    let response = match method {
        "host/tool/list" => json!({"jsonrpc":"2.0","id":id,"result":{"tools":[]}}),
        "host/tool/invoke" => json!({
            "jsonrpc":"2.0","id":id,
            "error":{"code":-32601,"message":"Moon plugin tools are disabled"}
        }),
        "host/interaction/request" => {
            let permission_request =
                matches!(params.get("kind").and_then(Value::as_str), None | Some("permission"));
            if permission_request {
                let decision = handle_permission_request(params, context).await?;
                json!({
                    "jsonrpc":"2.0",
                    "id":id,
                    "result":{"decision":core_permission_result(&decision)}
                })
            } else {
                json!({
                    "jsonrpc":"2.0",
                    "id":id,
                    "result":{"decision":"cancelled"}
                })
            }
        }
        _ => json!({
            "jsonrpc":"2.0","id":id,
            "error":{"code":-32601,"message":"Unsupported Moder Core host method"}
        }),
    };
    write_frame(writer, &response).await
}

async fn handle_permission_request(
    params: &Value,
    context: &RunContext,
) -> AppResult<InteractionDecision> {
    match effective_permission_mode(context) {
        Some(RoomPermissionMode::Full) => {
            return Ok(InteractionDecision::selected("allow_always"));
        }
        Some(RoomPermissionMode::Plan) | None => {
            return Ok(InteractionDecision::Declined);
        }
        Some(RoomPermissionMode::Auto) => {}
    }
    let Some(broker) = context.interactions.as_ref() else {
        return Ok(InteractionDecision::Declined);
    };
    let payload = params.get("payload").unwrap_or(&Value::Null);
    let tool = payload
        .get("tool")
        .and_then(Value::as_str)
        .unwrap_or("工具");
    let reason = payload
        .get("reason")
        .and_then(Value::as_str)
        .unwrap_or("该操作需要人工确认");
    let input = payload.get("input").cloned().unwrap_or(Value::Null);
    let input_text = serde_json::to_string(&input).unwrap_or_default();
    let request_id = payload
        .get("callId")
        .and_then(Value::as_str)
        .or_else(|| params.get("turnId").and_then(Value::as_str))
        .map(str::to_string)
        .unwrap_or_else(new_session_id);
    let request = InteractionRequest {
        id: request_id,
        kind: InteractionKind::Permission,
        title: format!("{tool} 请求授权"),
        detail: Some(format!(
            "原因：{}\n输入：{}",
            sanitize_sensitive(reason, &context.api_key),
            truncate_text(&sanitize_sensitive(&input_text, &context.api_key), 2000)
        )),
        options: vec![
            InteractionOption {
                id: "allow_once".to_string(),
                label: "允许一次".to_string(),
                description: None,
                kind: "allow_once".to_string(),
            },
            InteractionOption {
                id: "allow_always".to_string(),
                label: "始终允许".to_string(),
                description: None,
                kind: "allow_always".to_string(),
            },
            InteractionOption {
                id: "deny".to_string(),
                label: "拒绝".to_string(),
                description: None,
                kind: "deny".to_string(),
            },
        ],
        expires_at: default_expires_at(),
    };
    emit(
        context,
        RunEvent::InteractionRequested {
            request: request.clone(),
        },
    )
    .await?;

    let decision = {
        tokio::select! {
            result = broker.request(request.clone()) => result.unwrap_or(InteractionDecision::Declined),
            _ = wait_for_cancel(context.cancel.clone()), if context.cancel.is_some() => InteractionDecision::Cancelled,
            _ = wait_for_deadline(context.deadline), if context.deadline.is_some() => InteractionDecision::Cancelled,
        }
    };
    emit(
        context,
        RunEvent::InteractionResolved {
            interaction_id: request.id,
            decision: decision.clone(),
        },
    )
    .await?;
    Ok(decision)
}

fn effective_permission_mode(context: &RunContext) -> Option<RoomPermissionMode> {
    context
        .interactions
        .as_ref()
        .and_then(|broker| broker.current_permission_mode())
        .or(context.permission_mode)
}

fn map_notification(method: &str, params: &Value) -> Option<RunEvent> {
    match method {
        "message/delta" => {
            let delta = params.get("delta").and_then(Value::as_str)?;
            if delta.is_empty() {
                return None;
            }
            match params.get("channel").and_then(Value::as_str) {
                Some("text") => Some(RunEvent::TextDelta(delta.to_string())),
                Some("reasoning") => Some(RunEvent::Reasoning(delta.to_string())),
                _ => None,
            }
        }
        "tool/started" => Some(RunEvent::ToolStart {
            tool_call_id: params.get("callId")?.as_str()?.to_string(),
            name: params.get("tool")?.as_str()?.to_string(),
            input: params.get("input").cloned().unwrap_or(Value::Null),
        }),
        "tool/completed" => {
            let ok = params.get("ok").and_then(Value::as_bool).unwrap_or(false);
            let output = params
                .get("output")
                .map(value_text)
                .or_else(|| {
                    params
                        .get("error")
                        .and_then(|error| error.get("message"))
                        .map(value_text)
                })
                .unwrap_or_default();
            Some(RunEvent::ToolEnd {
                tool_call_id: params
                    .get("callId")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                name: params
                    .get("tool")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                ok,
                detail: output,
            })
        }
        "usage/updated" => {
            let usage = params.get("turnUsage").unwrap_or(&Value::Null);
            let input_tokens = usage
                .get("inputTokens")
                .and_then(Value::as_i64)
                .unwrap_or(0);
            let output_tokens = usage
                .get("outputTokens")
                .and_then(Value::as_i64)
                .unwrap_or(0);
            Some(RunEvent::Usage {
                token_count: Some(input_tokens.saturating_add(output_tokens)),
                context_size: None,
                tool_call_count: None,
                duration_ms: None,
            })
        }
        _ => None,
    }
}

fn completed_assistant_text(params: &Value) -> Option<String> {
    let message = params.get("message")?;
    if message.get("role").and_then(Value::as_str) != Some("assistant") {
        return None;
    }
    let parts = message.get("parts")?.as_array()?;
    if parts
        .iter()
        .any(|part| part.get("type").and_then(Value::as_str) == Some("tool_call"))
    {
        return None;
    }
    let text = parts
        .iter()
        .filter(|part| part.get("type").and_then(Value::as_str) == Some("text"))
        .filter_map(|part| part.get("text").and_then(Value::as_str))
        .collect::<String>();
    Some(text)
}

fn provider_payload(provider: &ApiProvider) -> Value {
    let models = provider
        .models
        .iter()
        .map(|model| {
            let mut value = Map::new();
            value.insert("id".to_string(), Value::String(model.id.clone()));
            if let Some(context_window) = model.context_window.filter(|value| *value > 0) {
                value.insert("contextWindow".to_string(), Value::from(context_window));
            }
            Value::Object(value)
        })
        .collect::<Vec<_>>();
    let kind = match provider.protocol {
        ProviderProtocol::Anthropic => "anthropic",
        ProviderProtocol::Openai => "openai-compatible",
    };
    json!({
        "providers": [{
            "id": format!("moon-{}", provider.id),
            "kind": kind,
            "baseUrl": provider.base_url,
            "apiKey": provider.api_key,
            "models": models,
            "headers": {}
        }]
    })
}

async fn select_provider(
    providers: &ApiProviderStore,
    config: Option<&ModelConfig>,
) -> AppResult<(ApiProvider, String)> {
    let selection = super::zcode_config::read_zcode_model_selection(config);
    let all = providers.list().await?;
    let (provider, model_id) = if let Some(selection) = selection.as_ref() {
        let provider = resolve_moon_provider(Some(providers), Some(selection))
            .await?
            .ok_or_else(|| {
                AppError::harness_run_failed(
                    "Moder 仅接受 Moon 模型供应商；请编辑智能体重新选择模型",
                )
            })?;
        (provider, selection.model_id.clone())
    } else {
        let provider = all
            .into_iter()
            .find(|provider| provider.enabled && !provider.models.is_empty())
            .ok_or_else(|| {
                AppError::harness_run_failed("Moder 需要一个已启用且包含模型的 Moon 供应商")
            })?;
        let model_id = provider.models[0].id.clone();
        (provider, model_id)
    };
    if !provider.models.iter().any(|model| model.id == model_id) {
        return Err(AppError::harness_run_failed(format!(
            "Moder 模型「{model_id}」不在供应商「{}」的模型目录中；请重新选择模型",
            provider.name
        )));
    }
    Ok((provider, model_id))
}

fn permission_mode(mode: Option<RoomPermissionMode>) -> &'static str {
    match mode {
        Some(RoomPermissionMode::Plan) => "plan",
        Some(RoomPermissionMode::Auto) => "guarded",
        Some(RoomPermissionMode::Full) => "yolo",
        None => "plan",
    }
}

fn core_permission_result(decision: &InteractionDecision) -> &'static str {
    match decision {
        InteractionDecision::Selected { option_id } if option_id == "allow_once" => "allow",
        InteractionDecision::Selected { option_id } if option_id == "allow_always" => {
            "allow_always"
        }
        InteractionDecision::Selected { option_id } if option_id == "deny" => "deny",
        InteractionDecision::Selected { .. } | InteractionDecision::Declined => "deny",
        InteractionDecision::Cancelled | InteractionDecision::Answered { .. } => "cancelled",
    }
}

fn is_safe_core_session_id(session_id: &str) -> bool {
    !session_id.is_empty()
        && session_id.chars().count() <= 128
        && session_id != "."
        && session_id != ".."
        && !session_id.contains('/')
        && !session_id.contains('\\')
        && !session_id.contains("..")
}

fn created_session_id(response: &Value) -> Option<String> {
    response
        .get("session")
        .and_then(|session| session.get("sessionId"))
        .and_then(Value::as_str)
        .filter(|session_id| is_safe_core_session_id(session_id))
        .map(str::to_string)
}

fn new_session_id() -> String {
    let sequence = SESSION_COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    format!("moon-{}-{nanos}-{sequence}", std::process::id())
}

struct ModerPlatformLayout {
    resource_dir: &'static str,
    file_name: &'static str,
}

fn moder_platform_layout(os: &str, arch: &str) -> Option<ModerPlatformLayout> {
    match (os, arch) {
        ("windows", "x86_64") => Some(ModerPlatformLayout {
            resource_dir: "windows-x64",
            file_name: "moder-core.exe",
        }),
        ("linux", "x86_64") => Some(ModerPlatformLayout {
            resource_dir: "linux-x64",
            file_name: "moder-core",
        }),
        ("macos", "aarch64") => Some(ModerPlatformLayout {
            resource_dir: "darwin-arm64",
            file_name: "moder-core",
        }),
        _ => None,
    }
}

fn turn_system_context(system_prompt: Option<&str>) -> Value {
    let mut system_context = Map::new();
    // Moder Core 每回合重新渲染系统提示词，host 文本不进入会话历史；
    // 因此即使 Moon 已记录投递哈希，也必须每回合发送当前人设。
    system_context.insert(
        "instructions".to_string(),
        Value::String(system_prompt.unwrap_or_default().to_string()),
    );
    system_context.insert("memory".to_string(), Value::String(String::new()));
    system_context.insert("skillsCatalog".to_string(), Value::Array(Vec::new()));
    Value::Object(system_context)
}

pub(crate) fn locate_moder_program(explicit: Option<&str>) -> LocatedProgram {
    let Some(layout) = moder_platform_layout(std::env::consts::OS, std::env::consts::ARCH) else {
        let _ = explicit;
        return LocatedProgram {
            program: format!(
                "Moder Core（当前平台 {} {} 暂无发布物）",
                std::env::consts::OS,
                std::env::consts::ARCH
            ),
            source: LocateSource::Fallback,
            searched: vec!["platform:windows-x64|linux-x64|darwin-arm64".to_string()],
        };
    };
    let resource_dir = std::env::var_os("MOON_RESOURCE_DIR").map(PathBuf::from);
    let env_override = std::env::var("MOON_MODER_BIN").ok();
    let dev_binary = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("resources")
        .join(layout.resource_dir)
        .join(layout.file_name);
    resolve_moder_program(
        explicit.or(env_override.as_deref()),
        resource_dir.as_deref(),
        Some(&dev_binary),
        layout.file_name,
    )
}

fn resolve_moder_program(
    explicit: Option<&str>,
    resource_dir: Option<&Path>,
    dev_binary: Option<&Path>,
    binary_file_name: &str,
) -> LocatedProgram {
    let mut searched = Vec::new();
    if let Some(path) = explicit.map(str::trim).filter(|path| !path.is_empty()) {
        return LocatedProgram {
            program: path.to_string(),
            source: LocateSource::Configured,
            searched,
        };
    }
    searched.push("configured:MOON_MODER_BIN".to_string());
    if let Some(resource_dir) = resource_dir {
        let packaged = resource_dir.join("moder").join(binary_file_name);
        searched.push(format!("resource:{}", packaged.display()));
        if packaged.is_file() {
            return LocatedProgram {
                program: packaged.to_string_lossy().into_owned(),
                source: LocateSource::VendorDefault,
                searched,
            };
        }
    }
    if let Some(dev_binary) = dev_binary {
        searched.push(format!("dev_resource:{}", dev_binary.display()));
        if dev_binary.is_file() {
            return LocatedProgram {
                program: dev_binary.to_string_lossy().into_owned(),
                source: LocateSource::VendorDefault,
                searched,
            };
        }
    }
    LocatedProgram {
        program: binary_file_name.to_string(),
        source: LocateSource::Fallback,
        searched,
    }
}

fn canonical_directory(path: &str, label: &str) -> AppResult<String> {
    std::fs::canonicalize(path)
        .map(|path| normalize_windows_verbatim(&path.to_string_lossy()))
        .map_err(|_| AppError::harness_run_failed(format!("Moder {label}目录不可访问：{path}")))
}

/// Windows `canonicalize` 会返回 `\\?\` verbatim 路径；Moder Core 的 shell
/// 工具用它作为子进程工作目录时会启动失败，因此传给 Core 前还原为普通路径。
fn normalize_windows_verbatim(path: &str) -> String {
    if let Some(rest) = path.strip_prefix(r"\\?\UNC\") {
        return format!(r"\\{rest}");
    }
    if let Some(rest) = path.strip_prefix(r"\\?\") {
        return rest.to_string();
    }
    path.to_string()
}

fn session_root(input: &RunInput) -> AppResult<(PathBuf, Option<Cleanup>)> {
    if let Some(session) = &input.session {
        let root =
            PathBuf::from(normalize_windows_verbatim(&session.storage_dir)).join("moder-core");
        std::fs::create_dir_all(&root).map_err(|_| {
            AppError::harness_run_failed("无法创建 Moon 隔离的 Moder session 存储目录")
        })?;
        return Ok((root, None));
    }
    let root = super::unique_temp_dir("moon-moder-")
        .map_err(|_| AppError::harness_run_failed("无法创建 Moder 临时 session 目录"))?;
    Ok((root.clone(), Some(Cleanup::directory(root))))
}

async fn write_interrupt(
    writer: &mut ChildStdin,
    session_id: &str,
    turn_id: &str,
) -> AppResult<()> {
    let id = format!(
        "moon-interrupt-{}",
        REQUEST_COUNTER.fetch_add(1, Ordering::Relaxed)
    );
    write_frame(
        writer,
        &json!({
            "jsonrpc":"2.0",
            "id":id,
            "method":"turn/interrupt",
            "params":{"sessionId":session_id,"turnId":turn_id}
        }),
    )
    .await
}

async fn controlled_read(
    reader: &mut (impl AsyncBufRead + Unpin),
    context: &RunContext,
) -> AppResult<Value> {
    tokio::select! {
        biased;
        frame = read_frame(reader) => frame,
        _ = wait_for_cancel(context.cancel.clone()), if context.cancel.is_some() => {
            Err(AppError::harness_run_failed("运行已停止"))
        }
        _ = wait_for_deadline(context.deadline), if context.deadline.is_some() => {
            Err(AppError::harness_run_failed("Moder Core 运行超时"))
        }
    }
}

async fn wait_for_cancel(cancel: Option<Arc<AtomicBool>>) {
    let Some(cancel) = cancel else {
        std::future::pending::<()>().await;
        return;
    };
    loop {
        if cancel.load(Ordering::Relaxed) {
            return;
        }
        tokio::time::sleep(CANCEL_POLL_INTERVAL).await;
    }
}

async fn wait_for_deadline(deadline: Option<Instant>) {
    match deadline {
        Some(deadline) => tokio::time::sleep_until(deadline).await,
        None => std::future::pending::<()>().await,
    }
}

async fn read_frame(reader: &mut (impl AsyncBufRead + Unpin)) -> AppResult<Value> {
    let mut bytes = Vec::new();
    let read = reader
        .read_until(b'\n', &mut bytes)
        .await
        .map_err(|_| AppError::harness_run_failed("读取 Moder Core 协议帧失败"))?;
    if read == 0 {
        return Err(AppError::harness_run_failed("Moder Core 已提前关闭 stdout"));
    }
    if bytes.len() > MAX_FRAME_BYTES {
        return Err(AppError::harness_run_failed(
            "Moder Core 协议帧超过 8 MiB 限制",
        ));
    }
    serde_json::from_slice(&bytes)
        .map_err(|_| AppError::harness_run_failed("Moder Core 返回无效 JSON 协议帧"))
}

async fn write_frame(writer: &mut ChildStdin, value: &Value) -> AppResult<()> {
    let mut bytes = serde_json::to_vec(value)
        .map_err(|_| AppError::harness_run_failed("无法序列化 Moder Core 协议帧"))?;
    if bytes.len() > MAX_FRAME_BYTES {
        return Err(AppError::harness_run_failed("Moon 协议帧超过 8 MiB 限制"));
    }
    bytes.push(b'\n');
    writer
        .write_all(&bytes)
        .await
        .map_err(|_| AppError::harness_run_failed("写入 Moder Core stdin 失败"))?;
    writer
        .flush()
        .await
        .map_err(|_| AppError::harness_run_failed("刷新 Moder Core stdin 失败"))
}

async fn emit(context: &RunContext, event: RunEvent) -> AppResult<()> {
    context
        .sender
        .send(Ok(event))
        .await
        .map_err(|_| AppError::harness_run_failed("Moder 运行事件接收方已关闭"))
}

struct StderrMonitor {
    tail: Arc<Mutex<Vec<u8>>>,
    turn_failed: watch::Receiver<bool>,
    task: Option<JoinHandle<()>>,
}

impl StderrMonitor {
    fn subscribe(&self) -> watch::Receiver<bool> {
        self.turn_failed.clone()
    }

    fn tail(&self) -> String {
        self.tail
            .lock()
            .map(|tail| String::from_utf8_lossy(&tail).into_owned())
            .unwrap_or_default()
    }

    async fn finish(&mut self) -> String {
        if let Some(task) = self.task.take() {
            let _ = tokio::time::timeout(Duration::from_secs(1), task).await;
        }
        self.tail()
    }
}

fn spawn_stderr_monitor(mut stderr: impl AsyncRead + Unpin + Send + 'static) -> StderrMonitor {
    let tail = Arc::new(Mutex::new(Vec::<u8>::new()));
    let (failed_tx, failed_rx) = watch::channel(false);
    let monitor_tail = Arc::clone(&tail);
    let task = tokio::spawn(async move {
        let mut chunk = [0_u8; 1024];
        loop {
            let read = match stderr.read(&mut chunk).await {
                Ok(0) | Err(_) => break,
                Ok(read) => read,
            };
            let failed = {
                let mut tail = monitor_tail
                    .lock()
                    .unwrap_or_else(|error| error.into_inner());
                tail.extend_from_slice(&chunk[..read]);
                if tail.len() > STDERR_TAIL_BYTES {
                    let overflow = tail.len() - STDERR_TAIL_BYTES;
                    tail.drain(..overflow);
                }
                String::from_utf8_lossy(&tail).contains(TURN_FAILED_MARKER)
            };
            if failed {
                failed_tx.send_replace(true);
            }
        }
    });
    StderrMonitor {
        tail,
        turn_failed: failed_rx,
        task: Some(task),
    }
}

async fn wait_for_turn_failure(turn_failed: &mut watch::Receiver<bool>) {
    loop {
        if *turn_failed.borrow() {
            return;
        }
        if turn_failed.changed().await.is_err() {
            std::future::pending::<()>().await;
        }
    }
}

fn sanitize_sensitive(value: &str, secret: &str) -> String {
    if secret.is_empty() {
        value.to_string()
    } else {
        value.replace(secret, "[redacted]")
    }
}

fn truncate_text(value: &str, limit: usize) -> String {
    let chars = value.chars().collect::<Vec<_>>();
    if chars.len() <= limit {
        return value.to_string();
    }
    let mut output = chars[..limit].iter().collect::<String>();
    output.push('…');
    output
}

fn value_text(value: &Value) -> String {
    value
        .as_str()
        .map(str::to_string)
        .unwrap_or_else(|| value.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::domain::interaction::InteractionDecision;
    use crate::domain::provider::{ProviderModel, ProviderProtocol};
    use crate::domain::run_event::RunEvent;

    fn provider() -> ApiProvider {
        ApiProvider {
            id: 7,
            name: "测试供应商".to_string(),
            protocol: ProviderProtocol::Anthropic,
            base_url: "https://provider.example/v1".to_string(),
            api_key: "secret-api-key".to_string(),
            enabled: true,
            models: vec![ProviderModel {
                id: "model-1".to_string(),
                name: "Model 1".to_string(),
                context_window: Some(90_000),
                reasoning_levels: Vec::new(),
                input_types: vec!["text".to_string()],
            }],
            agent_count: 0,
            created_at: 1,
            updated_at: 1,
        }
    }

    #[test]
    fn permission_modes_never_upgrade_automatic_to_unattended() {
        assert_eq!(permission_mode(Some(RoomPermissionMode::Plan)), "plan");
        assert_eq!(permission_mode(Some(RoomPermissionMode::Auto)), "guarded");
        assert_eq!(permission_mode(Some(RoomPermissionMode::Full)), "yolo");
        assert_eq!(permission_mode(None), "plan");
    }

    #[test]
    fn provider_payload_pins_provider_model_and_protocol() {
        let payload = provider_payload(&provider());
        let provider_config = &payload["providers"][0];
        assert_eq!(provider_config["id"], "moon-7");
        assert_eq!(provider_config["kind"], "anthropic");
        assert_eq!(provider_config["baseUrl"], "https://provider.example/v1");
        assert_eq!(provider_config["models"][0]["id"], "model-1");
        assert_eq!(provider_config["models"][0]["contextWindow"], 90_000);
        assert_eq!(provider_config["apiKey"], "secret-api-key");
    }

    #[test]
    fn maps_core_delta_tool_and_usage_notifications() {
        let text =
            map_notification("message/delta", &json!({"channel":"text","delta":"hello"})).unwrap();
        assert!(matches!(text, RunEvent::TextDelta(value) if value == "hello"));

        let reasoning = map_notification(
            "message/delta",
            &json!({"channel":"reasoning","delta":"checking"}),
        )
        .unwrap();
        assert!(matches!(reasoning, RunEvent::Reasoning(value) if value == "checking"));

        let tool = map_notification(
            "tool/started",
            &json!({"callId":"call-1","tool":"read_file","input":{"path":"a.txt"}}),
        )
        .unwrap();
        assert!(
            matches!(tool, RunEvent::ToolStart { tool_call_id, name, .. } if tool_call_id == "call-1" && name == "read_file")
        );

        let usage = map_notification(
            "usage/updated",
            &json!({"turnUsage":{"inputTokens":7,"outputTokens":3}}),
        )
        .unwrap();
        assert!(matches!(
            usage,
            RunEvent::Usage {
                token_count: Some(10),
                ..
            }
        ));
    }

    #[test]
    fn skips_intermediate_messages_with_tool_calls_when_extracting_final_text() {
        let intermediate = json!({
            "message":{"role":"assistant","parts":[
                {"type":"text","text":"working"},
                {"type":"tool_call","callId":"call-1","tool":"read_file"}
            ]}
        });
        assert_eq!(completed_assistant_text(&intermediate), None);
        let final_message = json!({
            "message":{"role":"assistant","parts":[{"type":"text","text":"done"}]}
        });
        assert_eq!(
            completed_assistant_text(&final_message).as_deref(),
            Some("done")
        );
    }

    #[test]
    fn core_permission_result_preserves_once_always_deny_and_cancel() {
        assert_eq!(
            core_permission_result(&InteractionDecision::selected("allow_once")),
            "allow"
        );
        assert_eq!(
            core_permission_result(&InteractionDecision::selected("allow_always")),
            "allow_always"
        );
        assert_eq!(
            core_permission_result(&InteractionDecision::selected("deny")),
            "deny"
        );
        assert_eq!(
            core_permission_result(&InteractionDecision::Cancelled),
            "cancelled"
        );
    }

    #[test]
    fn core_session_id_validation_matches_path_safety_contract() {
        assert!(is_safe_core_session_id("moon-123-456"));
        assert!(!is_safe_core_session_id(""));
        assert!(!is_safe_core_session_id("../other"));
        assert!(!is_safe_core_session_id("bad\\session"));
        assert!(!is_safe_core_session_id(&"x".repeat(129)));
    }

    #[test]
    fn parses_session_id_from_session_create_response() {
        let created = json!({
            "session": {
                "sessionId": "sess_created_1",
                "workspaceId": "moon-workspace"
            }
        });
        assert_eq!(
            created_session_id(&created).as_deref(),
            Some("sess_created_1")
        );
        assert_eq!(created_session_id(&json!({"sessionId": "sess_flat"})), None);
        assert_eq!(
            created_session_id(&json!({"session": {"sessionId": "../escape"}})),
            None
        );
        assert_eq!(created_session_id(&json!({"session": {}})), None);
    }

    #[test]
    fn explicit_binary_path_precedes_packaged_resource() {
        let explicit = "C:/custom/moder-core.exe";
        let located = resolve_moder_program(Some(explicit), None, None, "moder-core.exe");
        assert_eq!(located.source, LocateSource::Configured);
        assert_eq!(located.program, explicit);
    }

    #[test]
    fn packaged_resource_precedes_development_copy() {
        let resources = tempfile::tempdir().unwrap();
        let package_dir = resources.path().join("moder");
        std::fs::create_dir_all(&package_dir).unwrap();
        let packaged = package_dir.join("moder-core.exe");
        std::fs::write(&packaged, b"core").unwrap();
        let development = resources.path().join("dev-moder.exe");
        std::fs::write(&development, b"dev").unwrap();
        let located = resolve_moder_program(
            None,
            Some(resources.path()),
            Some(&development),
            "moder-core.exe",
        );
        assert_eq!(located.source, LocateSource::VendorDefault);
        assert_eq!(located.program, packaged.to_string_lossy());
    }

    #[test]
    fn maps_supported_release_platforms_to_bundled_layouts() {
        let windows = moder_platform_layout("windows", "x86_64").unwrap();
        assert_eq!(windows.resource_dir, "windows-x64");
        assert_eq!(windows.file_name, "moder-core.exe");
        let linux = moder_platform_layout("linux", "x86_64").unwrap();
        assert_eq!(linux.resource_dir, "linux-x64");
        assert_eq!(linux.file_name, "moder-core");
        let macos = moder_platform_layout("macos", "aarch64").unwrap();
        assert_eq!(macos.resource_dir, "darwin-arm64");
        assert_eq!(macos.file_name, "moder-core");
        assert!(moder_platform_layout("macos", "x86_64").is_none());
        assert!(moder_platform_layout("windows", "aarch64").is_none());
    }

    #[test]
    fn turn_system_context_repeats_current_persona_without_overriding_core() {
        let context = turn_system_context(Some("你是管家。"));
        assert_eq!(context["instructions"], "你是管家。");
        assert!(context.get("systemPrompt").is_none());
        assert_eq!(context["memory"], "");
        assert_eq!(context["skillsCatalog"], json!([]));
        assert_eq!(turn_system_context(None)["instructions"], "");
    }

    struct StaticBroker {
        decision: InteractionDecision,
        mode: Option<RoomPermissionMode>,
    }

    impl InteractionBroker for StaticBroker {
        fn request(&self, _request: InteractionRequest) -> crate::domain::interaction::InteractionFuture<'_> {
            let decision = self.decision.clone();
            Box::pin(async move { Ok(decision) })
        }

        fn current_permission_mode(&self) -> Option<RoomPermissionMode> {
            self.mode
        }
    }

    fn run_context(
        permission_mode: Option<RoomPermissionMode>,
        interactions: Option<Arc<dyn InteractionBroker>>,
    ) -> (RunContext, mpsc::Receiver<AppResult<RunEvent>>) {
        let (sender, receiver) = mpsc::channel(16);
        let (_failed_tx, turn_failed) = watch::channel(false);
        (
            RunContext {
                interactions,
                cancel: None,
                permission_mode,
                deadline: None,
                sender,
                api_key: "secret-api-key".to_string(),
                turn_failed,
            },
            receiver,
        )
    }

    fn permission_request_params() -> Value {
        json!({
            "kind": "permission",
            "payload": {
                "tool": "shell",
                "callId": "call-1",
                "input": {"command": "date"},
                "reason": "需要审批"
            }
        })
    }

    #[tokio::test]
    async fn full_permission_mode_auto_allows_without_interaction_events() {
        let (context, mut receiver) = run_context(Some(RoomPermissionMode::Full), None);
        let decision = handle_permission_request(&permission_request_params(), &context)
            .await
            .unwrap();
        assert_eq!(decision, InteractionDecision::selected("allow_always"));
        assert!(
            receiver.try_recv().is_err(),
            "完全访问模式不应发出审批卡片事件"
        );
    }

    #[tokio::test]
    async fn live_full_mode_overrides_stale_auto_snapshot() {
        let broker = Arc::new(StaticBroker {
            decision: InteractionDecision::selected("allow_once"),
            mode: Some(RoomPermissionMode::Full),
        });
        let (context, mut receiver) = run_context(Some(RoomPermissionMode::Auto), Some(broker));
        let decision = handle_permission_request(&permission_request_params(), &context)
            .await
            .unwrap();
        assert_eq!(decision, InteractionDecision::selected("allow_always"));
        assert!(
            receiver.try_recv().is_err(),
            "运行中切到完全访问后不应再弹出审批"
        );
    }

    #[tokio::test]
    async fn auto_permission_mode_emits_request_and_resolution_events() {
        let broker = Arc::new(StaticBroker {
            decision: InteractionDecision::selected("allow_once"),
            mode: Some(RoomPermissionMode::Auto),
        });
        let (context, mut receiver) = run_context(Some(RoomPermissionMode::Auto), Some(broker));
        let decision = handle_permission_request(&permission_request_params(), &context)
            .await
            .unwrap();
        assert_eq!(decision, InteractionDecision::selected("allow_once"));
        let requested = receiver.try_recv().unwrap().unwrap();
        assert!(matches!(
            requested,
            RunEvent::InteractionRequested { request } if request.id == "call-1"
        ));
        let resolved = receiver.try_recv().unwrap().unwrap();
        assert!(matches!(
            resolved,
            RunEvent::InteractionResolved { interaction_id, decision }
                if interaction_id == "call-1"
                    && decision == InteractionDecision::selected("allow_once")
        ));
        assert!(receiver.try_recv().is_err());
    }

    #[tokio::test]
    async fn plan_permission_mode_declines_without_interaction_events() {
        let (context, mut receiver) = run_context(Some(RoomPermissionMode::Plan), None);
        let decision = handle_permission_request(&permission_request_params(), &context)
            .await
            .unwrap();
        assert_eq!(decision, InteractionDecision::Declined);
        assert!(receiver.try_recv().is_err());
    }

    #[tokio::test]
    async fn stderr_turn_failure_is_detected_before_process_exit() {
        let (reader, mut writer) = tokio::io::duplex(128);
        let mut monitor = spawn_stderr_monitor(reader);
        let mut failed = monitor.subscribe();
        writer
            .write_all(b"moder-core: turn task failed\n")
            .await
            .unwrap();
        tokio::time::timeout(
            Duration::from_secs(1),
            wait_for_turn_failure(&mut failed),
        )
        .await
        .expect("写入失败标记后应立即唤醒等待中的回合");
        assert!(monitor.tail().contains(TURN_FAILED_MARKER));
        drop(writer);
        let _ = monitor.finish().await;
    }

    #[test]
    fn windows_verbatim_paths_are_normalized_for_core() {
        assert_eq!(
            normalize_windows_verbatim(r"\\?\C:\Users\Administrator\.moon\workspace"),
            r"C:\Users\Administrator\.moon\workspace"
        );
        assert_eq!(
            normalize_windows_verbatim(r"\\?\UNC\server\share\folder"),
            r"\\server\share\folder"
        );
        assert_eq!(
            normalize_windows_verbatim(r"C:\Users\Administrator\workspace"),
            r"C:\Users\Administrator\workspace"
        );
    }

    #[test]
    fn canonical_directory_result_is_usable_as_plain_path() {
        let dir = tempfile::tempdir().unwrap();
        let path = canonical_directory(&dir.path().to_string_lossy(), "工作区").unwrap();
        assert!(
            !path.starts_with(r"\\?\"),
            "传给 Core 的规范路径不应保留 verbatim 前缀：{path}"
        );
        assert!(Path::new(&path).is_dir());
    }
}
