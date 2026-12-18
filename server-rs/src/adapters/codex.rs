//! codex 无头适配器。
//!
//! CLI 事实（本机 codex-cli 0.130.0-alpha.5 实测）：
//! - Windows 桌面版在 `%LOCALAPPDATA%\OpenAI\Codex\bin` 或其哈希子目录内提供 `codex.exe`；
//! - `codex exec <prompt> --json`，续接用 `codex exec resume <SESSION_ID> <prompt> --json`；
//! - prompt 传 `-` 时从 stdin 读取，长度不受 Windows 命令行上限约束；
//! - stdout 为 NDJSON：`thread.started` 给出会话 ID，`item.*` 携带工具/推理/最终消息，
//!   `turn.completed` 携带用量，`turn.failed` 为失败；
//! - `exec resume` 不接受 `-s/--sandbox`，续接时必须改用 `-c sandbox_mode="..."`；
//! - 会话隔离使用独立 `CODEX_HOME`：复用时指向会话存储目录，否则使用临时目录，
//!   首次使用时从用户配置生成最小 `config.toml` 并复制 `auth.json`。

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::sync::mpsc;

use crate::domain::agent::{HarnessKind, ModelConfig};
use crate::domain::room::RoomPermissionMode;
use crate::domain::run_event::{RunEvent, RunInput};
use crate::domain::session::RunSessionContext;
use crate::error::{AppError, AppResult, ErrorCode};

use super::frame_recording::FrameRecorder;
use super::types::{EventStream, HarnessAdapter};
use super::{
    describe_spawn_failure, resolve_moon_provider, tail, unique_temp_dir, Cleanup,
};
use crate::adapters::acp_provider::CODEX_PROVIDER_KEY_ENV;
use crate::domain::provider::{moon_prefixed_name, ApiProvider};

const SESSION_NOT_FOUND_MARKER: &str = "no rollout found";

pub struct ResolvedCodexCommand {
    pub command: String,
    pub args_prefix: Vec<String>,
    pub env: Vec<(String, String)>,
}

/// 安装目录下的候选文件名（App Paths 给出的目录内按序尝试）。
#[cfg(windows)]
const CODEX_RELATIVE_PATHS: &[&str] = &["codex.exe"];
#[cfg(not(windows))]
const CODEX_RELATIVE_PATHS: &[&str] = &["codex"];
/// PATH 上的 codex CLI 命令名。
const CODEX_PATH_NAMES: &[&str] = &["codex"];

/// 定位 codex：显式配置 → Windows App Paths → PATH → 平台默认安装位置。
pub fn locate_codex_program(configured_bin: Option<&str>) -> super::locate::LocatedProgram {
    let explicit = normalize_bin(configured_bin)
        .or_else(|| normalize_bin(std::env::var("MOON_CODEX_BIN").ok().as_deref()));
    let vendor_defaults = if explicit.is_none() {
        codex_vendor_defaults()
    } else {
        Vec::new()
    };
    super::locate::locate_program(&super::locate::LocateRequest {
        explicit: explicit.as_deref(),
        protocol: None,
        uninstall_prefix: None,
        app_paths_exe: cfg!(windows).then_some("codex.exe"),
        directory_candidates: CODEX_RELATIVE_PATHS,
        path_names: CODEX_PATH_NAMES,
        vendor_defaults: &vendor_defaults,
    })
}

fn codex_vendor_defaults() -> Vec<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let local_app_data = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    codex_vendor_candidates(home.as_deref(), local_app_data.as_deref())
}

/// 平台默认安装位置：Windows 用厂商布局；macOS/Linux 检查固定 bin 目录，
/// 不枚举 nvm/fnm 版本目录（由登录 shell PATH 合并覆盖）。
fn codex_vendor_candidates(
    home: Option<&Path>,
    local_app_data: Option<&Path>,
) -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    #[cfg(windows)]
    {
        let _ = home;
        if let Some(base) = local_app_data {
            let bin = base.join("OpenAI").join("Codex").join("bin");
            let flat = bin.join("codex.exe");
            candidates.push(flat.clone());
            if !flat.is_file() {
                candidates.extend(windows_desktop_codex(&bin));
            }
        }
    }
    #[cfg(not(windows))]
    {
        let _ = local_app_data;
        for directory in ["/opt/homebrew/bin", "/usr/local/bin"] {
            candidates.push(PathBuf::from(directory).join("codex"));
        }
        if let Some(home) = home {
            for relative in [".local/bin", ".bun/bin", ".volta/bin", ".npm-global/bin"] {
                candidates.push(home.join(relative).join("codex"));
            }
            candidates.push(
                home.join("Applications")
                    .join("Codex.app")
                    .join("Contents")
                    .join("MacOS")
                    .join("codex"),
            );
        }
        candidates.push(PathBuf::from("/Applications/Codex.app/Contents/MacOS/codex"));
    }
    candidates
}

#[cfg(windows)]
fn windows_desktop_codex(bin: &Path) -> Option<PathBuf> {
    std::fs::read_dir(bin)
        .ok()?
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let name = entry.file_name();
            let hash = name.to_str()?;
            if hash.len() != 16 || !hash.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                return None;
            }
            if !entry.file_type().ok()?.is_dir() {
                return None;
            }
            let executable = entry.path().join("codex.exe");
            let metadata = executable.symlink_metadata().ok()?;
            if !metadata.is_file() || metadata.len() == 0 {
                return None;
            }
            Some((metadata.modified().ok()?, executable))
        })
        .max()
        .map(|(_, executable)| executable)
}

/// 解析 codex 可执行文件（脚本时自动选择 node 作为 runner）。
pub fn resolve_codex_command(configured_bin: Option<&str>) -> ResolvedCodexCommand {
    command_for(&locate_codex_program(configured_bin).program)
}

