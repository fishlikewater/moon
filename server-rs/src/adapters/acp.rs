//! ACP（Agent Client Protocol）适配器。
//!
//! Moon 作为 ACP client 与用户在注册表中登记的本地 ACP agent 进程通信，
//! 协议层经由官方 `agent-client-protocol` crate（v1）：
//!
//! - 进程与传输：Moon 负责按注册表定义 spawn agent 进程（cwd/env、进程树
//!   终止、stderr 收集），把 stdio 交给 SDK 的 `ByteStreams`，由它承担
//!   newline-delimited JSON-RPC 的编解码、请求关联与方法分发；
//! - 握手：initialize → session/new（或 session/load 续接既有会话）；
//! - 运行：`session/prompt` 期间把 SDK 的 `SessionNotification` 映射为
//!   RunEvent 流；
//! - 反向请求：应答 `fs/read_text_file` / `fs/write_text_file`（路径必须在
//!   工作区白名单内）与 `session/request_permission`（第一批自动放行）；
//!   其余反向能力（terminal、elicitation 等）未注册处理器，由 SDK 回退为
//!   method-not-found。
//!
//! 与 zcode app-server 传输同构：每次运行 spawn 一个 agent 进程，运行结束
//! 终止整个进程树；文本经 stdin JSON 传递，不受 Windows 命令行长度限制。

use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use agent_client_protocol::v1::schema::{
    AuthenticateRequest, AuthMethod, AuthMethodId, ClientCapabilities, ContentBlock,
    FileSystemCapabilities, InitializeRequest, LoadSessionRequest, NewSessionRequest,
    PermissionOption, PermissionOptionKind, PromptRequest, ReadTextFileRequest,
    ReadTextFileResponse, RequestPermissionOutcome, RequestPermissionRequest,
    RequestPermissionResponse, SelectedPermissionOutcome, SessionConfigId,
    SessionConfigOptionValue, SessionId, SessionModeId, SessionNotification, SessionUpdate,
    SetSessionConfigOptionRequest, SetSessionModeRequest, StopReason, SystemPrompt, TextContent,
    ToolCallContent, ToolCallStatus, WriteTextFileRequest, WriteTextFileResponse,
};
use agent_client_protocol::v1::ConnectionTo;
use agent_client_protocol::{
    Agent, ByteStreams, Client, Error as SdkError, ErrorCode, UntypedMessage,
};
use serde_json::{json, Value};
use tokio::io::AsyncReadExt;
use tokio::process::{Child, ChildStdin, ChildStdout};
use tokio::sync::mpsc;
use tokio_stream::wrappers::ReceiverStream;
use tokio_util::compat::{TokioAsyncReadCompatExt, TokioAsyncWriteCompatExt};

/// 裸命令（如 `npx`）按注册表 PATH + PATHEXT 解析；带路径分隔符的命令原样使用。
/// 返回实际程序与来源，供启动失败时诊断。
pub(crate) fn resolved_program(command: &str) -> (String, &'static str) {
    match super::locate::resolve_bare_command(command) {
        Some(resolved) => (resolved, "PATH"),
        None => (command.to_string(), "原样命令"),
    }
}

use crate::domain::agent::{HarnessKind, ModelConfig};
use crate::domain::harness::{
    AcpAuthMethod, AcpAuthMethodKind, AcpCapabilities, AcpConfigChoice, AcpConfigOption, AcpMode,
    AcpModelOption, CustomHarness, ProbeFailure,
};
use crate::domain::interaction::{
    default_expires_at, InteractionBroker, InteractionDecision, InteractionKind, InteractionOption,
    InteractionRequest,
};
use crate::domain::provider::{provider_env_pairs, ApiProvider};
use crate::domain::room::RoomPermissionMode;
use crate::domain::run_event::{RunEvent, RunInput};
use crate::error::{AppError, AppResult};
use crate::store::{ApiProviderStore, CustomHarnessStore};

use super::acp_provider::{detect_bridge_is, ProviderBridgePlan};
use super::frame_recording::{FrameRecorder, RecordingReader, RecordingWriter};

use super::types::EventStream;

/// 每次运行独立 spawn 的 ACP 适配器；定义在运行时从注册表读取。
pub struct AcpAdapter {
    store: CustomHarnessStore,
    providers: ApiProviderStore,
    custom_harness_id: Option<i64>,
}

impl AcpAdapter {
    pub fn new(
        store: CustomHarnessStore,
        providers: ApiProviderStore,
        custom_harness_id: Option<i64>,
    ) -> Self {
        Self {
            store,
            providers,
            custom_harness_id,
        }
    }
}

impl crate::adapters::HarnessAdapter for AcpAdapter {
    fn kind(&self) -> HarnessKind {
        HarnessKind::Acp
    }

    fn run(&self, input: RunInput) -> EventStream {
        self.start(input, None, None)
    }

    fn run_with_interactions(
        &self,
        input: RunInput,
        interactions: Option<Arc<dyn InteractionBroker>>,
        cancel: Option<Arc<AtomicBool>>,
    ) -> EventStream {
        self.start(input, interactions, cancel)
    }
}

impl AcpAdapter {
    fn start(
        &self,
        input: RunInput,
        interactions: Option<Arc<dyn InteractionBroker>>,
        cancel: Option<Arc<AtomicBool>>,
    ) -> EventStream {
        let (sender, receiver) = mpsc::channel(128);
        let store = self.store.clone();
        let providers = self.providers.clone();
        let custom_harness_id = self.custom_harness_id;
        tokio::spawn(async move {
            let result = match custom_harness_id {
                Some(id) => match store.get_by_id(id).await {
                    Ok(Some(harness)) => {
                        run_with_harness(
                            &store, &harness, &providers, input, &sender, interactions, cancel,
                        )
                        .await
                    }
                    Ok(None) => Err(AppError::harness_run_failed(format!(
                        "自定义 ACP agent 不存在：{id}"
                    ))),
                    Err(error) => Err(error),
                },
                None => Err(AppError::validation(
                    "智能体未绑定自定义 ACP agent，请编辑智能体后重新选择",
                )),
            };
            if let Err(error) = result {
                let _ = sender.send(Err(error)).await;
            }
        });
        Box::pin(ReceiverStream::new(receiver))
    }
}

/// 一次 ACP 运行的完整流程：spawn → 握手 → prompt → 映射 → 收尾。
async fn run_with_harness(
    store: &CustomHarnessStore,
    harness: &CustomHarness,
    providers: &ApiProviderStore,
    input: RunInput,
    sender: &mpsc::Sender<AppResult<RunEvent>>,
    interactions: Option<Arc<dyn InteractionBroker>>,
    cancel: Option<Arc<AtomicBool>>,
) -> AppResult<()> {
    // 供应商注入在 spawn 前解析：绑定失效直接失败，不发请求不启动进程。
    // 可桥接的 agent 会生成隔离配置；其余保持纯 env 注入。
    let provider = resolve_bound_provider(input.config.as_ref(), providers).await?;
    let bridge = match provider.as_ref() {
        Some(provider) => super::acp_provider::prepare_provider_bridge(
            harness,
            provider,
            input.config.as_ref(),
            input.session.as_ref(),
        )?,
        None => None,
    };
    let provider_env: Vec<(String, String)> = match &bridge {
        Some(plan) => plan.env.clone(),
        None => provider
            .as_ref()
            .map(|provider| {
                provider_env_pairs(provider.protocol, &provider.base_url, &provider.api_key)
                    .into_iter()
                    .map(|(key, value)| (key.to_string(), value))
                    .collect()
            })
            .unwrap_or_default(),
    };
    // 桥接的启动参数（Qoder 的 --config-dir）追加在 harness.args 之后；
    // 不修改注册表定义本身。
    let bridge_extra_args: Vec<String> = match &bridge {
        Some(plan) => plan.extra_args.clone(),
        None => Vec::new(),
    };

    let (program, source) = resolved_program(&harness.command);
    let mut command = crate::process::command(&program);
    command
        .args(&harness.args)
        .args(&bridge_extra_args)
        .current_dir(&input.workspace_dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (key, value) in &harness.env {
        command.env(key, value);
    }
    // 供应商注入后置：覆盖手填同名词（绑定供应商即生效的语义）。
    for (key, value) in &provider_env {
        command.env(key, value);
    }
    for (key, value) in crate::adapters::moon_env_pairs(&input) {
        command.env(key, value);
    }

    let mut child = command.spawn().map_err(|error| {
        AppError::harness_run_failed(format!(
            "无法启动自定义 ACP agent「{}」（程序 {program}，来源 {source}）：{error}",
            harness.name
        ))
    })?;
    let stdin = child
        .stdin
        .take()
        .ok_or_else(|| AppError::harness_run_failed("无法写入自定义 ACP agent 的标准输入"))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| AppError::harness_run_failed("无法读取自定义 ACP agent 的标准输出"))?;
    let mut stderr = child
        .stderr
        .take()
        .ok_or_else(|| AppError::harness_run_failed("无法读取自定义 ACP agent 的错误输出"))?;
    let mut stderr_task = tokio::spawn(async move {
        let mut buffer = String::new();
        let _ = stderr.read_to_string(&mut buffer).await;
        buffer
    });

    let scope = Arc::new(WorkspaceScope::new(
        &input.workspace_dir,
        &input.additional_directories,
    ));
    let model_override = bridge
        .as_ref()
        .and_then(|plan| plan.effective_model.as_deref());
    let model_via_env = bridge
        .as_ref()
        .is_some_and(|plan| plan.model_via_env);
    // 桥接供应商模型来自 Moon 注入的隔离配置，agent 宣告列表必然不含它；
    // 模型链命中不了宣告值时不得提示「未宣告模型」（与 model_via_env 同理）。
    let model_from_bridge = model_override.is_some();
    let kimi_home_dir = kimi_home(harness, &bridge);
    // Kimi 被后台任务通知 steer 后会以 end_turn 结束当前轮并立刻另起通知轮；
    // 这类桥接运行在收尾时需等待通知轮完成，避免提前终止子进程丢失输出。
    let kimi_continuation = kimi_home_dir
        .as_ref()
        .map(|_| ContinuationTimings::resolve(harness));
    let clock = super::RunClock::new();
    let result = super::with_run_timeout(
        input.timeout,
        cancel.as_deref(),
        &clock,
        run_protocol(
            &input,
            scope,
            stdin,
            stdout,
            sender,
            model_override,
            model_via_env,
            model_from_bridge,
            kimi_continuation,
            interactions.as_deref(),
            &clock,
            store,
            harness.id,
        ),
    )
    .await;

    terminate_process_tree(&mut child).await;
    let stderr_text =
        match tokio::time::timeout(std::time::Duration::from_millis(800), &mut stderr_task).await {
            Ok(Ok(text)) => text,
            _ => {
                stderr_task.abort();
                String::new()
            }
        };

    match result {
        Err(error) => {
            // 字符安全截断；与 codex/zcode 共用同一份实现。
            let tail = super::tail(&stderr_text);
            let tail = tail.trim();
            if tail.is_empty() {
                Err(error)
            } else {
                let message = format!("{}：{}", error.message, tail);
                Err(AppError::new(error.code, message))
            }
        }
        Ok(outcome) => {
            if !outcome.produced_text {
                // Kimi 把 provider 错误写进自己的会话日志，但 ACP 只返回
                // end_turn；空回复时读取该会话的失败 turn 透传到运行错误。
                if let Some(home) = kimi_home_dir {
                    if let Some(detail) = super::acp_diagnostics::kimi_last_upstream_error(
                        &home,
                        &outcome.session_id,
                    ) {
                        return Err(AppError::harness_run_failed(format!(
                            "ACP agent「{}」未返回回复内容；上游错误：{detail}",
                            harness.name
                        )));
                    }
                }
                // 其他 ACP agent 至少把已捕获的 stderr 尾部带给用户。
                let tail = super::tail(&stderr_text);
                let tail = tail.trim();
                if !tail.is_empty() {
                    return Err(AppError::harness_run_failed(format!(
                        "ACP agent「{}」未返回回复内容：{tail}",
                        harness.name
                    )));
                }
            }
            Ok(())
        }
    }
}

/// Kimi 后台通知续跑的时间阈值；harness.env 优先，其次进程环境变量。
#[derive(Debug, Clone, Copy)]
struct ContinuationTimings {
    grace: Duration,
    quiet: Duration,
}