fn command_for(bin: &str) -> ResolvedCodexCommand {
    if is_node_script(bin) {
        let runner = std::env::var("MOON_CODEX_NODE_BIN")
            .ok()
            .and_then(|value| normalize_bin(Some(&value)))
            .unwrap_or_else(|| "node".to_string());
        return ResolvedCodexCommand {
            command: runner,
            args_prefix: vec![bin.to_string()],
            env: Vec::new(),
        };
    }
    ResolvedCodexCommand {
        command: bin.to_string(),
        args_prefix: Vec::new(),
        env: Vec::new(),
    }
}

pub struct CodexHomePlan {
    pub home: PathBuf,
    _cleanup: Cleanup,
}

/// 准备本次运行的 CODEX_HOME：复用会话用持久目录，否则用临时目录。
pub fn plan_codex_home(session: Option<&RunSessionContext>) -> AppResult<CodexHomePlan> {
    let (home, cleanup) = match session {
        Some(session) => {
            let home = Path::new(&session.storage_dir).join("codex-home");
            (home, Cleanup::none())
        }
        None => {
            let home = unique_temp_dir("moon-codex-home-").map_err(|error| {
                AppError::with_source(
                    ErrorCode::HarnessRunFailed,
                    "无法创建 Codex 临时目录",
                    error,
                )
            })?;
            (home.clone(), Cleanup::directory(home))
        }
    };

    if let Err(error) = ensure_codex_home(&home) {
        return Err(AppError::with_source(
            ErrorCode::HarnessRunFailed,
            "无法准备 Codex 会话目录",
            error,
        ));
    }
    Ok(CodexHomePlan { home, _cleanup: cleanup })
}

/// 准备会话 CODEX_HOME：生成最小配置并补齐认证文件。
fn ensure_codex_home(home: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(home)?;
    let config_path = home.join("config.toml");
    let source = user_codex_home();
    if !config_path.exists() {
        write_minimal_config(&source.join("config.toml"), &config_path)?;
    }
    copy_if_exists(&source.join("auth.json"), &home.join("auth.json"))
}

/// Codex 只支持 OpenAI 兼容供应商；非 OpenAI 协议在 spawn 前终止并给出可操作指向。
fn ensure_codex_provider_protocol(provider: &ApiProvider) -> AppResult<()> {
    if provider.protocol != crate::domain::provider::ProviderProtocol::Openai {
        return Err(AppError::harness_run_failed(format!(
            "Codex 只支持 OpenAI 兼容供应商「{}」；请把供应商协议改为 OpenAI",
            provider.name
        )));
    }
    Ok(())
}

/// TOML basic string 值：`serde_json::to_string` 的转义与 TOML basic string 兼容
/// （`build_system_prompt_args` 同一先例）。
fn toml_value(value: &str) -> String {
    serde_json::to_string(value).unwrap_or_else(|_| format!("{value:?}"))
}

/// 把 Moon 供应商段 upsert 进运行期 config.toml：同 id 旧段先移除再追加（幂等），
/// 用户既有 `[model_providers.*]` 段原样保留；moon selection 同时把根级
/// `model_provider` 指向 moon 段（替换既有值或插入键区）。
///
/// 密钥不落盘：段内只写 `env_key` 名（复用 `CODEX_PROVIDER_KEY_ENV`），密钥值
/// 经进程 env 注入；空密钥省略 `env_key` 行。
/// 读取运行期 config.toml：仅缺失视为空，其余读取错误原样返回——
/// 不把权限/编码错误误当「文件缺失」覆盖写回（不静默吞错）。
fn read_run_config_text(config_path: &Path) -> std::io::Result<String> {
    match std::fs::read_to_string(config_path) {
        Ok(text) => Ok(text),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(error) => Err(error),
    }
}

/// 按行扫描移除全部 `[model_providers.moon-*]` 段；其余行原样保留。
///
/// `[[array of tables]]` 等其他表头同样会终止 moon 段的吞并；注释行不切换状态。
fn remove_moon_provider_sections(text: &str) -> Vec<String> {
    let mut kept: Vec<String> = Vec::new();
    let mut skipping = false;
    for line in text.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with('[') {
            skipping = trimmed.starts_with("[model_providers.moon-");
        }
        if !skipping {
            kept.push(line.to_string());
        }
    }
    kept
}

fn upsert_moon_provider_config(
    config_path: &Path,
    provider: &ApiProvider,
) -> std::io::Result<()> {
    let section_name = format!("moon-{}", provider.id);
    let existing = read_run_config_text(config_path)?;
    let mut kept = remove_moon_provider_sections(&existing);

    // 根级 model_provider：moon selection 时替换既有行，缺失则插到首个表头前。
    let moon_model_provider = format!("model_provider = {}", toml_value(&section_name));
    if let Some(position) = kept
        .iter()
        .position(|line| root_key_of(line) == "model_provider")
    {
        kept[position] = moon_model_provider;
    } else {
        let insert_at = kept
            .iter()
            .position(|line| line.trim_start().starts_with('['))
            .unwrap_or(kept.len());
        kept.insert(insert_at, moon_model_provider);
    }

    let mut section = vec![format!("[model_providers.{section_name}]")];
    section.push(format!("name = {}", toml_value(&moon_prefixed_name(&provider.name))));
    section.push(format!("base_url = {}", toml_value(&provider.base_url)));
    section.push("wire_api = \"responses\"".to_string());
    if !provider.api_key.trim().is_empty() {
        section.push(format!("env_key = {}", toml_value(CODEX_PROVIDER_KEY_ENV)));
    }
    section.push(String::new());
    kept.extend(section);

    // 显式按字节写入（serde_json 只产生 UTF-8），与 write_minimal_config 一致。
    std::fs::write(config_path, format!("{}\n", kept.join("\n")))
}

/// 运行期 config.toml 的根级键名（`key = value` 行提取，注释/段内行不匹配）。
fn root_key_of(line: &str) -> &str {
    line.trim_start()
        .split('=')
        .next()
        .unwrap_or("")
        .trim()
}