const CONTINUATION_GRACE_ENV: &str = "MOON_ACP_CONTINUATION_GRACE_MS";
const CONTINUATION_QUIET_ENV: &str = "MOON_ACP_CONTINUATION_QUIET_MS";
const DEFAULT_CONTINUATION_GRACE_MS: u64 = 8_000;
const DEFAULT_CONTINUATION_QUIET_MS: u64 = 12_000;

impl ContinuationTimings {
    fn resolve(harness: &CustomHarness) -> Self {
        let read_ms = |key: &str| -> Option<u64> {
            harness
                .env
                .get(key)
                .and_then(|value| value.trim().parse::<u64>().ok())
                .or_else(|| {
                    std::env::var(key)
                        .ok()
                        .and_then(|value| value.trim().parse::<u64>().ok())
                })
        };
        Self {
            grace: Duration::from_millis(
                read_ms(CONTINUATION_GRACE_ENV).unwrap_or(DEFAULT_CONTINUATION_GRACE_MS),
            ),
            quiet: Duration::from_millis(
                read_ms(CONTINUATION_QUIET_ENV).unwrap_or(DEFAULT_CONTINUATION_QUIET_MS),
            ),
        }
    }
}

/// 通知处理器与 prompt 收尾共享的续跑信号快照。
#[derive(Debug, Clone, Copy)]
struct ContinuationSnapshot {
    /// 已映射的活动事件数（文本/思考/工具开始与结束）。
    activity: u64,
    /// 最后一个活动事件是否为助手文本增量。
    trailing_text: bool,
    /// 尚未结束的工具调用数。
    open_tools: usize,
    /// 最近一次任意 session/update 通知时间。
    last_notification: Option<Instant>,
}

impl ContinuationSnapshot {
    /// 本轮存在活动且不是以助手文本收尾：Kimi 可能因后台任务 steer 转入通知轮。
    fn should_await_continuation(&self) -> bool {
        self.activity > 0 && !self.trailing_text
    }
}

#[derive(Default)]
struct ContinuationState {
    activity: u64,
    trailing_text: bool,
    open_tools: HashSet<String>,
    last_notification: Option<Instant>,
    final_text: String,
}

impl ContinuationState {
    fn snapshot(&self) -> ContinuationSnapshot {
        ContinuationSnapshot {
            activity: self.activity,
            trailing_text: self.trailing_text,
            open_tools: self.open_tools.len(),
            last_notification: self.last_notification,
        }
    }
}

/// ACP 通知回调顺序执行；该信号在同一临界区内维护本轮累计助手文本与
/// 活动快照，供收尾判断是否需要等待通知轮并拼装 Final。
#[derive(Default)]
struct ContinuationSignal {
    state: Mutex<ContinuationState>,
}

impl ContinuationSignal {
    fn record(&self, event: Option<&RunEvent>, now: Instant) {
        let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        state.last_notification = Some(now);
        match event {
            Some(RunEvent::TextDelta(delta)) => {
                state.final_text.push_str(delta);
                state.activity += 1;
                state.trailing_text = true;
            }
            Some(RunEvent::Reasoning(_)) => {
                state.activity += 1;
                state.trailing_text = false;
            }
            Some(RunEvent::ToolStart { tool_call_id, .. }) => {
                state.activity += 1;
                state.trailing_text = false;
                state.open_tools.insert(tool_call_id.clone());
            }
            Some(RunEvent::ToolEnd { tool_call_id, .. }) => {
                state.activity += 1;
                state.trailing_text = false;
                if let Some(id) = tool_call_id {
                    state.open_tools.remove(id);
                }
            }
            _ => {}
        }
    }

    fn snapshot(&self) -> ContinuationSnapshot {
        let state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        state.snapshot()
    }

    /// 原子读取收尾快照与已累计文本；快照中的 activity 即续跑等待基线。
    fn final_state(&self) -> (ContinuationSnapshot, String) {
        let state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        (state.snapshot(), state.final_text.clone())
    }