/// 非 moon selection 时把运行期 config.toml 对齐回非 Moon 状态：移除全部
/// `[model_providers.moon-*]` 段；根级 `model_provider` 若被 moon 运行改写
/// （值带 `moon-` 前缀），恢复为用户本机配置的根级值，用户本机没有则删除该行
/// （codex 回落内置默认 provider）。
///
/// 无会话临时 home 每次运行都是全新最小配置，本函数是 no-op；会话复用路径
/// （持久 codex-home）靠它避免「moon 运行后切回本地模型仍指向旧 moon
/// provider」的残留。
fn restore_non_moon_provider_config(config_path: &Path) -> std::io::Result<()> {
    let existing = read_run_config_text(config_path)?;
    let current = crate::adapters::codex_config::read_root_string(&existing, "model_provider");
    let moon_tainted = current
        .as_deref()
        .is_some_and(crate::domain::provider::is_moon_provider_id);
    let kept = remove_moon_provider_sections(&existing);
    if !moon_tainted && kept.len() == existing.lines().count() {
        return Ok(());
    }

    let mut kept = kept;
    if moon_tainted {
        // 用户本机 config 读取错误同样不静默吞掉：仅缺失视为无该键。
        let user_text = read_run_config_text(&user_codex_home().join("config.toml"))?;
        let user_provider =
            crate::adapters::codex_config::read_root_string(&user_text, "model_provider");
        let index = kept
            .iter()
            .position(|line| root_key_of(line) == "model_provider");
        match (index, user_provider) {
            (Some(i), Some(value)) => kept[i] = format!("model_provider = {}", toml_value(&value)),
            (Some(i), None) => {
                kept.remove(i);
            }
            (None, _) => {}
        }
    }
    let new_text = format!("{}
", kept.join("
"));
    if existing.trim_end() == new_text.trim_end() {
        return Ok(());
    }
    std::fs::write(config_path, new_text)
}

/// 只保留根级模型字段与 `[model_providers.*]` 段，丢弃桌面端专用配置。
fn write_minimal_config(source: &Path, target: &Path) -> std::io::Result<()> {
    let Ok(text) = std::fs::read_to_string(source) else {
        return std::fs::write(target, "");
    };
    let mut kept: Vec<String> = Vec::new();
    let mut section = String::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            section = trimmed
                .split(|value: char| value.is_whitespace() || value == '#')
                .next()
                .unwrap_or("")
                .to_string();
            if section == "[model_providers]" || section.starts_with("[model_providers.") {
                kept.push(line.to_string());
            }
            continue;
        }

        if section.is_empty() {
            if trimmed.starts_with("model_catalog_json") {
                continue;
            }
            let key = trimmed.split('=').next().unwrap_or("").trim();
            if trimmed.contains('=')
                && matches!(
                    key,
                    "model_provider" | "model" | "model_reasoning_effort"
                )
            {
                kept.push(line.to_string());
            }
            continue;
        }

        if section == "[model_providers]" || section.starts_with("[model_providers.") {
            kept.push(line.to_string());
        }
    }
    std::fs::write(target, format!("{}\n", kept.join("\n")))
}

fn user_codex_home() -> PathBuf {
    if let Some(value) = std::env::var("MOON_CODEX_USER_HOME")
        .ok()
        .and_then(|value| normalize_bin(Some(&value)))
    {
        return PathBuf::from(value);
    }
    if let Some(value) = std::env::var("CODEX_HOME")
        .ok()
        .and_then(|value| normalize_bin(Some(&value)))
    {
        return PathBuf::from(value);
    }
    let home = std::env::var("USERPROFILE")
        .or_else(|_| std::env::var("HOME"))
        .unwrap_or_else(|_| ".".to_string());
    Path::new(&home).join(".codex")
}

/// 把房间权限模式映射为 codex 沙箱/审批参数。
///
/// `exec` 是非交互模式，审批策略必须为 never；`exec resume` 不接受 `-s`，
/// 复用会话时改用等价的 `-c sandbox_mode="..."`。未传模式保持 bypass。
pub fn codex_permission_args(mode: Option<RoomPermissionMode>, resume: bool) -> Vec<String> {
    let Some(mode) = mode else {
        return vec!["--dangerously-bypass-approvals-and-sandbox".to_string()];
    };
    let sandbox = |value: &str| -> Vec<String> {
        if resume {
            vec![
                "-c".to_string(),
                format!("sandbox_mode=\"{value}\""),
            ]
        } else {
            vec!["-s".to_string(), value.to_string()]
        }
    };
    match mode {
        RoomPermissionMode::Plan => sandbox("read-only"),
        RoomPermissionMode::Auto => {
            let mut args = sandbox("workspace-write");
            args.push("-c".to_string());
            args.push("approval_policy=\"never\"".to_string());
            args
        }
        RoomPermissionMode::Full => {
            vec!["--dangerously-bypass-approvals-and-sandbox".to_string()]
        }
    }
}