    fn final_text(&self) -> String {
        let state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        state.final_text.clone()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ContinuationStep {
    Waiting,
    NoContinuation,
    Finalize,
}

/// 续跑等待判定：先等续跑活动出现（grace），出现后等待工具清空且静默超过 quiet。
fn continuation_step(
    snapshot: &ContinuationSnapshot,
    activity_base: u64,
    activity_started: Option<Instant>,
    wait_started: Instant,
    now: Instant,
    timings: &ContinuationTimings,
) -> ContinuationStep {
    let Some(started) = activity_started else {
        if snapshot.activity > activity_base {
            return ContinuationStep::Waiting;
        }
        return if now.saturating_duration_since(wait_started) >= timings.grace {
            ContinuationStep::NoContinuation
        } else {
            ContinuationStep::Waiting
        };
    };
    if snapshot.open_tools > 0 {
        return ContinuationStep::Waiting;
    }
    let quiet_since = snapshot.last_notification.unwrap_or(started).max(started);
    if now.saturating_duration_since(quiet_since) >= timings.quiet {
        ContinuationStep::Finalize
    } else {
        ContinuationStep::Waiting
    }
}

/// 等待 Kimi 通知轮结束；activity_base 为收尾快照的活动数，此后任何活动都算续跑。
async fn wait_for_kimi_continuation(
    signal: &ContinuationSignal,
    activity_base: u64,
    timings: ContinuationTimings,
) {
    let poll = Duration::from_millis(50);
    let wait_started = Instant::now();
    let mut activity_started: Option<Instant> = None;
    loop {
        tokio::time::sleep(poll).await;
        let now = Instant::now();
        let snapshot = signal.snapshot();
        if activity_started.is_none() && snapshot.activity > activity_base {
            activity_started = Some(now);
            continue;
        }
        match continuation_step(
            &snapshot,
            activity_base,
            activity_started,
            wait_started,
            now,
            &timings,
        ) {
            ContinuationStep::Waiting => {}
            ContinuationStep::NoContinuation | ContinuationStep::Finalize => return,
        }
    }
}

/// Kimi 的配置根：桥接计划优先，其次 harness env / 进程 env / 默认目录。
fn kimi_home(harness: &CustomHarness, bridge: &Option<ProviderBridgePlan>) -> Option<PathBuf> {
    if let Some(plan) = bridge {
        if plan.kind == "kimi" {
            if let Some((_, home)) = plan.env.iter().find(|(key, _)| key == "KIMI_CODE_HOME") {
                return Some(PathBuf::from(home));
            }
        }
    }
    if !detect_bridge_is(&harness.command, &harness.args, "kimi") {
        return None;
    }
    if let Some(home) = harness.env.get("KIMI_CODE_HOME") {
        return Some(PathBuf::from(home));
    }
    if let Ok(home) = std::env::var("KIMI_CODE_HOME") {
        return Some(PathBuf::from(home));
    }
    Some(super::codex_config::home_dir().join(".kimi-code"))
}

/// 解析智能体绑定的模型供应商。
///
/// - 未绑定（config 无 `apiProviderId`）→ `None`，行为与历史一致；
/// - 绑定失效（不存在/已停用）→ 可读错误，不 spawn；
/// - 正常 → 返回供应商；env 或桥接配置由调用方按 agent 类型决定。
async fn resolve_bound_provider(
    config: Option<&ModelConfig>,
    providers: &ApiProviderStore,
) -> AppResult<Option<ApiProvider>> {
    let provider_id = config
        .and_then(|config| config.get("apiProviderId"))
        .and_then(Value::as_i64);
    let Some(id) = provider_id else {
        return Ok(None);
    };
    let provider = providers.get_by_id(id).await?.ok_or_else(|| {
        AppError::harness_run_failed(format!(
            "模型供应商不存在：{id}，请编辑智能体重新选择模型供应商"
        ))
    })?;
    if !provider.enabled {
        return Err(AppError::harness_run_failed(format!(
            "模型供应商「{}」已停用，请启用该供应商或编辑智能体更换",
            provider.name
        )));
    }
    Ok(Some(provider))
}

/// 探测 ACP agent 能力：initialize + session/new，不发 prompt；
/// 无论成功、失败或超时，都终止整个进程树。
///
/// 探测阶段不注册反向请求处理器；agent 在探测期间发起的 fs/权限请求由
/// SDK 回退 method-not-found（与 terminal/elicitation 同路径）。
/// 自动认证步骤：在 initialize 之后、session/new 之前发送 `authenticate`。
#[derive(Debug, Clone)]
pub struct AuthStep {
    pub method_id: String,
    pub timeout: Duration,
}

pub async fn probe_capabilities(
    harness: &CustomHarness,
    workspace_dir: &str,
    timeout: Duration,
) -> Result<AcpCapabilities, ProbeFailure> {
    probe_capabilities_with_auth(harness, workspace_dir, timeout, None).await
}

/// 探测能力；`auth` 为 `Some` 时先完成客户端认证再创建会话。
pub async fn probe_capabilities_with_auth(
    harness: &CustomHarness,
    workspace_dir: &str,
    timeout: Duration,
    auth: Option<AuthStep>,
) -> Result<AcpCapabilities, ProbeFailure> {
    let (program, source) = resolved_program(&harness.command);
    let mut command = crate::process::command(&program);
    command
        .args(&harness.args)
        .current_dir(workspace_dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (key, value) in &harness.env {
        command.env(key, value);
    }

    let mut child = command.spawn().map_err(|error| {
        probe_failure(AppError::harness_run_failed(format!(
            "无法启动自定义 ACP agent「{}」（程序 {program}，来源 {source}）：{error}",
            harness.name
        )))
    })?;
    let stdin = child.stdin.take().ok_or_else(|| {
        probe_failure(AppError::harness_run_failed(
            "无法写入自定义 ACP agent 的标准输入",
        ))
    })?;
    let stdout = child.stdout.take().ok_or_else(|| {
        probe_failure(AppError::harness_run_failed(
            "无法读取自定义 ACP agent 的标准输出",
        ))
    })?;
    let mut stderr = child.stderr.take().ok_or_else(|| {
        probe_failure(AppError::harness_run_failed(
            "无法读取自定义 ACP agent 的错误输出",
        ))
    })?;
    let mut stderr_task = tokio::spawn(async move {
        let mut buffer = String::new();
        let _ = stderr.read_to_string(&mut buffer).await;
        buffer
    });

    // initialize 成功后立即记录声明；session/new 失败时也要带出，供认证引导落库。
    let declared_auth: Arc<Mutex<Vec<AcpAuthMethod>>> = Arc::new(Mutex::new(Vec::new()));
    let declared_auth_in_init = declared_auth.clone();
    let auth_in_handshake = auth.clone();

    let outcome = tokio::time::timeout(timeout, async {
        let new_session = UntypedMessage::new(
            "session/new",
            NewSessionRequest::new(PathBuf::from(workspace_dir)).mcp_servers(Vec::new()),
        )
        .map_err(|error| protocol_error("创建 ACP 探测会话失败", error))?;
        Client
            .v1()
            .connect_with(
                {
                    let recorder = FrameRecorder::from_env("acp-probe");
                    let stdin = RecordingWriter::new(stdin, recorder.clone());
                    let stdout = RecordingReader::new(stdout, recorder);
                    ByteStreams::new(stdin.compat_write(), stdout.compat())
                },
                |connection: ConnectionTo<Agent>| async move {
                    let init_response = connection
                        .send_request(initialize_request())
                        .block_task()
                        .await
                        .map_err(|error| protocol_error("ACP initialize 失败", error))?;
                    let auth_methods = auth_methods_from(&init_response.auth_methods);
                    if let Ok(mut slot) = declared_auth_in_init.lock() {
                        *slot = auth_methods.clone();
                    }

                    if let Some(step) = auth_in_handshake.as_ref() {
                        let request =
                            AuthenticateRequest::new(AuthMethodId::new(step.method_id.clone()));
                        match tokio::time::timeout(
                            step.timeout,
                            connection.send_request(request).block_task(),
                        )
                        .await
                        {
                            Err(_) => {
                                return Err(SdkError::new(
                                    ErrorCode::INTERNAL_ERROR,
                                    format!(
                                        "客户端登录未在 {} 秒内完成，请改为终端登录",
                                        step.timeout.as_secs()
                                    ),
                                ));
                            }
                            Ok(Err(error)) => {
                                return Err(protocol_error("ACP 认证失败", error));
                            }
                            Ok(Ok(_)) => {}
                        }
                    }

                    let value = connection
                        .send_request(new_session)
                        .block_task()
                        .await
                        .map_err(|error| {
                            let message =
                                format!("创建 ACP 探测会话失败：{}", error.message);
                            SdkError::new(
                                ErrorCode::INTERNAL_ERROR,
                                auth_methods_hint(message, &auth_methods),
                            )
                        })?;
                    value
                        .get("sessionId")
                        .and_then(Value::as_str)
                        .ok_or_else(|| {
                            SdkError::new(ErrorCode::INTERNAL_ERROR, "ACP agent 未返回 sessionId")
                        })?;
                    let mut capabilities = parse_capabilities(&value);
                    apply_initialize_declaration(
                        &mut capabilities,
                        init_response.agent_capabilities.load_session,
                        init_response
                            .agent_capabilities
                            .session_capabilities
                            .system_prompt
                            .is_some(),
                        auth_methods,
                    );
                    Ok::<_, SdkError>(capabilities)
                },
            )
            .await
    })
    .await;

    terminate_process_tree(&mut child).await;
    let stderr_text = match tokio::time::timeout(Duration::from_millis(800), &mut stderr_task).await
    {
        Ok(Ok(text)) => text,
        _ => {
            stderr_task.abort();
            String::new()
        }
    };

    let declarations = declared_auth
        .lock()
        .map(|methods| methods.clone())
        .unwrap_or_default();
    match outcome {
        Err(_) => Err(ProbeFailure {
            error: AppError::harness_run_failed(format!(
                "ACP 能力探测超过 {} 秒未完成，已终止",
                timeout.as_secs()
            )),
            auth_methods: declarations,
        }),
        Ok(Err(error)) => {
            let tail = super::tail(&stderr_text);
            let tail = tail.trim();
            let message = error.message;
            let error = if tail.is_empty() {
                AppError::harness_run_failed(message)
            } else {
                AppError::harness_run_failed(format!("{message}：{tail}"))
            };
            Err(ProbeFailure {
                error,
                auth_methods: declarations,
            })
        }
        Ok(Ok(capabilities)) => Ok(capabilities),
    }
}

/// 探测在 initialize 前失败时的统一包装：没有声明可落库。
fn probe_failure(error: AppError) -> ProbeFailure {
    ProbeFailure {
        error,
        auth_methods: Vec::new(),
    }
}

/// 一次 prompt 的结果：会话 id 供诊断定位，是否产生文本供空回复判定。
struct RunOutcome {
    session_id: String,
    produced_text: bool,
}

/// 通过 SDK 运行一次完整会话：注册通知与反向请求处理器，随后在
/// `connect_with` 的主流程里完成握手、偏好设置与 prompt。
async fn run_protocol(
    input: &RunInput,
    scope: Arc<WorkspaceScope>,
    stdin: ChildStdin,
    stdout: ChildStdout,
    sender: &mpsc::Sender<AppResult<RunEvent>>,
    model_override: Option<&str>,
    model_via_env: bool,
    model_from_bridge: bool,
    kimi_continuation: Option<ContinuationTimings>,
    interactions: Option<&dyn InteractionBroker>,
    clock: &super::RunClock,
    store: &CustomHarnessStore,
    harness_id: i64,
) -> AppResult<RunOutcome> {
    // prompt 期间的文本增量在通知处理器里累积到续跑信号，prompt 响应返回后拼装 Final。
    // ACP session/load 会在响应前回放历史 session/update；prompt 发送前的
    // 更新不属于本轮输出，统一丢弃，避免旧回复进入 Final 或 progress。
    let accept_updates = Arc::new(AtomicBool::new(false));
    let continuation = Arc::new(ContinuationSignal::default());

    let notify_sender = sender.clone();
    let notify_accept = Arc::clone(&accept_updates);
    let notify_continuation = Arc::clone(&continuation);
    let read_scope = Arc::clone(&scope);
    let write_scope = Arc::clone(&scope);

    let outcome = Client
        .v1()
        .on_receive_notification(
            async move |notification: SessionNotification, _cx| {
                // 已声明差异：旧实现发送失败即终止运行；SDK 对无请求目标的
                // 处理器错误只记 warn，agent 会继续跑到 turn 结束或运行超时。
                // 消费端提前退出（如运行详情中途关闭）依赖总时长上限兜底。
                if !notify_accept.load(Ordering::SeqCst) {
                    return Ok(());
                }
                let event = map_update(notification.update);
                notify_continuation.record(event.as_ref(), Instant::now());
                if let Some(event) = event {
                    send_event(&notify_sender, event)
                        .await
                        .map_err(sdk_internal)?;
                }
                Ok(())
            },
            agent_client_protocol::on_receive_notification!(),
        )
        .on_receive_request(
            async move |request: ReadTextFileRequest, responder, _connection| {
                match read_workspace_file(&read_scope, &request.path.to_string_lossy()).await {
                    Ok(content) => responder.respond(ReadTextFileResponse::new(content))?,
                    Err(error) => responder.respond_with_error(SdkError::new(
                        ErrorCode::INVALID_PARAMS,
                        error.message,
                    ))?,
                }
                Ok(())
            },
            agent_client_protocol::on_receive_request!(),
        )
        .on_receive_request(
            async move |request: WriteTextFileRequest, responder, _connection| {
                match write_workspace_file(
                    &write_scope,
                    &request.path.to_string_lossy(),
                    &request.content,
                )
                .await
                {
                    Ok(()) => responder.respond(WriteTextFileResponse::new())?,
                    Err(error) => responder.respond_with_error(SdkError::new(
                        ErrorCode::INVALID_PARAMS,
                        error.message,
                    ))?,
                }
                Ok(())
            },
            agent_client_protocol::on_receive_request!(),
        )
        .on_receive_request(
            async move |request: RequestPermissionRequest, responder, _connection| {
                let outcome = acp_permission_outcome(
                    &request,
                    input.permission_mode,
                    interactions,
                    clock,
                    sender,
                )
                .await
                .map_err(sdk_internal)?;
                responder.respond(RequestPermissionResponse::new(outcome))?;
                Ok(())
            },
            agent_client_protocol::on_receive_request!(),
        )
        .connect_with(
            {
                let recorder = FrameRecorder::from_env("acp");
                let stdin = RecordingWriter::new(stdin, recorder.clone());
                let stdout = RecordingReader::new(stdout, recorder);
                ByteStreams::new(stdin.compat_write(), stdout.compat())
            },
            |connection: ConnectionTo<Agent>| async move {
                run_session(
                    connection,
                    input,
                    sender,
                    &accept_updates,
                    &continuation,
                    kimi_continuation,
                    model_override,
                    model_via_env,
                    model_from_bridge,
                    store,
                    harness_id,
                )
                .await
            },
        )
        .await;

    outcome.map_err(|error| AppError::harness_run_failed(error.message))
}

/// `connect_with` 主流程：initialize → 会话 → 偏好 → prompt。
async fn run_session(
    connection: ConnectionTo<Agent>,
    input: &RunInput,
    sender: &mpsc::Sender<AppResult<RunEvent>>,
    accept_updates: &Arc<AtomicBool>,
    continuation: &ContinuationSignal,
    kimi_continuation: Option<ContinuationTimings>,
    model_override: Option<&str>,
    model_via_env: bool,
    model_from_bridge: bool,
    store: &CustomHarnessStore,
    harness_id: i64,
) -> Result<RunOutcome, SdkError> {
    // 1. initialize：宣告客户端能力；fs 反向读写按需开启。
    let init_response = connection
        .send_request(initialize_request())
        .block_task()
        .await
        .map_err(|error| protocol_error("ACP initialize 失败", error))?;
    let load_session = init_response.agent_capabilities.load_session;
    // ACP 只在 agent 显式宣告 sessionCapabilities.systemPrompt 时接受标准字段；
    // 未宣告时保持兼容：由 fallback 在首轮/人设变化时并入 prompt。
    let supports_system_prompt = init_response
        .agent_capabilities
        .session_capabilities
        .system_prompt
        .is_some();
    // initialize 的声明不属于 session/new 响应；回写快照前必须一并带上，
    // 否则认证引导与恢复会话能力会被空快照覆盖。
    let initialize_auth_methods = auth_methods_from(&init_response.auth_methods);
    let system_prompt = input.system_prompt.as_ref().map(|text| {
        SystemPrompt::new(vec![ContentBlock::Text(TextContent::new(text.clone()))])
    });
    let request_system_prompt = supports_system_prompt
        .then_some(system_prompt.as_ref())
        .flatten();

    // 2. 会话：优先续接；load 失败回退新建。响应体携带 agent 自报的能力快照。
    let (session_id, capabilities, resumed) = match input
        .session
        .as_ref()
        .and_then(|session| session.harness_session_id.clone())
    {
        Some(existing) if load_session => {
            match load_session_message(&connection, &existing, input, request_system_prompt).await {
                Ok(value) => (existing, parse_capabilities(&value), true),
                Err(_) => {
                    let (session_id, capabilities) = create_session(
                        &connection,
                        input,
                        request_system_prompt,
                        store,
                        harness_id,
                        load_session,
                        supports_system_prompt,
                        &initialize_auth_methods,
                    )
                    .await?;
                    (session_id, capabilities, false)
                }
            }
        }
        _ => {
            let (session_id, capabilities) = create_session(
                &connection,
                input,
                request_system_prompt,
                store,
                harness_id,
                load_session,
                supports_system_prompt,
                &initialize_auth_methods,
            )
            .await?;
            (session_id, capabilities, false)
        }
    };

    send_event(sender, RunEvent::Session(session_id.clone()))
        .await
        .map_err(sdk_internal)?;

    // 3. 偏好：权限模式与模型是 best-effort 设置，失败只提示，不中断运行。
    apply_session_preferences(
        input,
        &session_id,
        &capabilities,
        &connection,
        sender,
        model_override,
        model_via_env,
        model_from_bridge,
    )
    .await?;

    // 4. prompt：响应只在 turn 结束后返回；期间以通知与反向请求为主。
    //    agent 返回的错误信息保持原样透传，与既有行为一致。
    //    加载会话的回放通知已全部到达；从这里开始接收的才是本轮输出。
    let prompt = if supports_system_prompt {
        input.prompt.clone()
    } else {
        super::merge_system_prompt(
            &input.prompt,
            input.system_prompt.as_deref(),
            input.system_prompt_delivered && resumed,
        )
    };
    accept_updates.store(true, Ordering::SeqCst);
    let prompt_response = connection
        .send_request(PromptRequest::new(
            SessionId::from(session_id.clone()),
            vec![ContentBlock::Text(TextContent::new(prompt))],
        ))
        .block_task()
        .await?;

    let stop_reason = stop_reason_text(prompt_response.stop_reason);
    let (snapshot, streamed) = continuation.final_state();
    if stop_reason != "end_turn" && streamed.is_empty() {
        return Err(SdkError::new(
            ErrorCode::INTERNAL_ERROR,
            format!("ACP agent 提前停止（{stop_reason}），未产生回复"),
        ));
    }
    if stop_reason == "end_turn" && snapshot.should_await_continuation() {
        if let Some(timings) = kimi_continuation {
            wait_for_kimi_continuation(continuation, snapshot.activity, timings).await;
        }
    }
    // 收尾等待期间通知可能仍在到达；发送 Final 前统一读取最新累计文本。
    let streamed = continuation.final_text();
    let produced_text = !streamed.is_empty();
    if produced_text {
        let text = if stop_reason == "end_turn" {
            streamed
        } else {
            format!("{streamed}\n\n（ACP agent 停止原因：{stop_reason}）")
        };
        send_event(sender, RunEvent::Final(text))
            .await
            .map_err(sdk_internal)?;
    }

    // 运行成功即视为 agent 正常退出；child 的进程树终止由调用方收尾完成。
    Ok(RunOutcome {
        session_id,
        produced_text,
    })
}

/// 构造 initialize 请求：宣告客户端能力，fs 反向读写按需开启。
fn initialize_request() -> InitializeRequest {
    InitializeRequest::new(agent_client_protocol::schema::ProtocolVersion::V1).client_capabilities(
        ClientCapabilities::new().fs(FileSystemCapabilities::new()
            .read_text_file(true)
            .write_text_file(true)),
    )
}

/// 新建会话；附加目录一次传入，agent 不支持时按协议忽略。
///
/// 会话响应沿用 Moon 的容错解析（含旧式 `models` 兜底），因此经 SDK 的
/// raw 消息通道发送：请求参数仍是 SDK 类型序列化，响应保持原始 JSON。
async fn create_session(
    connection: &ConnectionTo<Agent>,
    input: &RunInput,
    system_prompt: Option<&SystemPrompt>,
    store: &CustomHarnessStore,
    harness_id: i64,
    load_session: bool,
    native_system_prompt: bool,
    auth_methods: &[AcpAuthMethod],
) -> Result<(String, AcpCapabilities), SdkError> {
    let mut request = NewSessionRequest::new(PathBuf::from(&input.workspace_dir))
        .mcp_servers(Vec::new())
        .additional_directories(
            input
                .additional_directories
                .iter()
                .map(PathBuf::from)
                .collect(),
        );
    if let Some(system_prompt) = system_prompt {
        request = request.system_prompt(system_prompt.clone());
    }
    let message = UntypedMessage::new("session/new", &request)
        .map_err(|error| protocol_error("创建 ACP 会话失败", error))?;
    let value = connection
        .send_request(message)
        .block_task()
        .await
        .map_err(|error| protocol_error("创建 ACP 会话失败", error))?;

    let session_id = value
        .get("sessionId")
        .and_then(Value::as_str)
        .ok_or_else(|| SdkError::new(ErrorCode::INTERNAL_ERROR, "ACP agent 未返回 sessionId"))?;
    let mut capabilities = parse_capabilities(&value);
    apply_initialize_declaration(
        &mut capabilities,
        load_session,
        native_system_prompt,
        auth_methods.to_vec(),
    );
    // 运行时快照回写：UI 的模型候选来自注册表，旧探测快照可能已过期。
    // initialize 声明必须随快照保留，避免认证引导与恢复会话能力被清空。
    // 回写失败只记日志，不影响本次运行。
    if let Err(error) = store
        .save_capabilities(harness_id, &capabilities, crate::domain::now_ms())
        .await
    {
        tracing::warn!(
            harness_id,
            error = %error.message,
            "ACP 运行时能力快照回写失败"
        );
    }
    Ok((session_id.to_string(), capabilities))
}

/// 续接既有会话；响应保持原始 JSON 以复用容错解析。
async fn load_session_message(
    connection: &ConnectionTo<Agent>,
    session_id: &str,
    input: &RunInput,
    system_prompt: Option<&SystemPrompt>,
) -> Result<Value, SdkError> {
    let mut request =
        LoadSessionRequest::new(session_id.to_string(), PathBuf::from(&input.workspace_dir));
    if let Some(system_prompt) = system_prompt {
        request = request.system_prompt(system_prompt.clone());
    }
    let message = UntypedMessage::new("session/load", &request)?;
    connection
        .send_request(message)
        .block_task()
        .await
        .map_err(|error| protocol_error("加载 ACP 会话失败", error))
}

/// 把 session 响应解析为能力快照；缺字段或类型不符时回退为空快照。
fn parse_capabilities(value: &Value) -> AcpCapabilities {
    let mut capabilities = AcpCapabilities::default();

    if let Some(modes) = value.get("modes").and_then(Value::as_object) {
        capabilities.current_mode_id = modes
            .get("currentModeId")
            .and_then(Value::as_str)
            .map(str::to_string);
        capabilities.modes = modes
            .get("availableModes")
            .and_then(Value::as_array)
            .map(|items| items.iter().filter_map(parse_mode).collect())
            .unwrap_or_default();
    }

    if let Some(options) = value.get("configOptions").and_then(Value::as_array) {
        capabilities.config_options = options.iter().filter_map(parse_config_option).collect();
    }

    if let Some(option) = model_config_option(&capabilities) {
        let models: Vec<AcpModelOption> = option
            .options
            .iter()
            .map(|choice| AcpModelOption {
                value: choice.value.clone(),
                name: choice.name.clone(),
            })
            .collect();
        let current_model_id = option.current_value.clone();
        capabilities.models = models;
        capabilities.current_model_id = current_model_id;
    }

    // 旧式 `models` 契约：configOptions 未提供模型时兜底。
    if let Some(models) = value.get("models") {
        let legacy = parse_legacy_models(models);
        if capabilities.models.is_empty() {
            capabilities.models = legacy.models;
        }
        if capabilities.current_model_id.is_none() {
            capabilities.current_model_id = legacy.current_model_id;
        }
    }

    capabilities
}

fn parse_mode(value: &Value) -> Option<AcpMode> {
    let id = value.get("id").and_then(Value::as_str)?.trim();
    if id.is_empty() {
        return None;
    }
    let name = value
        .get("name")
        .and_then(Value::as_str)
        .filter(|name| !name.trim().is_empty())
        .unwrap_or(id);
    Some(AcpMode {
        id: id.to_string(),
        name: name.to_string(),
    })
}

fn parse_config_option(value: &Value) -> Option<AcpConfigOption> {
    let id = value.get("id").and_then(Value::as_str)?.trim();
    if id.is_empty() {
        return None;
    }
    let name = value
        .get("name")
        .and_then(Value::as_str)
        .filter(|name| !name.trim().is_empty())
        .unwrap_or(id);
    let options = value
        .get("options")
        .and_then(Value::as_array)
        .map(|items| items.iter().filter_map(parse_choice).collect())
        .unwrap_or_default();
    Some(AcpConfigOption {
        id: id.to_string(),
        name: name.to_string(),
        category: value
            .get("category")
            .and_then(Value::as_str)
            .map(str::to_string),
        option_type: value
            .get("type")
            .and_then(Value::as_str)
            .map(str::to_string),
        current_value: value
            .get("currentValue")
            .and_then(Value::as_str)
            .map(str::to_string),
        options,
    })
}

fn parse_choice(value: &Value) -> Option<AcpConfigChoice> {
    let raw = value.get("value").and_then(Value::as_str)?.trim();
    if raw.is_empty() {
        return None;
    }
    let name = value
        .get("name")
        .and_then(Value::as_str)
        .filter(|name| !name.trim().is_empty())
        .unwrap_or(raw);
    Some(AcpConfigChoice {
        value: raw.to_string(),
        name: name.to_string(),
    })
}

fn parse_legacy_models(value: &Value) -> AcpCapabilities {
    let mut capabilities = AcpCapabilities::default();
    if let Some(object) = value.as_object() {
        capabilities.current_model_id = object
            .get("currentModelId")
            .and_then(Value::as_str)
            .map(str::to_string);
        capabilities.models = object
            .get("availableModels")
            .and_then(Value::as_array)
            .map(|items| items.iter().filter_map(parse_legacy_model).collect())
            .unwrap_or_default();
    } else if let Some(items) = value.as_array() {
        capabilities.models = items.iter().filter_map(parse_legacy_model).collect();
    }
    capabilities
}

fn parse_legacy_model(value: &Value) -> Option<AcpModelOption> {
    let raw = ["modelId", "value", "id"]
        .iter()
        .find_map(|key| value.get(*key).and_then(Value::as_str))?
        .trim();
    if raw.is_empty() {
        return None;
    }
    let name = value
        .get("name")
        .and_then(Value::as_str)
        .filter(|name| !name.trim().is_empty())
        .unwrap_or(raw);
    Some(AcpModelOption {
        value: raw.to_string(),
        name: name.to_string(),
    })
}

/// 把 initialize 宣告写入能力快照；判定规则集中在领域层，探测与运行共用。
fn apply_initialize_declaration(
    capabilities: &mut AcpCapabilities,
    load_session: bool,
    native_system_prompt: bool,
    auth_methods: Vec<AcpAuthMethod>,
) {
    capabilities.load_session = load_session;
    capabilities.native_system_prompt = native_system_prompt;
    capabilities.auth_methods = auth_methods;
}

/// SDK 认证方式 → 快照字段；terminal 保留追加参数与 env，agent 只保留展示信息。
fn auth_methods_from(methods: &[AuthMethod]) -> Vec<AcpAuthMethod> {
    methods
        .iter()
        .map(|method| match method {
            AuthMethod::Terminal(terminal) => AcpAuthMethod {
                id: terminal.id.0.to_string(),
                name: terminal.name.clone(),
                kind: AcpAuthMethodKind::Terminal,
                description: terminal.description.clone(),
                args: terminal.args.clone(),
                env: terminal
                    .env
                    .iter()
                    .map(|(key, value)| (key.clone(), value.clone()))
                    .collect(),
                login_command: None,
            },
            _ => AcpAuthMethod {
                id: method.id().0.to_string(),
                name: method.name().to_string(),
                kind: AcpAuthMethodKind::Agent,
                description: method.description().map(str::to_string),
                args: Vec::new(),
                env: BTreeMap::new(),
                login_command: None,
            },
        })
        .collect()
}

/// 认证类探测失败追加可用认证方式；其他失败保持原样。
fn auth_methods_hint(message: String, methods: &[AcpAuthMethod]) -> String {
    if methods.is_empty() || !message.to_lowercase().contains("auth") {
        return message;
    }
    let names = methods
        .iter()
        .map(|method| method.name.as_str())
        .collect::<Vec<_>>()
        .join("、");
    format!("{message}；可用认证方式：{names}")
}

fn model_config_option(capabilities: &AcpCapabilities) -> Option<&AcpConfigOption> {
    capabilities.model_option()
}

/// 语义模式组：不同 agent 对同一权限意图使用不同 id（Kimi `yolo`、
/// Claude `bypassPermissions`、Codex `full-access`），按组匹配。
const PLAN_MODES: &[&str] = &["plan", "architect", "ask", "read-only"];
const AUTO_MODES: &[&str] = &["auto", "acceptedits", "accept_edits", "code", "default"];
const FULL_MODES: &[&str] = &[
    "yolo",
    "bypasspermissions",
    "bypass_permissions",
    "full-access",
    "full_access",
    "fullaccess",
    "code",
    "default",
];

/// 纯函数：把请求的 mode 解析为 agent 实际宣告的 id。
///
/// 先精确匹配 id（大小写不敏感），再按语义组匹配 id 或显示名；这样显式
/// 旧值 `full-access` 在 Kimi 上会落到 `yolo`，不再产生误导性回退警告。
fn resolve_declared_mode(requested: &str, capabilities: &AcpCapabilities) -> Option<String> {
    let key = requested.trim().to_lowercase();
    if key.is_empty() {
        return None;
    }
    if let Some(found) = capabilities
        .modes
        .iter()
        .find(|mode| mode.id.to_lowercase() == key)
    {
        return Some(found.id.clone());
    }

    let group: &[&str] = match key.as_str() {
        "plan" | "architect" | "ask" | "read-only" | "readonly" | "read_only" => PLAN_MODES,
        "auto" | "acceptedits" | "accept_edits" | "accept-edits" | "code" | "default" => AUTO_MODES,
        "yolo" | "full-access" | "full_access" | "fullaccess" | "bypasspermissions"
        | "bypass_permissions" | "bypass-permissions" | "dontask" | "dont_ask" | "dont-ask" => {
            FULL_MODES
        }
        _ => return None,
    };

    for candidate in group {
        if let Some(found) = capabilities.modes.iter().find(|mode| {
            let id = mode.id.to_lowercase();
            let name = mode.name.to_lowercase();
            id == *candidate || name == *candidate || name.contains(candidate)
        }) {
            return Some(found.id.clone());
        }
    }
    None
}

/// 房间权限模式 → agent 宣告的模式 id；只从 availableModes 中选择。
fn map_permission_mode(mode: RoomPermissionMode, capabilities: &AcpCapabilities) -> Option<String> {
    let requested = match mode {
        RoomPermissionMode::Plan => "plan",
        RoomPermissionMode::Auto => "auto",
        RoomPermissionMode::Full => "full-access",
    };
    resolve_declared_mode(requested, capabilities)
}

/// 应用会话模式与思考等级偏好；任何协议错误只发 Status，不影响后续 prompt。
///
/// 会话模式三级优先链：智能体显式会话模式（`model_config.sessionMode`）>
/// 旧 `reasoningLevel` 命中 modes（兼容已存智能体）> 房间权限模式映射。
/// 思考等级独立下发：`reasoningLevel` 不被会话模式链消费时，若命中思考类
/// configOption（category 或 id 不区分大小写含 think/reason）的候选值，
/// 经 set_config_option 下发；agent 未宣告思考选项时静默跳过。
async fn apply_session_preferences(
    input: &RunInput,
    session_id: &str,
    capabilities: &AcpCapabilities,
    connection: &ConnectionTo<Agent>,
    sender: &mpsc::Sender<AppResult<RunEvent>>,
    model_override: Option<&str>,
    model_via_env: bool,
    model_from_bridge: bool,
) -> Result<(), SdkError> {
    let config = input.config.as_ref();
    let session_mode = config
        .and_then(|config| config.get("sessionMode"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty());
    let reasoning_level = config
        .and_then(|config| config.get("reasoningLevel"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty());

    // ---- 会话模式链：决定 mode_from_config，进而决定是否走房间权限映射。
    let mut mode_from_config = false;
    // sessionMode 命中过 modes 时，旧 reasoningLevel 兼容链必须跳过（互斥优先链）。
    let mut session_mode_applied = false;
    if let Some(requested) = session_mode {
        if let Some(resolved) = resolve_declared_mode(requested, capabilities) {
            if capabilities.current_mode_id.as_deref() != Some(resolved.as_str()) {
                let result = connection
                    .send_request(SetSessionModeRequest::new(
                        SessionId::from(session_id.to_string()),
                        SessionModeId::new(resolved),
                    ))
                    .block_task()
                    .await;
                if let Err(error) = result {
                    send_event(
                        sender,
                        RunEvent::Status(format!("设置 ACP 会话模式失败：{}", error.message)),
                    )
                    .await
                    .map_err(sdk_internal)?;
                }
            }
            mode_from_config = true;
            session_mode_applied = true;
        } else {
            // 未宣告：仅此处提示；命中时不得产生误导性 Status。
            send_event(
                sender,
                RunEvent::Status(format!(
                    "ACP agent 未宣告会话模式「{requested}」，沿用房间权限模式映射"
                )),
            )
            .await
            .map_err(sdk_internal)?;
        }
    }
    // 旧数据兼容：reasoningLevel 存的是 mode id（sessionMode 之前的契约）；
    // 仅当 sessionMode 未命中时才尝试，避免双 set_mode 相互覆盖。
    if !session_mode_applied {
        if let Some(requested) = reasoning_level {
            if let Some(resolved) = resolve_declared_mode(requested, capabilities) {
                if capabilities.current_mode_id.as_deref() != Some(resolved.as_str()) {
                    let result = connection
                        .send_request(SetSessionModeRequest::new(
                            SessionId::from(session_id.to_string()),
                            SessionModeId::new(resolved),
                        ))
                        .block_task()
                        .await;
                    if let Err(error) = result {
                        send_event(
                            sender,
                            RunEvent::Status(format!("设置 ACP 模式失败：{}", error.message)),
                        )
                        .await
                        .map_err(sdk_internal)?;
                    }
                }
                mode_from_config = true;
            } else {
                // 未命中 modes：仅当也不命中思考选项候选值时才提示（既有文案保持不变），
                // 否则思考链会成功下发而 Status 却说「未宣告」，与拆分语义相悖。
                let hits_thinking = reasoning_config_option(capabilities).is_some_and(|option| {
                    option
                        .options
                        .iter()
                        .any(|choice| choice.value == requested)
                });
                if !hits_thinking {
                    send_event(
                        sender,
                        RunEvent::Status(format!(
                            "ACP agent 未宣告模式「{requested}」，沿用房间权限模式映射"
                        )),
                    )
                    .await
                    .map_err(sdk_internal)?;
                }
            }
        }
    }

    if !mode_from_config {
        apply_permission_mode_mapping(input, session_id, capabilities, connection, sender).await?;
    }

    // ---- 思考等级链（独立于会话模式链）：reasoningLevel 未被当作 mode 消费时，
    // 尝试思考类 configOption；未宣告或未命中时不再重复提示。
    if let Some(requested) = reasoning_level {
        let consumed_as_mode = capabilities.modes.iter().any(|mode| mode.id == requested);
        if !consumed_as_mode {
            if let Some(option) = reasoning_config_option(capabilities) {
                if option
                    .options
                    .iter()
                    .any(|choice| choice.value == requested)
                {
                    if option.current_value.as_deref() != Some(requested) {
                        let result = connection
                            .send_request(SetSessionConfigOptionRequest::new(
                                SessionId::from(session_id.to_string()),
                                SessionConfigId::new(option.id.clone()),
                                SessionConfigOptionValue::from(requested),
                            ))
                            .block_task()
                            .await;
                        if let Err(error) = result {
                            send_event(
                                sender,
                                RunEvent::Status(format!(
                                    "设置 ACP 思考等级失败：{}",
                                    error.message
                                )),
                            )
                            .await
                            .map_err(sdk_internal)?;
                        }
                    }
                }
            }
        }
    }

    if model_via_env {
        // Claude 桥接通过 ANTHROPIC_MODEL 注入模型，agent 宣告的是自身别名；
        // 协议层协商必然「未宣告」，跳过以避免误导提示。
        return Ok(());
    }

    apply_model_preference(
        input,
        session_id,
        capabilities,
        connection,
        sender,
        model_override,
        model_from_bridge,
    )
    .await
}

/// 识别 agent 宣告的思考类配置项；规则在领域层，与前端保持一致。
fn reasoning_config_option(capabilities: &AcpCapabilities) -> Option<&AcpConfigOption> {
    capabilities.reasoning_option()
}

/// 房间权限模式 → agent 宣告模式的映射应用；未命中时只提示不改模式。
async fn apply_permission_mode_mapping(
    input: &RunInput,
    session_id: &str,
    capabilities: &AcpCapabilities,
    connection: &ConnectionTo<Agent>,
    sender: &mpsc::Sender<AppResult<RunEvent>>,
) -> Result<(), SdkError> {
    if let Some(mode) = input.permission_mode {
        match map_permission_mode(mode, capabilities) {
            Some(target) if capabilities.current_mode_id.as_deref() != Some(target.as_str()) => {
                let result = connection
                    .send_request(SetSessionModeRequest::new(
                        SessionId::from(session_id.to_string()),
                        SessionModeId::new(target),
                    ))
                    .block_task()
                    .await;
                if let Err(error) = result {
                    send_event(
                        sender,
                        RunEvent::Status(format!("设置 ACP 权限模式失败：{}", error.message)),
                    )
                    .await
                    .map_err(sdk_internal)?;
                }
            }
            Some(_) => {}
            None => {
                send_event(
                    sender,
                    RunEvent::Status(format!(
                        "ACP agent 未宣告与「{}」匹配的权限模式，沿用 agent 默认模式",
                        mode.as_str()
                    )),
                )
                .await
                .map_err(sdk_internal)?;
            }
        }
    }

    Ok(())
}

/// 纯函数：把请求的模型解析为 agent 实际宣告的 value。
///
/// 供应商模型常以裸 id 保存，而 agent 可能宣告成 `provider/model`；显示名
/// 也可能与 id 相同。三者都接受，避免把已注册的模型误判为「未宣告」。
fn resolve_declared_model<'a>(
    requested: &str,
    capabilities: &'a AcpCapabilities,
) -> Option<&'a str> {
    let requested = requested.trim();
    if requested.is_empty() {
        return None;
    }
    capabilities
        .models
        .iter()
        .find(|model| model.value == requested)
        .or_else(|| {
            capabilities
                .models
                .iter()
                .find(|model| model.name.eq_ignore_ascii_case(requested))
        })
        .or_else(|| {
            let suffix = format!("/{requested}");
            capabilities
                .models
                .iter()
                .find(|model| model.value.ends_with(&suffix))
        })
        .map(|model| model.value.as_str())
}

/// 应用智能体的模型偏好：新式 configOptions 走 set_config_option，
/// 旧式 models 走 set_model；未宣告时只提示。
async fn apply_model_preference(
    input: &RunInput,
    session_id: &str,
    capabilities: &AcpCapabilities,
    connection: &ConnectionTo<Agent>,
    sender: &mpsc::Sender<AppResult<RunEvent>>,
    model_override: Option<&str>,
    model_from_bridge: bool,
) -> Result<(), SdkError> {
    let requested = model_override
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .or_else(|| {
            input
                .config
                .as_ref()
                .and_then(|config| config.get("model"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_string)
        });
    let Some(requested) = requested else {
        return Ok(());
    };
    let resolved = resolve_declared_model(&requested, capabilities)
        .map(str::to_string)
        .unwrap_or_else(|| requested.clone());

    if let Some(option) = model_config_option(capabilities) {
        if !option.options.iter().any(|choice| choice.value == resolved) {
            // 桥接供应商模型经 Moon 注入的隔离配置生效，agent 宣告列表不含
            // 它属预期；提示只会误导，静默沿用即可。
            if !model_from_bridge {
                send_event(
                    sender,
                    RunEvent::Status(format!(
                        "ACP agent 未宣告模型「{requested}」，沿用 agent 默认模型"
                    )),
                )
                .await
                .map_err(sdk_internal)?;
            }
        } else if option.current_value.as_deref() != Some(resolved.as_str()) {
            let result = connection
                .send_request(SetSessionConfigOptionRequest::new(
                    SessionId::from(session_id.to_string()),
                    SessionConfigId::new(option.id.clone()),
                    SessionConfigOptionValue::from(resolved.as_str()),
                ))
                .block_task()
                .await;
            if let Err(error) = result {
                send_event(
                    sender,
                    RunEvent::Status(format!("设置 ACP 模型失败：{}", error.message)),
                )
                .await
                .map_err(sdk_internal)?;
            }
        }
    } else if capabilities
        .models
        .iter()
        .any(|model| model.value == resolved)
    {
        // 旧式 models 没有 configOptions，使用 ACP 早期的 set_model 请求。
        // 官方 SDK 未建模该方法，走 SDK 的 raw 消息通道保持既有行为。
        if capabilities.current_model_id.as_deref() != Some(resolved.as_str()) {
            let message = UntypedMessage::new(
                "session/set_model",
                json!({ "sessionId": session_id, "modelId": resolved }),
            )?;
            let result = connection.send_request(message).block_task().await;
            if let Err(error) = result {
                send_event(
                    sender,
                    RunEvent::Status(format!("设置 ACP 模型失败：{}", error.message)),
                )
                .await
                .map_err(sdk_internal)?;
            }
        }
    } else {
        // 桥接模型不要求 agent 宣告：注入配置里模型已可用。
        if !model_from_bridge {
            send_event(
                sender,
                RunEvent::Status(format!(
                    "ACP agent 未宣告模型「{requested}」，沿用 agent 默认模型"
                )),
            )
            .await
            .map_err(sdk_internal)?;
        }
    }

    Ok(())
}

/// 把 SDK 的会话更新映射为 RunEvent；无法识别的 update 忽略。
fn map_update(update: SessionUpdate) -> Option<RunEvent> {
    match update {
        SessionUpdate::AgentMessageChunk(chunk) => {
            let text = content_block_text(&chunk.content)?;
            (!text.is_empty()).then(|| RunEvent::TextDelta(text.to_string()))
        }
        SessionUpdate::AgentThoughtChunk(chunk) => {
            let text = content_block_text(&chunk.content)?;
            (!text.is_empty()).then(|| RunEvent::Reasoning(text.to_string()))
        }
        SessionUpdate::ToolCall(call) => {
            // Kimi 等 agent 只发 title（description ?? 工具名），可选的 name 更接近工具身份。
            let name = call
                .name
                .as_deref()
                .map(str::trim)
                .filter(|name| !name.is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| call.title.clone());
            let kind = serde_json::to_value(&call.kind).unwrap_or(Value::Null);
            let status = serde_json::to_value(&call.status).unwrap_or(Value::Null);
            let mut input = match call.raw_input.clone() {
                Some(Value::Object(map)) => Value::Object(map),
                Some(other) => json!({ "kind": kind, "status": status, "args": other }),
                None => json!({ "kind": kind, "status": status }),
            };
            if let Value::Object(map) = &mut input {
                map.entry("kind").or_insert(kind);
                map.entry("status").or_insert(status);
            }
            Some(RunEvent::ToolStart {
                tool_call_id: call.tool_call_id.to_string(),
                name,
                input,
            })
        }
        SessionUpdate::ToolCallUpdate(update) => {
            let status = update.fields.status?;
            let finished = matches!(status, ToolCallStatus::Completed | ToolCallStatus::Failed);
            finished.then(|| {
                let detail = tool_update_detail(
                    update.fields.content.as_deref(),
                    update.fields.raw_output.as_ref(),
                )
                .unwrap_or_else(|| tool_call_status_text(status).to_string());
                RunEvent::ToolEnd {
                    tool_call_id: Some(update.tool_call_id.to_string()),
                    name: update.fields.title,
                    ok: status == ToolCallStatus::Completed,
                    detail,
                }
            })
        }
        SessionUpdate::UsageUpdate(usage) => Some(RunEvent::Usage {
            token_count: i64::try_from(usage.used).ok(),
            context_size: i64::try_from(usage.size).ok(),
            tool_call_count: None,
            duration_ms: None,
        }),
        _ => None,
    }
}

/// 工具终态可读明细：优先 content 的文本块与 diff 路径，其次 raw_output，
/// 都没有时返回 None 交由调用方回退状态词。
fn tool_update_detail(
    content: Option<&[ToolCallContent]>,
    raw_output: Option<&Value>,
) -> Option<String> {
    if let Some(content) = content {
        let mut parts: Vec<String> = Vec::new();
        for item in content {
            match item {
                ToolCallContent::Content(block) => {
                    if let ContentBlock::Text(text) = &block.content {
                        let text = text.text.trim();
                        if !text.is_empty() {
                            parts.push(text.to_string());
                        }
                    }
                }
                ToolCallContent::Diff(diff) => {
                    let path = diff.path.to_string_lossy();
                    let path = path.trim();
                    if !path.is_empty() {
                        parts.push(format!("修改 {path}"));
                    }
                }
                _ => {}
            }
        }
        if !parts.is_empty() {
            return Some(parts.join("\n"));
        }
    }
    let raw = raw_output?;
    let text = match raw {
        Value::String(text) => text.trim().to_string(),
        Value::Null => String::new(),
        other => serde_json::to_string(other).unwrap_or_default(),
    };
    (!text.is_empty()).then_some(text)
}

/// 提取文本内容块；只认 `{ type: "text", text }`。
fn content_block_text(content: &ContentBlock) -> Option<&str> {
    match content {
        ContentBlock::Text(text) => {
            let text = text.text.as_str();
            (!text.is_empty()).then_some(text)
        }
        _ => None,
    }
}

/// `StopReason` 的线上字符串；SDK 未提供字符串助手，按 serde 命名对齐。
fn stop_reason_text(reason: StopReason) -> &'static str {
    match reason {
        StopReason::EndTurn => "end_turn",
        StopReason::MaxTokens => "max_tokens",
        StopReason::MaxTurnRequests => "max_turn_requests",
        StopReason::Refusal => "refusal",
        StopReason::Cancelled => "cancelled",
        // `#[non_exhaustive]`：未来版本新增的停止原因按未知处理。
        _ => "unknown",
    }
}

fn tool_call_status_text(status: ToolCallStatus) -> &'static str {
    match status {
        ToolCallStatus::Pending => "pending",
        ToolCallStatus::InProgress => "in_progress",
        ToolCallStatus::Completed => "completed",
        ToolCallStatus::Failed => "failed",
        _ => "unknown",
    }
}

/// 协议失败包装：保留既有中文前缀文案，底层 agent 消息原样拼接。
fn protocol_error(context: &str, error: SdkError) -> SdkError {
    SdkError::new(
        ErrorCode::INTERNAL_ERROR,
        format!("{context}：{}", error.message),
    )
}

/// 权限请求应答：`plan` 拒绝、`full` 允许、`auto` 交人工；其余保持自动允许。
async fn acp_permission_outcome(
    request: &RequestPermissionRequest,
    mode: Option<RoomPermissionMode>,
    interactions: Option<&dyn InteractionBroker>,
    clock: &super::RunClock,
    sender: &mpsc::Sender<AppResult<RunEvent>>,
) -> AppResult<RequestPermissionOutcome> {
    let allow = request.options.iter().find(|option| {
        matches!(
            option.kind,
            PermissionOptionKind::AllowOnce | PermissionOptionKind::AllowAlways
        )
    });
    let reject = request.options.iter().find(|option| {
        matches!(
            option.kind,
            PermissionOptionKind::RejectOnce | PermissionOptionKind::RejectAlways
        )
    });
    match mode {
        Some(RoomPermissionMode::Plan) => Ok(reject
            .map(selected_outcome)
            .unwrap_or(RequestPermissionOutcome::Cancelled)),
        Some(RoomPermissionMode::Full) => Ok(allow
            .map(selected_outcome)
            .unwrap_or(RequestPermissionOutcome::Cancelled)),
        Some(RoomPermissionMode::Auto) => match interactions {
            Some(broker) => ask_acp_permission(request, broker, clock, sender).await,
            None => Ok(allow
                .map(selected_outcome)
                .unwrap_or(RequestPermissionOutcome::Cancelled)),
        },
        None => Ok(allow
            .map(selected_outcome)
            .unwrap_or(RequestPermissionOutcome::Cancelled)),
    }
}

fn selected_outcome(option: &PermissionOption) -> RequestPermissionOutcome {
    RequestPermissionOutcome::Selected(SelectedPermissionOutcome::new(option.option_id.clone()))
}

async fn ask_acp_permission(
    request: &RequestPermissionRequest,
    broker: &dyn InteractionBroker,
    clock: &super::RunClock,
    sender: &mpsc::Sender<AppResult<RunEvent>>,
) -> AppResult<RequestPermissionOutcome> {
    let fields = &request.tool_call.fields;
    let tool = fields
        .name
        .as_deref()
        .or(fields.title.as_deref())
        .unwrap_or("工具");
    let input = fields.raw_input.clone().unwrap_or(Value::Null);
    let detail = format!(
        "工具：{tool}\n输入：{}",
        super::truncate_text(&serde_json::to_string(&input).unwrap_or_default(), 2000)
    );
    let interaction = InteractionRequest {
        id: request.tool_call.tool_call_id.0.to_string(),
        kind: InteractionKind::Permission,
        title: format!("{tool} 请求授权"),
        detail: Some(detail),
        options: request
            .options
            .iter()
            .map(|option| InteractionOption {
                id: option.option_id.0.to_string(),
                label: option.name.clone(),
                description: None,
                kind: permission_kind_str(&option.kind).to_string(),
            })
            .collect(),
        expires_at: default_expires_at(),
    };

    send_event(
        sender,
        RunEvent::InteractionRequested {
            request: interaction.clone(),
        },
    )
    .await?;
    let decision = {
        let _pause = clock.pause();
        broker
            .request(interaction.clone())
            .await
            .unwrap_or(InteractionDecision::Declined)
    };
    send_event(
        sender,
        RunEvent::InteractionResolved {
            interaction_id: interaction.id.clone(),
            decision: decision.clone(),
        },
    )
    .await?;

    Ok(match decision {
        InteractionDecision::Selected { option_id } => request
            .options
            .iter()
            .find(|option| option.option_id.0.as_ref() == option_id.as_str())
            .map(selected_outcome)
            .unwrap_or(RequestPermissionOutcome::Cancelled),
        InteractionDecision::Cancelled
        | InteractionDecision::Declined
        | InteractionDecision::Answered { .. } => RequestPermissionOutcome::Cancelled,
    })
}

fn permission_kind_str(kind: &PermissionOptionKind) -> &'static str {
    match kind {
        PermissionOptionKind::AllowOnce => "allow_once",
        PermissionOptionKind::AllowAlways => "allow_always",
        PermissionOptionKind::RejectOnce => "reject_once",
        PermissionOptionKind::RejectAlways => "reject_always",
        // SDK 标记 non_exhaustive：未知类别保持拒绝语义，前端按普通选项展示。
        _ => "other",
    }
}

/// 事件通道关闭等本地失败 → SDK 错误（保留 Moon 文案）。
fn sdk_internal(error: AppError) -> SdkError {
    SdkError::new(ErrorCode::INTERNAL_ERROR, error.message)
}

async fn read_workspace_file(scope: &WorkspaceScope, raw: &str) -> AppResult<String> {
    let path = scope.ensure_allowed(raw)?;
    tokio::fs::read_to_string(&path)
        .await
        .map_err(|error| AppError::harness_run_failed(format!("读取工作区文件失败：{error}")))
}

async fn write_workspace_file(scope: &WorkspaceScope, raw: &str, content: &str) -> AppResult<()> {
    let path = scope.ensure_allowed(raw)?;
    // 新文件的父目录可能尚不存在；路径已通过白名单校验，这里补齐目录。
    if let Some(parent) = path.parent() {
        tokio::fs::create_dir_all(parent)
            .await
            .map_err(|error| AppError::harness_run_failed(format!("创建写入目录失败：{error}")))?;
    }
    tokio::fs::write(&path, content)
        .await
        .map_err(|error| AppError::harness_run_failed(format!("写入工作区文件失败：{error}")))
}

/// 工作区路径白名单：工作目录 + 附加目录，全部按真实路径解析后前缀匹配。
struct WorkspaceScope {
    roots: Vec<PathBuf>,
}

impl WorkspaceScope {
    fn new(workspace_dir: &str, additional_directories: &[String]) -> Self {
        let mut roots = vec![PathBuf::from(workspace_dir)];
        for directory in additional_directories {
            if !directory.trim().is_empty() {
                roots.push(PathBuf::from(directory));
            }
        }
        Self { roots }
    }

    /// 校验路径并返回可直接使用的绝对路径。
    ///
    /// - 已存在的路径：`canonicalize` 解析符号链接与真实大小写后必须落在
    ///   白名单内（符号链接指向白名单外会被拒绝）；
    /// - 不存在的路径（写入新文件）：从最深已存在祖先的 canonical 形式
    ///   拼回**完整剩余后缀**（中间目录不丢失），任何一层出现悬空符号
    ///   链接都直接拒绝。
    fn ensure_allowed(&self, raw: &str) -> AppResult<PathBuf> {
        let candidate = PathBuf::from(raw);
        if !candidate.is_absolute() {
            return Err(AppError::harness_run_failed("ACP 文件请求必须使用绝对路径"));
        }

        if let Ok(resolved) = candidate.canonicalize() {
            self.ensure_within(&resolved, raw)?;
            return Ok(resolved);
        }

        // 路径不存在：逐级回退。symlink_metadata 成功说明该前缀真实存在
        // 但无法 canonicalize（悬空符号链接或权限问题），直接拒绝。
        let mut missing: Vec<std::ffi::OsString> = Vec::new();
        let mut ancestor = candidate.clone();
        loop {
            if let Ok(base) = ancestor.canonicalize() {
                self.ensure_within(&base, raw)?;
                missing.reverse();
                let mut resolved = base;
                for part in missing {
                    resolved = resolved.join(part);
                }
                return Ok(resolved);
            }
            if std::fs::symlink_metadata(&ancestor).is_ok() {
                return Err(AppError::harness_run_failed(format!(
                    "路径包含符号链接或无法解析，超出工作区白名单：{raw}"
                )));
            }
            match ancestor.file_name() {
                Some(name) => missing.push(name.to_os_string()),
                None => {
                    return Err(AppError::harness_run_failed(format!(
                        "路径超出工作区白名单：{raw}"
                    )))
                }
            }
            if !ancestor.pop() || ancestor.as_os_str().is_empty() {
                return Err(AppError::harness_run_failed(format!(
                    "路径超出工作区白名单：{raw}"
                )));
            }
        }
    }