/// 模型与思考等级通过 CLI 参数覆盖；未声明时沿用 config.toml。
pub fn build_model_args(config: Option<&ModelConfig>) -> Vec<String> {
    let mut args = Vec::new();
    if let Some(model) = config
        .and_then(|config| config.get("model"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        args.push("-m".to_string());
        args.push(model.to_string());
    }
    if let Some(level) = config
        .and_then(|config| config.get("reasoningLevel"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        args.push("-c".to_string());
        args.push(format!("model_reasoning_effort=\"{level}\""));
    }
    args
}

/// Codex 的 `developer_instructions` 是会话级开发者指令；用 `-c` 只覆盖本次
/// 运行，不写用户的 `~/.codex/config.toml`。JSON 字符串转义与 TOML basic string
/// 兼容（引号、反斜杠、换行、制表符）。
pub fn build_system_prompt_args(system_prompt: Option<&str>) -> AppResult<Vec<String>> {
    let Some(system_prompt) = system_prompt.filter(|value| !value.trim().is_empty()) else {
        return Ok(Vec::new());
    };
    let encoded = serde_json::to_string(system_prompt).map_err(|error| {
        AppError::with_source(ErrorCode::InternalError, "无法序列化 system prompt", error)
    })?;
    Ok(vec![
        "-c".to_string(),
        format!("developer_instructions={encoded}"),
    ])
}

/// 纯函数：把一行 stdout 解析为运行事件；未知/非法输入返回 None。
pub fn parse_codex_line(line: &str) -> Option<RunEvent> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return None;
    }
    let Value::Object(parsed) = serde_json::from_str::<Value>(trimmed).ok()? else {
        return None;
    };

    match parsed.get("type").and_then(Value::as_str)? {
        "thread.started" => read_string(parsed.get("thread_id")).map(RunEvent::Session),
        "item.started" | "item.completed" => {
            let phase = parsed.get("type").and_then(Value::as_str)?;
            parse_item_event(phase, parsed.get("item"))
        }
        "turn.completed" => parse_turn_completed(parsed.get("usage")),
        "turn.failed" => parsed
            .get("error")
            .and_then(Value::as_object)
            .and_then(|error| read_string(error.get("message")))
            .map(RunEvent::Error),
        "error" => read_string(parsed.get("message")).map(RunEvent::Status),
        _ => None,
    }
}

fn parse_item_event(phase: &str, raw_item: Option<&Value>) -> Option<RunEvent> {
    let item = raw_item?.as_object()?;
    let item_type = read_string(item.get("type"))?;
    let item_id = read_string(item.get("id")).unwrap_or_default();

    match item_type.as_str() {
        "agent_message" if phase == "item.completed" => {
            read_string(item.get("text")).map(RunEvent::Final)
        }
        "reasoning" if phase == "item.completed" => {
            read_string(item.get("text")).map(RunEvent::Reasoning)
        }
        "command_execution" => {
            if phase == "item.started" {
                return Some(RunEvent::ToolStart {
                    tool_call_id: item_id,
                    name: "shell".to_string(),
                    input: json!({ "command": item.get("command").cloned().unwrap_or(Value::Null) }),
                });
            }
            let exit_code = item.get("exit_code").and_then(Value::as_i64);
            Some(RunEvent::ToolEnd {
                tool_call_id: (!item_id.is_empty()).then_some(item_id),
                name: Some("shell".to_string()),
                ok: exit_code.is_none_or(|code| code == 0),
                detail: item
                    .get("aggregated_output")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
            })
        }
        "mcp_tool_call" => {
            let server = read_string(item.get("server")).unwrap_or_else(|| "mcp".to_string());
            let tool = read_string(item.get("tool")).unwrap_or_else(|| "tool".to_string());
            let name = format!("{server}.{tool}");
            if phase == "item.started" {
                return Some(RunEvent::ToolStart {
                    tool_call_id: item_id,
                    name,
                    input: item.get("arguments").cloned().unwrap_or(Value::Null),
                });
            }
            let error_message = item
                .get("error")
                .and_then(Value::as_object)
                .and_then(|error| read_string(error.get("message")));
            Some(RunEvent::ToolEnd {
                tool_call_id: (!item_id.is_empty()).then_some(item_id),
                name: Some(name),
                ok: error_message.is_none(),
                detail: error_message.unwrap_or_else(|| describe_value(item.get("result"))),
            })
        }
        _ if phase != "item.completed" => None,
        "file_change" => Some(RunEvent::ToolEnd {
            tool_call_id: (!item_id.is_empty()).then_some(item_id),
            name: Some("file_change".to_string()),
            ok: true,
            detail: describe_file_changes(item.get("changes")),
        }),
        "web_search" => Some(RunEvent::ToolEnd {
            tool_call_id: (!item_id.is_empty()).then_some(item_id),
            name: Some("web_search".to_string()),
            ok: true,
            detail: read_string(item.get("query")).unwrap_or_default(),
        }),
        "error" => read_string(item.get("message")).map(RunEvent::Status),
        _ => None,
    }
}

fn parse_turn_completed(raw_usage: Option<&Value>) -> Option<RunEvent> {
    let usage = raw_usage?.as_object()?;
    let input = read_non_negative_int(usage.get("input_tokens"));
    let output = read_non_negative_int(usage.get("output_tokens"));
    let total = if input.is_none() && output.is_none() {
        None
    } else {
        Some(input.unwrap_or(0) + output.unwrap_or(0))
    };
    Some(RunEvent::Usage {
        token_count: total,
        context_size: None,
        tool_call_count: None,
        duration_ms: None,
    })
}

fn describe_file_changes(value: Option<&Value>) -> String {
    let Some(Value::Array(items)) = value else {
        return String::new();
    };
    let mut parts = Vec::new();
    for item in items {
        let Some(item) = item.as_object() else {
            continue;
        };
        let path = read_string(item.get("path")).unwrap_or_default();
        let kind = read_string(item.get("kind")).unwrap_or_default();
        if !path.is_empty() {
            parts.push(if kind.is_empty() {
                path
            } else {
                format!("{kind} {path}")
            });
        }
    }
    parts.join("; ")
}

fn describe_value(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(text)) => text.clone(),
        None | Some(Value::Null) => String::new(),
        Some(value) => serde_json::to_string(value).unwrap_or_default(),
    }
}

fn read_string(value: Option<&Value>) -> Option<String> {
    value
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
        .map(str::to_string)
}

fn read_non_negative_int(value: Option<&Value>) -> Option<i64> {
    value
        .and_then(Value::as_f64)
        .filter(|number| number.is_finite() && *number >= 0.0)
        .map(|number| number.floor() as i64)
}