    /// canonical 形式必须落在某个白名单根内。
    fn ensure_within(&self, resolved: &std::path::Path, raw: &str) -> AppResult<()> {
        for root in &self.roots {
            let Ok(root) = root.canonicalize() else {
                continue;
            };
            if resolved.starts_with(&root) {
                return Ok(());
            }
        }
        Err(AppError::harness_run_failed(format!(
            "路径超出工作区白名单：{raw}"
        )))
    }
}

/// 收尾策略：Unix 按进程组 killpg、Windows 按树 taskkill，再兜底 kill。
async fn terminate_process_tree(child: &mut Child) {
    crate::process::terminate_tree(child).await;
}

/// 发送一条 RunEvent；下游关闭时静默结束。
async fn send_event(sender: &mpsc::Sender<AppResult<RunEvent>>, event: RunEvent) -> AppResult<()> {
    sender
        .send(Ok(event))
        .await
        .map_err(|_| AppError::harness_run_failed("运行事件通道已关闭"))
}
#[cfg(test)]
mod tests {
    use super::*;

    fn capabilities_with_modes(ids: &[(&str, &str)]) -> AcpCapabilities {
        AcpCapabilities {
            modes: ids
                .iter()
                .map(|(id, name)| AcpMode {
                    id: (*id).to_string(),
                    name: (*name).to_string(),
                })
                .collect(),
            current_mode_id: ids.first().map(|(id, _)| (*id).to_string()),
            ..AcpCapabilities::default()
        }
    }

    #[test]
    fn parse_capabilities_reads_modes_and_model_config() {
        let capabilities = parse_capabilities(&json!({
            "sessionId": "sess-1",
            "modes": {
                "currentModeId": "default",
                "availableModes": [
                    { "id": "default", "name": "Default" },
                    { "id": "plan", "name": "Plan" },
                ],
            },
            "configOptions": [
                {
                    "id": "model",
                    "name": "Model",
                    "category": "model",
                    "type": "select",
                    "currentValue": "m1",
                    "options": [
                        { "value": "m1", "name": "Model 1" },
                        { "value": "m2", "name": "Model 2" },
                    ],
                },
                {
                    "id": "approval",
                    "name": "Approval",
                    "type": "select",
                    "options": [{ "value": "always", "name": "Always" }],
                },
            ],
        }));

        assert_eq!(capabilities.current_mode_id.as_deref(), Some("default"));
        assert_eq!(capabilities.modes.len(), 2);
        assert_eq!(capabilities.current_model_id.as_deref(), Some("m1"));
        assert_eq!(capabilities.models.len(), 2);
        assert_eq!(capabilities.models[1].value, "m2");
        assert_eq!(capabilities.config_options.len(), 2);
        assert_eq!(capabilities.config_options[1].id, "approval");
    }