fn normalize_bin(value: Option<&str>) -> Option<String> {
    let trimmed = value?.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

fn is_node_script(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    lower.ends_with(".cjs") || lower.ends_with(".mjs") || lower.ends_with(".js")
}

fn copy_if_exists(from: &Path, to: &Path) -> std::io::Result<()> {
    if !from.is_file() {
        return Ok(());
    }
    if let Some(parent) = to.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::copy(from, to).map(|_| ())
}

pub struct CodexAdapter {
    providers: Option<crate::store::ApiProviderStore>,
}

impl CodexAdapter {
    /// 生产工厂注入供应商注册表；测试回退构造传 `None`。
    pub fn new(providers: Option<crate::store::ApiProviderStore>) -> Self {
        Self { providers }
    }
}

impl HarnessAdapter for CodexAdapter {
    fn kind(&self) -> HarnessKind {
        HarnessKind::Codex
    }

    fn run(&self, input: RunInput) -> EventStream {
        self.start(input, None)
    }

    fn run_with_interactions(
        &self,
        input: RunInput,
        _interactions: Option<Arc<dyn crate::domain::interaction::InteractionBroker>>,
        cancel: Option<Arc<AtomicBool>>,
    ) -> EventStream {
        self.start(input, cancel)
    }
}

impl CodexAdapter {
    fn start(&self, input: RunInput, cancel: Option<Arc<AtomicBool>>) -> EventStream {
        let providers = self.providers.clone();
        let (sender, receiver) = mpsc::channel(128);
        tokio::spawn(async move {
            if let Err(error) = run_codex(input, cancel, sender.clone(), providers).await {
                let _ = sender.send(Err(error)).await;
            }
        });
        Box::pin(tokio_stream::wrappers::ReceiverStream::new(receiver))
    }
}

async fn run_codex(
    input: RunInput,
    cancel: Option<Arc<AtomicBool>>,
    sender: mpsc::Sender<AppResult<RunEvent>>,
    providers: Option<crate::store::ApiProviderStore>,
) -> AppResult<()> {
    let home_plan = plan_codex_home(input.session.as_ref())?;
    // moon- 前缀 selection 需要从供应商注册表解析供应商详情；失败直接终止
    // 运行（可操作错误），不 spawn。Codex 只支持 OpenAI 兼容协议。
    let model_selection =
        crate::adapters::zcode_config::read_zcode_model_selection(input.config.as_ref());
    let moon_provider = resolve_moon_provider(providers.as_ref(), model_selection.as_ref()).await?;
    if let Some(provider) = &moon_provider {
        ensure_codex_provider_protocol(provider)?;
        // 每次 upsert 保证会话复用路径换供应商/换密钥即时生效。
        upsert_moon_provider_config(&home_plan.home.join("config.toml"), provider).map_err(
            |error| {
                AppError::with_source(
                    ErrorCode::HarnessRunFailed,
                    "无法写入 Moon 供应商 Codex 配置",
                    error,
                )
            },
        )?;
    } else {
        // 会话复用路径的 config.toml 是持久的：切回本地模型时清理 moon 运行
        // 留下的段与根级 provider 残留，避免仍指向旧 moon 供应商（临时 home
        // 每次运行全新生成，restore 是 no-op）。
        restore_non_moon_provider_config(&home_plan.home.join("config.toml")).map_err(
            |error| {
                AppError::with_source(
                    ErrorCode::HarnessRunFailed,
                    "无法恢复 Codex 供应商配置",
                    error,
                )
            },
        )?;
    }
    let resolved = resolve_codex_command(
        input
            .config
            .as_ref()
            .and_then(|config| config.get("codexBin"))
            .and_then(Value::as_str),
    );
    let resume_session_id = input
        .session
        .as_ref()
        .and_then(|session| session.harness_session_id.clone());
    let resume = resume_session_id.is_some();

    let mut args = resolved.args_prefix.clone();
    args.push("exec".to_string());
    if let Some(session_id) = &resume_session_id {
        args.push("resume".to_string());
        args.push(session_id.clone());
    }
    args.push("-".to_string());
    args.push("--json".to_string());
    args.push("--skip-git-repo-check".to_string());
    args.extend(codex_permission_args(input.permission_mode, resume));
    if input.session.is_none() {
        args.push("--ephemeral".to_string());
    }
    args.extend(build_model_args(input.config.as_ref()));
    args.extend(build_system_prompt_args(input.system_prompt.as_deref())?);

    let mut command = crate::process::command(&resolved.command);
    command
        .args(&args)
        .current_dir(&input.workspace_dir)
        .env("CODEX_HOME", &home_plan.home)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (key, value) in &resolved.env {
        command.env(key, value);
    }
    for (key, value) in crate::adapters::moon_env_pairs(&input) {
        command.env(key, value);
    }
    // 供应商密钥只经 env 注入（config.toml 里只有 env_key 名）；空密钥不注入。
    if let Some(provider) = &moon_provider {
        if !provider.api_key.trim().is_empty() {
            command.env(CODEX_PROVIDER_KEY_ENV, provider.api_key.trim());
        }
    }

    let mut child = command.spawn().map_err(|error| spawn_error(error, "codex"))?;
    let mut stdin = child
        .stdin
        .take()
        .ok_or_else(|| AppError::harness_run_failed("无法写入 codex 提示词"))?;
    // 提示词走 stdin，长度不受 Windows 命令行上限约束。
    stdin
        .write_all(input.prompt.as_bytes())
        .await
        .map_err(|error| {
            AppError::with_source(ErrorCode::HarnessRunFailed, "写入 codex 提示词失败", error)
        })?;
    drop(stdin);

    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| AppError::harness_run_failed("无法读取 codex 输出"))?;
    let mut stderr = child
        .stderr
        .take()
        .ok_or_else(|| AppError::harness_run_failed("无法读取 codex 错误输出"))?;
    let stderr_task = tokio::spawn(async move {
        let mut buffer = String::new();
        let _ = stderr.read_to_string(&mut buffer).await;
        buffer
    });

    let mut lines = BufReader::new(stdout).lines();
    let clock = super::RunClock::new();

    let read_result = super::with_run_timeout(
        input.timeout,
        cancel.as_deref(),
        &clock,
        async {
        let mut reported_session = false;
        let mut failure: Option<String> = None;

        loop {
            match lines.next_line().await {
                Ok(Some(line)) => {
                    if let Some(recorder) = FrameRecorder::shared("codex") {
                        recorder.record_line("in", &line);
                    }
                    let Some(event) = parse_codex_line(&line) else {
                        continue;
                    };
                    if let RunEvent::Session(_) = &event {
                        if reported_session {
                            continue;
                        }
                        reported_session = true;
                    }
                    if let RunEvent::Error(message) = &event {
                        failure = Some(message.clone());
                    }
                    let is_error = failure.is_some();
                    if sender.send(Ok(event)).await.is_err() {
                        return Ok(false);
                    }
                    if is_error {
                        return Err(AppError::harness_run_failed(
                            failure.unwrap_or_default(),
                        ));
                    }
                }
                Ok(None) => break,
                Err(error) => {
                    return Err(AppError::with_source(
                        ErrorCode::HarnessRunFailed,
                        "读取 codex 输出失败",
                        error,
                    ));
                }
            }
        }

        Ok(true)
    })
    .await;

    match read_result {
        Ok(true) => {}
        Ok(false) => {
            terminate(&mut child).await;
            return Ok(());
        }
        Err(error) => {
            terminate(&mut child).await;
            return Err(error);
        }
    }

    let status = child.wait().await.map_err(|error| {
        AppError::with_source(ErrorCode::HarnessRunFailed, "等待 codex 退出失败", error)
    })?;
    let stderr_text = stderr_task.await.unwrap_or_default();
    let stderr_text = stderr_text.trim();

    if status.code().unwrap_or(1) != 0 {
        let message = if stderr_text.contains(SESSION_NOT_FOUND_MARKER) {
            "Codex 会话不存在（可能已被清理）：请在房间的会话面板重置该智能体的会话后重试"
                .to_string()
        } else if stderr_text.is_empty() {
            format!(
                "codex 运行失败（退出码 {}）",
                code_label(status.code())
            )
        } else {
            format!(
                "codex 运行失败（退出码 {}）：{}",
                code_label(status.code()),
                tail(stderr_text)
            )
        };
        let _ = sender.send(Ok(RunEvent::Error(message.clone()))).await;
        return Err(AppError::harness_run_failed(message));
    }
    Ok(())
}