    #[test]
    fn parse_capabilities_tolerates_malformed_shapes() {
        let capabilities = parse_capabilities(&json!({
            "modes": "not-an-object",
            "configOptions": [{ "id": 1 }, "bad"],
            "models": 42,
        }));
        assert_eq!(capabilities, AcpCapabilities::default());
    }

    #[test]
    fn parse_capabilities_falls_back_to_legacy_models() {
        let capabilities = parse_capabilities(&json!({
            "models": {
                "currentModelId": "m2",
                "availableModels": [
                    { "modelId": "m1", "name": "Model 1" },
                    { "modelId": "m2" },
                ],
            },
        }));
        assert_eq!(capabilities.current_model_id.as_deref(), Some("m2"));
        assert_eq!(capabilities.models.len(), 2);
        assert_eq!(capabilities.models[1].name, "m2");
    }

    #[test]
    fn parse_capabilities_prefers_config_options_over_legacy_models() {
        let capabilities = parse_capabilities(&json!({
            "configOptions": [{
                "id": "model",
                "category": "model",
                "currentValue": "new",
                "options": [{ "value": "new", "name": "New" }],
            }],
            "models": {
                "currentModelId": "old",
                "availableModels": [{ "modelId": "old" }],
            },
        }));
        assert_eq!(capabilities.current_model_id.as_deref(), Some("new"));
        assert_eq!(capabilities.models[0].value, "new");
    }

    #[test]
    fn map_permission_mode_uses_declared_modes_only() {
        let capabilities = capabilities_with_modes(&[
            ("default", "Default"),
            ("acceptEdits", "Accept Edits"),
            ("plan", "Plan"),
            ("bypassPermissions", "Bypass"),
        ]);
        assert_eq!(
            map_permission_mode(RoomPermissionMode::Plan, &capabilities).as_deref(),
            Some("plan")
        );
        assert_eq!(
            map_permission_mode(RoomPermissionMode::Auto, &capabilities).as_deref(),
            Some("acceptEdits")
        );
        assert_eq!(
            map_permission_mode(RoomPermissionMode::Full, &capabilities).as_deref(),
            Some("bypassPermissions")
        );

        let only_default = capabilities_with_modes(&[("default", "Default")]);
        assert_eq!(
            map_permission_mode(RoomPermissionMode::Plan, &only_default),
            None
        );
        assert_eq!(
            map_permission_mode(RoomPermissionMode::Auto, &only_default).as_deref(),
            Some("default")
        );
        assert_eq!(
            map_permission_mode(RoomPermissionMode::Full, &only_default).as_deref(),
            Some("default")
        );

        assert_eq!(
            map_permission_mode(RoomPermissionMode::Plan, &AcpCapabilities::default()),
            None
        );
    }

    #[test]
    fn map_permission_mode_matches_names_case_insensitively() {
        let capabilities = capabilities_with_modes(&[("1", "Architect"), ("2", "Ask Agent")]);
        assert_eq!(
            map_permission_mode(RoomPermissionMode::Plan, &capabilities).as_deref(),
            Some("1")
        );

        let ask_only = capabilities_with_modes(&[("2", "Ask Agent")]);
        assert_eq!(
            map_permission_mode(RoomPermissionMode::Plan, &ask_only).as_deref(),
            Some("2")
        );
    }

    #[test]
    fn mode_aliases_follow_each_agent_vocabulary() {
        let kimi = capabilities_with_modes(&[
            ("default", "Default"),
            ("plan", "Plan"),
            ("auto", "Auto"),
            ("yolo", "YOLO"),
        ]);
        assert_eq!(
            map_permission_mode(RoomPermissionMode::Auto, &kimi).as_deref(),
            Some("auto")
        );
        assert_eq!(
            map_permission_mode(RoomPermissionMode::Full, &kimi).as_deref(),
            Some("yolo")
        );
        // 旧智能体显式保存 full-access，必须落到 Kimi 的 yolo。
        assert_eq!(
            resolve_declared_mode("full-access", &kimi).as_deref(),
            Some("yolo")
        );

        let codex = capabilities_with_modes(&[
            ("read-only", "Read Only"),
            ("auto", "Default"),
            ("full-access", "Full Access"),
        ]);
        assert_eq!(
            map_permission_mode(RoomPermissionMode::Plan, &codex).as_deref(),
            Some("read-only")
        );
        assert_eq!(
            map_permission_mode(RoomPermissionMode::Full, &codex).as_deref(),
            Some("full-access")
        );

        let claude = capabilities_with_modes(&[
            ("default", "Default"),
            ("acceptEdits", "Accept Edits"),
            ("plan", "Plan Mode"),
            ("bypassPermissions", "Bypass Permissions"),
        ]);
        assert_eq!(
            map_permission_mode(RoomPermissionMode::Auto, &claude).as_deref(),
            Some("acceptEdits")
        );
        assert_eq!(
            map_permission_mode(RoomPermissionMode::Full, &claude).as_deref(),
            Some("bypassPermissions")
        );
        assert_eq!(
            resolve_declared_mode("default", &claude).as_deref(),
            Some("default")
        );
    }

    #[test]
    fn declared_model_aliases_qualified_values_and_display_names() {
        let capabilities = AcpCapabilities {
            models: vec![
                AcpModelOption {
                    value: "moon-7/deepseek-v4.1-flash".to_string(),
                    name: "DeepSeek V4.1 Flash".to_string(),
                },
                AcpModelOption {
                    value: "gpt-5.5".to_string(),
                    name: "GPT-5.5".to_string(),
                },
            ],
            ..AcpCapabilities::default()
        };
        assert_eq!(
            resolve_declared_model("deepseek-v4.1-flash", &capabilities),
            Some("moon-7/deepseek-v4.1-flash")
        );
        assert_eq!(
            resolve_declared_model("DeepSeek V4.1 Flash", &capabilities),
            Some("moon-7/deepseek-v4.1-flash")
        );
        assert_eq!(
            resolve_declared_model("gpt-5.5", &capabilities),
            Some("gpt-5.5")
        );
        assert_eq!(resolve_declared_model("unknown-model", &capabilities), None);
    }

    #[test]
    fn auth_methods_from_maps_sdk_declarations() {
        let methods: Vec<AuthMethod> = serde_json::from_value(json!([
            { "id": "oauth-personal", "name": "Log in with Google" },
            { "id": "gemini-api-key", "name": "Gemini API key" },
            {
                "type": "terminal",
                "id": "qodercli-login",
                "name": "Use qodercli login",
                "description": "Run qodercli login first.",
                "args": ["login"],
                "env": { "AUTH_MODE": "browser" }
            }
        ]))
        .expect("认证方式 JSON 应可解析");

        let mapped = auth_methods_from(&methods);

        assert_eq!(mapped.len(), 3);
        assert_eq!(mapped[0].id, "oauth-personal");
        assert_eq!(mapped[0].kind, AcpAuthMethodKind::Agent);
        assert_eq!(mapped[0].description, None);
        assert_eq!(mapped[1].name, "Gemini API key");
        assert_eq!(mapped[2].kind, AcpAuthMethodKind::Terminal);
        assert_eq!(mapped[2].description.as_deref(), Some("Run qodercli login first."));
        assert_eq!(mapped[2].args, vec!["login".to_string()]);
        assert_eq!(mapped[2].env.get("AUTH_MODE").map(String::as_str), Some("browser"));
    }

    #[test]
    fn apply_initialize_declaration_writes_auth_methods() {
        let mut capabilities = AcpCapabilities::default();

        apply_initialize_declaration(
            &mut capabilities,
            true,
            false,
            vec![AcpAuthMethod {
                id: "gemini-api-key".to_string(),
                name: "Gemini API key".to_string(),
                ..Default::default()
            }],
        );

        assert!(capabilities.load_session);
        assert!(!capabilities.native_system_prompt);
        assert_eq!(capabilities.auth_methods.len(), 1);
        assert_eq!(capabilities.auth_methods[0].id, "gemini-api-key");
    }

    #[test]
    fn auth_methods_hint_only_for_auth_failures() {
        let methods = vec![AcpAuthMethod {
            id: "gemini-api-key".to_string(),
            name: "Gemini API key".to_string(),
            ..Default::default()
        }];

        assert_eq!(
            auth_methods_hint(
                "创建 ACP 探测会话失败：Authentication required".to_string(),
                &methods
            ),
            "创建 ACP 探测会话失败：Authentication required；可用认证方式：Gemini API key"
        );
        assert_eq!(
            auth_methods_hint(
                "创建 ACP 探测会话失败：Incoming transport closed".to_string(),
                &methods
            ),
            "创建 ACP 探测会话失败：Incoming transport closed"
        );
        assert_eq!(
            auth_methods_hint("AUTH required".to_string(), &[]),
            "AUTH required"
        );
    }