fn code_label(code: Option<i32>) -> String {
    code.map(|value| value.to_string())
        .unwrap_or_else(|| "未知".to_string())
}

fn spawn_error(error: std::io::Error, harness: &str) -> AppError {
    let message = describe_spawn_failure(&error, harness)
        .unwrap_or_else(|| format!("{harness} 启动失败：{error}"));
    AppError::with_source(ErrorCode::HarnessRunFailed, message, error)
}

async fn terminate(child: &mut tokio::process::Child) {
    // 与 ACP/app-server 共用进程树终止：Unix 按进程组，Windows 按树。
    crate::process::terminate_tree(child).await;
    let _ = child.wait().await;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::provider::{ApiProvider, ProviderProtocol};

    /// 同进程内修改 MOON_CODEX_USER_HOME 的用例必须串行。
    static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn normalized(path: &Path) -> String {
        path.to_string_lossy().replace('\\', "/")
    }

    #[cfg(windows)]
    #[test]
    fn windows_codex_detects_desktop_updates_without_path() {
        use crate::adapters::locate::{locate_program, LocateRequest, LocateSource};
        use std::fs;

        let local = tempfile::tempdir().unwrap();
        let bin = local.path().join(r"OpenAI\Codex\bin");
        let detect = || {
            locate_program(&LocateRequest {
                vendor_defaults: &codex_vendor_candidates(None, Some(local.path())),
                ..Default::default()
            })
        };
        let stale = bin.join("fedcba9876543210");
        fs::create_dir_all(&stale).unwrap();
        fs::write(stale.join("rg.exe"), []).unwrap();
        fs::create_dir(bin.join("other")).unwrap();
        fs::write(bin.join(r"other\codex.exe"), b"other").unwrap();
        assert_eq!(detect().source, LocateSource::Fallback);

        let active = bin.join("0123456789abcdef");
        fs::create_dir(&active).unwrap();
        let executable = active.join("codex.exe");
        fs::write(&executable, []).unwrap();
        assert_eq!(detect().source, LocateSource::Fallback);
        fs::write(&executable, b"active").unwrap();
        let found = detect();
        assert_eq!(found.source, LocateSource::VendorDefault);
        assert_eq!(Path::new(&found.program), executable);

        let older = stale.join("codex.exe");
        fs::write(&older, b"old").unwrap();
        fs::File::options()
            .write(true)
            .open(&older)
            .unwrap()
            .set_modified(std::time::UNIX_EPOCH)
            .unwrap();
        assert_eq!(Path::new(&detect().program), executable);
        fs::remove_file(&executable).unwrap();
        assert_eq!(Path::new(&detect().program), older);

        let flat = bin.join("codex.exe");
        fs::write(&flat, b"flat").unwrap();
        assert_eq!(Path::new(&detect().program), flat);
    }

    #[test]
    fn vendor_candidates_cover_platform_layouts() {
        let candidates = codex_vendor_candidates(
            Some(Path::new("/Users/moon")),
            Some(Path::new("C:\\Users\\Moon\\AppData\\Local")),
        );
        let shown: Vec<String> = candidates.iter().map(|path| normalized(path)).collect();

        #[cfg(windows)]
        assert_eq!(
            shown,
            vec!["C:/Users/Moon/AppData/Local/OpenAI/Codex/bin/codex.exe".to_string()]
        );
        #[cfg(not(windows))]
        for expected in [
            "/opt/homebrew/bin/codex",
            "/usr/local/bin/codex",
            "/Users/moon/.local/bin/codex",
            "/Users/moon/.bun/bin/codex",
            "/Users/moon/.volta/bin/codex",
            "/Users/moon/.npm-global/bin/codex",
            "/Users/moon/Applications/Codex.app/Contents/MacOS/codex",
            "/Applications/Codex.app/Contents/MacOS/codex",
        ] {
            assert!(
                shown.iter().any(|path| path == expected),
                "缺少 {expected}：{shown:?}"
            );
        }
    }

    /// PATH/显式命中时厂商候选不会被消费，其余情况必须出现在 searched 中，
    /// 否则 `locate_codex_program` 的平台默认位置被摘掉也不会被发现。
    #[cfg(not(windows))]
    #[test]
    fn unix_locate_consumes_vendor_candidates() {
        use crate::adapters::locate::LocateSource;

        let located = locate_codex_program(None);
        if matches!(located.source, LocateSource::Configured | LocateSource::Path) {
            return;
        }
        if located.source == LocateSource::VendorDefault {
            assert_eq!(
                located.searched.last(),
                Some(&format!("vendor_default:{}", located.program))
            );
            return;
        }

        let home = std::env::var_os("HOME").map(PathBuf::from);
        let local_app_data = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
        for candidate in codex_vendor_candidates(home.as_deref(), local_app_data.as_deref()) {
            let entry = format!("vendor_default:{}", candidate.display());
            assert!(
                located.searched.contains(&entry),
                "缺少厂商候选 {entry}：{:?}",
                located.searched
            );
        }
    }

    fn provider_fixture(protocol: ProviderProtocol, api_key: &str) -> ApiProvider {
        ApiProvider {
            id: 7,
            name: "DeepSeek".to_string(),
            protocol,
            base_url: "https://api.deepseek.com/v1".to_string(),
            api_key: api_key.to_string(),
            enabled: true,
            models: Vec::new(),
            agent_count: 0,
            created_at: 0,
            updated_at: 0,
        }
    }

    #[test]
    fn codex_provider_protocol_rejects_non_openai() {
        let error = ensure_codex_provider_protocol(&provider_fixture(ProviderProtocol::Anthropic, ""))
            .unwrap_err();
        assert!(error.message.contains("OpenAI"), "{error}");
        assert!(error.message.contains("DeepSeek"), "{error}");
        ensure_codex_provider_protocol(&provider_fixture(ProviderProtocol::Openai, ""))
            .expect("OpenAI 协议供应商应放行");
    }

    #[test]
    fn moon_provider_config_upserts_idempotently() {
        let dir = tempfile::tempdir().unwrap();
        let config_path = dir.path().join("config.toml");
        std::fs::write(
            &config_path,
            concat!(
                "model = \"gpt-6\"
",
                "model_provider = \"openai\"
",
                "
",
                "[model_providers.openai]
",
                "name = \"OpenAI\"
",
                "base_url = \"https://api.openai.com/v1\"
",
                "wire_api = \"responses\"
",
                "
",
                "[model_providers.moon-7]
",
                "name = \"Moon DeepSeek\"
",
                "base_url = \"https://stale.example/v1\"
",
                "wire_api = \"responses\"
",
                "env_key = \"MOON_ACP_PROVIDER_KEY\"
",
                "
",
                "[profiles.fast]
",
                "model_provider = \"openai\"
",
            ),
        )
        .unwrap();

        let provider = provider_fixture(ProviderProtocol::Openai, "sk-secret");
        upsert_moon_provider_config(&config_path, &provider).unwrap();
        // 重复运行幂等：同 id 旧段唯一，不产生重复段。
        upsert_moon_provider_config(&config_path, &provider).unwrap();

        let text = std::fs::read_to_string(&config_path).unwrap();
        assert_eq!(text.matches("[model_providers.moon-7]").count(), 1);
        assert!(text.contains("[model_providers.openai]"), "用户段保留：{text}");
        assert!(text.contains("[profiles.fast]"), "其他段保留：{text}");
        assert!(text.contains("base_url = \"https://api.deepseek.com/v1\""), "{text}");
        assert!(text.contains("name = \"Moon DeepSeek\""), "{text}");
        assert!(text.contains("wire_api = \"responses\""), "{text}");
        assert!(text.contains("env_key = \"MOON_ACP_PROVIDER_KEY\""), "{text}");
        // 根级 model_provider 指向 moon 段且全局唯一；profiles 内的同名键不受影响。
        let root_section = text.split("[model_providers.openai]").next().unwrap_or("");
        assert!(
            root_section.contains("model_provider = \"moon-7\""),
            "根级 model_provider 应指向 moon：{root_section}"
        );
        assert_eq!(
            text.matches("model_provider = \"moon-7\"").count(),
            1,
            "根级键必须唯一，profiles 内不得被改写：{text}"
        );
        let profiles_section = text.split("[profiles.fast]").nth(1).unwrap_or("");
        assert!(
            profiles_section.contains("model_provider = \"openai\""),
            "profiles 内 model_provider 不受影响：{profiles_section}"
        );
        assert!(!text.contains("sk-secret"), "密钥值不得写入 config：{text}");
    }

    #[test]
    fn restore_non_moon_provider_config_recovers_after_moon_run() {
        let _guard = ENV_LOCK.lock().unwrap_or_else(|error| error.into_inner());
        let previous = std::env::var("MOON_CODEX_USER_HOME").ok();

        let dir = tempfile::tempdir().unwrap();
        let user_home = dir.path().join("user-home");
        std::fs::create_dir_all(&user_home).unwrap();
        std::fs::write(
            user_home.join("config.toml"),
            concat!(
                "model = \"gpt-6\"
",
                "model_provider = \"openai\"
",
                "
",
                "[model_providers.openai]
",
                "name = \"OpenAI\"
",
            ),
        )
        .unwrap();
        std::env::set_var("MOON_CODEX_USER_HOME", &user_home);

        // moon 运行残留：根级指向 moon-7、moon 段存在；profiles 段模拟其他配置。
        let run_home = dir.path().join("codex-home");
        std::fs::create_dir_all(&run_home).unwrap();
        let run_config = run_home.join("config.toml");
        std::fs::write(
            &run_config,
            concat!(
                "model = \"gpt-6\"
",
                "model_provider = \"moon-7\"
",
                "
",
                "[model_providers.openai]
",
                "name = \"OpenAI\"
",
                "
",
                "[model_providers.moon-7]
",
                "name = \"Moon DeepSeek\"
",
                "base_url = \"https://stale.example/v1\"
",
                "wire_api = \"responses\"
",
                "env_key = \"MOON_ACP_PROVIDER_KEY\"
",
                "
",
                "[profiles.fast]
",
                "model_provider = \"openai\"
",
            ),
        )
        .unwrap();

        restore_non_moon_provider_config(&run_config).unwrap();
        let text = std::fs::read_to_string(&run_config).unwrap();
        assert!(
            !text.contains("[model_providers.moon-7]"),
            "moon 段必须被移除：{text}"
        );
        assert!(
            text.contains("[model_providers.openai]"),
            "用户段保留：{text}"
        );
        assert!(
            text.contains("[profiles.fast]"),
            "其他段保留：{text}"
        );
        // 根级恢复用户本机值；profiles 内的 model_provider 不受影响。
        let root_section = text.split('[').next().unwrap_or("");
        assert!(
            root_section.contains("model_provider = \"openai\""),
            "根级应恢复用户本机值：{root_section}"
        );
        let profiles_section = text
            .split("[profiles.fast]")
            .nth(1)
            .unwrap_or("");
        assert!(
            profiles_section.contains("model_provider = \"openai\""),
            "profiles 内 model_provider 不受影响：{profiles_section}"
        );
        assert!(
            !text.contains("stale.example"),
            "旧 moon 段内容必须消失：{text}"
        );

        // 幂等：再次 restore 无变化。
        let after_first = std::fs::read_to_string(&run_config).unwrap();
        restore_non_moon_provider_config(&run_config).unwrap();
        assert_eq!(
            std::fs::read_to_string(&run_config).unwrap(),
            after_first,
            "重复 restore 必须幂等"
        );

        // 用户本机没有 model_provider 键时：根级行被删除，回落 codex 内置默认。
        std::fs::write(
            user_home.join("config.toml"),
            concat!("model = \"gpt-6\"
", "
", "[model_providers.openai]
", "name = \"OpenAI\"
"),
        )
        .unwrap();
        std::fs::write(
            &run_config,
            concat!(
                "model = \"gpt-6\"
",
                "model_provider = \"moon-7\"
",
                "
",
                "[model_providers.openai]
",
                "name = \"OpenAI\"
",
            ),
        )
        .unwrap();
        restore_non_moon_provider_config(&run_config).unwrap();
        let text = std::fs::read_to_string(&run_config).unwrap();
        let root_section = text.split('[').next().unwrap_or("");
        assert!(
            !root_section.contains("model_provider"),
            "用户本机无键时根级行应被删除：{root_section}"
        );

        match previous {
            Some(value) => std::env::set_var("MOON_CODEX_USER_HOME", value),
            None => std::env::remove_var("MOON_CODEX_USER_HOME"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn restore_non_moon_provider_config_rejects_unreadable_user_config() {
        let _guard = ENV_LOCK.lock().unwrap_or_else(|error| error.into_inner());
        let previous = std::env::var("MOON_CODEX_USER_HOME").ok();

        let dir = tempfile::tempdir().unwrap();
        let user_home = dir.path().join("user-home");
        std::fs::create_dir_all(&user_home).unwrap();
        // 非 UTF-8 用户配置：读取失败不得被当成「无该键」而静默改写会话配置。
        std::fs::write(user_home.join("config.toml"), [0xFF_u8, 0xFE, 0xFD]).unwrap();
        std::env::set_var("MOON_CODEX_USER_HOME", &user_home);

        let run_home = dir.path().join("codex-home");
        std::fs::create_dir_all(&run_home).unwrap();
        let run_config = run_home.join("config.toml");
        let original = concat!(
            "model = \"gpt-6\"\n",
            "model_provider = \"moon-7\"\n",
            "\n",
            "[model_providers.moon-7]\n",
            "name = \"Moon DeepSeek\"\n",
        );
        std::fs::write(&run_config, original).unwrap();

        let error = restore_non_moon_provider_config(&run_config).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
        assert_eq!(
            std::fs::read_to_string(&run_config).unwrap(),
            original,
            "读取用户本机配置失败时不得改写会话配置"
        );

        match previous {
            Some(value) => std::env::set_var("MOON_CODEX_USER_HOME", value),
            None => std::env::remove_var("MOON_CODEX_USER_HOME"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn moon_provider_config_omits_empty_key_env() {
        let dir = tempfile::tempdir().unwrap();
        let config_path = dir.path().join("config.toml");
        std::fs::write(&config_path, "model = \"gpt-6\"
").unwrap();

        let provider = provider_fixture(ProviderProtocol::Openai, "  ");
        upsert_moon_provider_config(&config_path, &provider).unwrap();

        let text = std::fs::read_to_string(&config_path).unwrap();
        assert!(!text.contains("env_key"), "空密钥不得写 env_key：{text}");
        assert!(text.contains("model_provider = \"moon-7\""), "{text}");
        assert!(
            text.contains("[model_providers.moon-7]"),
            "缺失 config 时从空文本生成：{text}"
        );
    }
}