    #[test]
    fn tool_call_mapping_merges_raw_input_and_prefers_name() {
        use agent_client_protocol::v1::schema::{ToolCall, ToolCallId, ToolKind};

        let update = SessionUpdate::ToolCall(
            ToolCall::new(ToolCallId::new("call-1"), "列出文件")
                .name("Bash")
                .kind(ToolKind::Execute)
                .status(ToolCallStatus::InProgress)
                .raw_input(json!({ "command": "du -sh /tmp" })),
        );
        let Some(RunEvent::ToolStart {
            tool_call_id,
            name,
            input,
        }) = map_update(update)
        else {
            panic!("应映射为 ToolStart");
        };
        assert_eq!(tool_call_id, "call-1");
        assert_eq!(name, "Bash");
        assert_eq!(input["command"], "du -sh /tmp");
        assert_eq!(input["kind"], "execute");
        assert_eq!(input["status"], "in_progress");

        // Kimi 只发 title 与 rawInput：名称回退 title，参数保留。
        let kimi = SessionUpdate::ToolCall(
            ToolCall::new(ToolCallId::new("call-2"), "检查磁盘占用")
                .kind(ToolKind::Execute)
                .status(ToolCallStatus::InProgress)
                .raw_input(json!({ "command": "df -h" })),
        );
        let Some(RunEvent::ToolStart { name, input, .. }) = map_update(kimi) else {
            panic!("应映射为 ToolStart");
        };
        assert_eq!(name, "检查磁盘占用");
        assert_eq!(input["command"], "df -h");

        // 无 rawInput：保持既有 {kind,status} 形状。
        let plain = SessionUpdate::ToolCall(
            ToolCall::new(ToolCallId::new("call-3"), "列出文件")
                .kind(ToolKind::Read)
                .status(ToolCallStatus::InProgress),
        );
        let Some(RunEvent::ToolStart { name, input, .. }) = map_update(plain) else {
            panic!("应映射为 ToolStart");
        };
        assert_eq!(name, "列出文件");
        assert_eq!(
            input,
            json!({ "kind": "read", "status": "in_progress" })
        );

        // 非对象 rawInput：包装为 {kind,status,args}。
        let scalar = SessionUpdate::ToolCall(
            ToolCall::new(ToolCallId::new("call-4"), "执行命令")
                .kind(ToolKind::Execute)
                .status(ToolCallStatus::InProgress)
                .raw_input(json!("ls -la")),
        );
        let Some(RunEvent::ToolStart { input, .. }) = map_update(scalar) else {
            panic!("应映射为 ToolStart");
        };
        assert_eq!(
            input,
            json!({ "kind": "execute", "status": "in_progress", "args": "ls -la" })
        );
    }

    #[test]
    fn tool_update_detail_prefers_text_then_raw_output_then_status() {
        use agent_client_protocol::v1::schema::{
            Content, Diff, ToolCallId, ToolCallUpdate, ToolCallUpdateFields,
        };

        let text_update = SessionUpdate::ToolCallUpdate(ToolCallUpdate::new(
            ToolCallId::new("call-1"),
            ToolCallUpdateFields::new()
                .status(ToolCallStatus::Completed)
                .content(vec![ToolCallContent::Content(Content::new(
                    ContentBlock::Text(TextContent::new("扫描完成：42MB")),
                ))]),
        ));
        let Some(RunEvent::ToolEnd { ok, detail, .. }) = map_update(text_update) else {
            panic!("终态应映射为 ToolEnd");
        };
        assert!(ok);
        assert_eq!(detail, "扫描完成：42MB");

        let raw_update = SessionUpdate::ToolCallUpdate(ToolCallUpdate::new(
            ToolCallId::new("call-2"),
            ToolCallUpdateFields::new()
                .status(ToolCallStatus::Failed)
                .raw_output(Some(json!({ "stderr": "boom" }))),
        ));
        let Some(RunEvent::ToolEnd { ok, detail, .. }) = map_update(raw_update) else {
            panic!("终态应映射为 ToolEnd");
        };
        assert!(!ok);
        assert_eq!(detail, "{\"stderr\":\"boom\"}");

        let status_only = SessionUpdate::ToolCallUpdate(ToolCallUpdate::new(
            ToolCallId::new("call-3"),
            ToolCallUpdateFields::new().status(ToolCallStatus::Completed),
        ));
        let Some(RunEvent::ToolEnd { detail, .. }) = map_update(status_only) else {
            panic!("终态应映射为 ToolEnd");
        };
        assert_eq!(detail, "completed");

        let diff_update = SessionUpdate::ToolCallUpdate(ToolCallUpdate::new(
            ToolCallId::new("call-4"),
            ToolCallUpdateFields::new()
                .status(ToolCallStatus::Completed)
                .content(vec![ToolCallContent::Diff(Diff::new(
                    PathBuf::from("/tmp/a.txt"),
                    "new",
                ))]),
        ));
        let Some(RunEvent::ToolEnd { detail, .. }) = map_update(diff_update) else {
            panic!("终态应映射为 ToolEnd");
        };
        assert_eq!(detail, "修改 /tmp/a.txt");

        let mixed_update = SessionUpdate::ToolCallUpdate(ToolCallUpdate::new(
            ToolCallId::new("call-5"),
            ToolCallUpdateFields::new()
                .status(ToolCallStatus::Completed)
                .content(vec![
                    ToolCallContent::Content(Content::new(ContentBlock::Text(
                        TextContent::new("第一行"),
                    ))),
                    ToolCallContent::Diff(Diff::new(PathBuf::from("/tmp/b.txt"), "new")),
                ]),
        ));
        let Some(RunEvent::ToolEnd { detail, .. }) = map_update(mixed_update) else {
            panic!("终态应映射为 ToolEnd");
        };
        assert_eq!(detail, "第一行\n修改 /tmp/b.txt");
    }

    #[test]
    fn continuation_signal_tracks_activity_and_decides_wait() {
        let signal = ContinuationSignal::default();
        let t0 = Instant::now();
        assert!(!signal.snapshot().should_await_continuation());
        assert_eq!(signal.final_state().1, "");

        signal.record(Some(&RunEvent::TextDelta("先扫描".into())), t0);
        assert!(!signal.snapshot().should_await_continuation(), "以文本收尾不等待");
        assert_eq!(signal.final_state().1, "先扫描");

        signal.record(
            Some(&RunEvent::ToolStart {
                tool_call_id: "call-1".into(),
                name: "Bash".into(),
                input: json!({ "command": "du" }),
            }),
            t0,
        );
        assert!(signal.snapshot().should_await_continuation());
        assert_eq!(signal.snapshot().open_tools, 1);

        signal.record(
            Some(&RunEvent::ToolEnd {
                tool_call_id: Some("call-1".into()),
                name: None,
                ok: true,
                detail: "ok".into(),
            }),
            t0,
        );
        let finished = signal.snapshot();
        assert_eq!(finished.open_tools, 0);
        assert!(finished.should_await_continuation());
        let (final_snapshot, final_text) = signal.final_state();
        assert_eq!(final_snapshot.activity, finished.activity);
        assert_eq!(final_text, "先扫描");

        signal.record(Some(&RunEvent::TextDelta("整理完成".into())), t0);
        let (continued, continued_text) = signal.final_state();
        assert_eq!(continued.activity, finished.activity + 1);
        assert!(continued.trailing_text);
        assert_eq!(continued_text, "先扫描整理完成");
        assert_eq!(signal.final_text(), "先扫描整理完成");

        let timings = ContinuationTimings {
            grace: Duration::from_millis(100),
            quiet: Duration::from_millis(200),
        };
        let wait_started = t0;
        let base = finished.activity;
        // 尚未出现续跑活动：grace 前等待、超时后回退。
        assert_eq!(
            continuation_step(
                &finished,
                base,
                None,
                wait_started,
                t0 + Duration::from_millis(50),
                &timings
            ),
            ContinuationStep::Waiting
        );
        assert_eq!(
            continuation_step(
                &finished,
                base,
                None,
                wait_started,
                t0 + Duration::from_millis(150),
                &timings
            ),
            ContinuationStep::NoContinuation
        );
        // 续跑活动出现：工具未关完时不结束，工具全部结束且静默超过 quiet 后结束。
        let started = t0 + Duration::from_millis(200);
        let mut snapshot = ContinuationSnapshot {
            activity: base + 1,
            trailing_text: false,
            open_tools: 1,
            last_notification: Some(started),
        };
        assert_eq!(
            continuation_step(
                &snapshot,
                base,
                Some(started),
                wait_started,
                started + Duration::from_millis(500),
                &timings
            ),
            ContinuationStep::Waiting
        );
        snapshot.open_tools = 0;
        assert_eq!(
            continuation_step(
                &snapshot,
                base,
                Some(started),
                wait_started,
                started + Duration::from_millis(100),
                &timings
            ),
            ContinuationStep::Waiting
        );
        // 新通知刷新静默窗口。
        snapshot.last_notification = Some(started + Duration::from_millis(150));
        assert_eq!(
            continuation_step(
                &snapshot,
                base,
                Some(started),
                wait_started,
                started + Duration::from_millis(300),
                &timings
            ),
            ContinuationStep::Waiting
        );
        assert_eq!(
            continuation_step(
                &snapshot,
                base,
                Some(started),
                wait_started,
                started + Duration::from_millis(400),
                &timings
            ),
            ContinuationStep::Finalize
        );
    }

    #[tokio::test]
    async fn wait_for_continuation_treats_activity_after_snapshot_as_continuation() {
        let signal = ContinuationSignal::default();
        let t0 = Instant::now();
        signal.record(
            Some(&RunEvent::ToolStart {
                tool_call_id: "c1".into(),
                name: "Bash".into(),
                input: json!({ "command": "du" }),
            }),
            t0,
        );
        signal.record(
            Some(&RunEvent::ToolEnd {
                tool_call_id: Some("c1".into()),
                name: None,
                ok: true,
                detail: "done".into(),
            }),
            t0,
        );
        let base = signal.snapshot().activity;
        // 收尾快照之后、等待开始之前到达的续跑文本仍应按续跑活动处理。
        signal.record(Some(&RunEvent::TextDelta("续跑文本".into())), Instant::now());
        let timings = ContinuationTimings {
            grace: Duration::from_millis(50),
            quiet: Duration::from_millis(300),
        };
        let started = Instant::now();
        wait_for_kimi_continuation(&signal, base, timings).await;
        let elapsed = started.elapsed();
        assert!(
            elapsed >= Duration::from_millis(250),
            "续跑活动出现后应按 quiet 静默窗口等待，实际 {elapsed:?}"
        );
        assert_eq!(signal.final_text(), "续跑文本");
    }

    struct EnvRestore {
        key: &'static str,
        previous: Option<std::ffi::OsString>,
    }

    impl EnvRestore {
        fn capture(key: &'static str) -> Self {
            let previous = std::env::var_os(key);
            std::env::remove_var(key);
            Self { key, previous }
        }
    }

    impl Drop for EnvRestore {
        fn drop(&mut self) {
            match &self.previous {
                Some(value) => std::env::set_var(self.key, value),
                None => std::env::remove_var(self.key),
            }
        }
    }

    fn harness_with_env(env: &[(&str, &str)]) -> CustomHarness {
        CustomHarness {
            id: 1,
            name: "fake".to_string(),
            command: "node".to_string(),
            args: Vec::new(),
            env: env
                .iter()
                .map(|(key, value)| ((*key).to_string(), (*value).to_string()))
                .collect(),
            created_at: 0,
            agent_count: 0,
            capabilities: None,
            probed_at: None,
            probe_error: None,
            probe_failed_at: None,
            auth_methods: Vec::new(),
            provider_bridge: None,
        }
    }

    #[test]
    fn continuation_timings_resolve_harness_then_process_env() {
        let _grace = EnvRestore::capture(CONTINUATION_GRACE_ENV);
        let _quiet = EnvRestore::capture(CONTINUATION_QUIET_ENV);

        let defaults = ContinuationTimings::resolve(&harness_with_env(&[]));
        assert_eq!(
            defaults.grace,
            Duration::from_millis(DEFAULT_CONTINUATION_GRACE_MS)
        );
        assert_eq!(
            defaults.quiet,
            Duration::from_millis(DEFAULT_CONTINUATION_QUIET_MS)
        );

        std::env::set_var(CONTINUATION_GRACE_ENV, "2500");
        std::env::set_var(CONTINUATION_QUIET_ENV, "1100");
        let from_process = ContinuationTimings::resolve(&harness_with_env(&[]));
        assert_eq!(from_process.grace, Duration::from_millis(2500));
        assert_eq!(from_process.quiet, Duration::from_millis(1100));

        let from_harness = ContinuationTimings::resolve(&harness_with_env(&[
            (CONTINUATION_GRACE_ENV, "1500"),
            (CONTINUATION_QUIET_ENV, "300"),
        ]));
        assert_eq!(from_harness.grace, Duration::from_millis(1500));
        assert_eq!(from_harness.quiet, Duration::from_millis(300));

        // 非法值被忽略，回退到进程环境变量。
        let invalid = ContinuationTimings::resolve(&harness_with_env(&[
            (CONTINUATION_GRACE_ENV, "abc"),
            (CONTINUATION_QUIET_ENV, ""),
        ]));
        assert_eq!(invalid.grace, Duration::from_millis(2500));
        assert_eq!(invalid.quiet, Duration::from_millis(1100));
    }
}
