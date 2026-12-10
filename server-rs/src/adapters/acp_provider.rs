//! ACP 供应商桥接。
//!
//! Moon 的模型供应商默认只注入 `OPENAI_*` / `ANTHROPIC_*` 环境变量，这对
//! 只读自身配置的 ACP agent 不够：agent 不会把供应商模型宣告给协议层，
//! Moon 的模型偏好就永远只能回退到 agent 默认值。
//!
//! 本模块以**策略注册表**组织供应商桥接：每个可桥接的 ACP agent 是一个
//! `ProviderBridge` 实现（识别指纹、支持协议、env / 隔离配置装配），全部条目登记
//! 在 `BRIDGES` 常量注册表里。新增桥接 = 实现 trait + 注册表追加一项，
//! 识别、协议校验与 plan 生成遍历注册表完成，不再有按 agent 发散的 match：
//!
//! - Claude Code ACP（`@agentclientprotocol/claude-agent-acp`，兼容旧名
//!   `claude-code-acp`）：不写配置文件，
//!   用 `CLAUDE_CONFIG_DIR` 隔离会话目录并注入 `ANTHROPIC_*` 与 `ANTHROPIC_MODEL`；
//! - Codex ACP（`@zed-industries/codex-acp`）：`CODEX_HOME/config.toml`，
//!   写根级 `model` / `model_provider`，密钥经 `env_key` 传递；
//! - Kimi Code（`@moonshot-ai/kimi-code`）：`KIMI_CODE_HOME/config.toml`，
//!   把供应商模型注册成 `moon-{providerId}/{modelId}` 并设为默认模型；
//! - Qoder CLI（`@qoder-ai/qodercli`）：隔离 `settings.json` 注册
//!   `providers.moon`，spawn 追加 `--config-dir`；
//! - 其余未识别 ACP agent：`GenericBridge` 兜底，只注入 `OPENAI_*` /
//!   `ANTHROPIC_*` env，不写配置文件、不限制协议。
//!
//! 未选择供应商模型时返回 `None`，调用方保持原有 env 注入行为。

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::domain::agent::ModelConfig;
use crate::domain::harness::CustomHarness;
use crate::domain::provider::{
    moon_prefixed_name, provider_env_pairs, ApiProvider, ProviderModel, ProviderProtocol,
};
use crate::domain::session::RunSessionContext;
use crate::error::{AppError, AppResult, ErrorCode};

/// 单个桥接策略：识别一类 ACP agent 并为其生成供应商桥接计划。
///
/// 实现应为零大小结构体；全部条目登记在 `BRIDGES`。
pub trait ProviderBridge: Sync {
    /// 稳定策略 id（`"kimi"` 等）；`ProviderBridgePlan.kind` 与调用方分支用。
    fn id(&self) -> &'static str;
    /// 展示名（`"Kimi Code"` 等）；错误信息与 harness 派生字段来源。
    fn display_name(&self) -> &'static str;
    /// 该 agent 可接受的供应商协议；列表外协议在 spawn 前报可操作错误。
    fn supported_protocols(&self) -> &'static [ProviderProtocol];
    /// 按命令与参数识别；与前端无共享，识别能力由后端保证。
    fn matches(&self, command_name: &str, tokens: &[String]) -> bool;
    /// plan 是否要求所选模型在供应商模型列表中（写配置文件的桥接需要精确
    /// model 声明）；通用兜底只 env + 协商下发，允许手填/agent 宣告的任意
    /// 模型 id，默认 true。
    fn requires_listed_model(&self) -> bool {
        true
    }
    /// 在隔离目录写好该 agent 的供应商配置，产出 env / 模型 / 启动参数。
    fn plan(
        &self,
        home: &Path,
        provider: &ApiProvider,
        model: &ProviderModel,
        reasoning: Option<&str>,
    ) -> AppResult<BridgeOutputs>;
}

/// `ProviderBridge::plan` 的产出；`prepare_provider_bridge` 装配成完整计划。
#[derive(Debug)]
pub struct BridgeOutputs {
    pub env: Vec<(String, String)>,
    /// 协议层应下发的模型 id；Kimi 为注册后的 `moon-{providerId}/{modelId}`。
    pub effective_model: Option<String>,
    /// 模型已通过进程环境注入（Claude 的 `ANTHROPIC_MODEL`），
    /// 协议层不再协商 `set_model`，也不产生「未宣告模型」提示。
    pub model_via_env: bool,
    /// 追加到 harness.args 之后的启动参数（Qoder 的 `--config-dir <home>`）。
    pub extra_args: Vec<String>,
}

/// 全部桥接策略；顺序即识别顺序（四类精确指纹互不重叠，通用兜底殿后）。
/// `GenericBridge` 必须排在末尾：恒 true 兜底，抢占会吞掉全部精确匹配。
const BRIDGES: &[&dyn ProviderBridge] =
    &[&ClaudeBridge, &CodexBridge, &KimiBridge, &QoderBridge, &GenericBridge];

/// 桥接策略零大小实现：Claude Code ACP。
struct ClaudeBridge;

/// 桥接策略零大小实现：Codex ACP。
struct CodexBridge;

/// 桥接策略零大小实现：Kimi Code。
struct KimiBridge;

/// 桥接策略零大小实现：Qoder CLI。
struct QoderBridge;

/// 桥接策略零大小实现：未识别 ACP agent 的通用兜底。
struct GenericBridge;

/// Codex 桥接的密钥环境变量；配置文件只引用键名，不落盘密钥。
pub const CODEX_PROVIDER_KEY_ENV: &str = "MOON_ACP_PROVIDER_KEY";

/// 桥接计划：env 注入内容、需下发的模型 id，以及临时目录清理守卫。
#[derive(Debug)]
pub struct ProviderBridgePlan {
    /// 命中的桥接策略 id（[`ProviderBridge::id`]）。
    pub kind: &'static str,
    pub env: Vec<(String, String)>,
    /// 协议层应下发的模型 id；Kimi 为注册后的 `moon-{providerId}/{modelId}`。
    pub effective_model: Option<String>,
    /// 模型已通过进程环境注入（Claude 的 `ANTHROPIC_MODEL`），
    /// 协议层不再协商 `set_model`，也不产生「未宣告模型」提示。
    pub model_via_env: bool,
    /// 追加到 harness.args 之后的启动参数（Qoder 的 `--config-dir <home>`）。
    pub extra_args: Vec<String>,
    _cleanup: Cleanup,
}

/// 临时目录守卫：会话目录不在其中，永不删除。
#[derive(Debug)]
struct Cleanup(Option<PathBuf>);

impl Drop for Cleanup {
    fn drop(&mut self) {
        if let Some(path) = &self.0 {
            let _ = fs::remove_dir_all(path);
        }
    }
}

/// 按命令与参数识别桥接策略（内部）。
fn detect_bridge(command: &str, args: &[String]) -> Option<&'static dyn ProviderBridge> {
    let command_name = Path::new(command)
        .file_name()
        .map(|name| name.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let tokens: Vec<String> = std::iter::once(command_name.clone())
        .chain(args.iter().map(|arg| arg.to_lowercase()))
        .collect();
    BRIDGES
        .iter()
        .copied()
        .find(|bridge| bridge.matches(&command_name, &tokens))
}

/// 纯函数：按命令与参数识别可桥接的 ACP agent，返回桥接展示名。
///
/// 四类精确桥接按完整包名（`@moonshot-ai/kimi-code`、
/// `@zed-industries/codex-acp`）或可执行文件名识别；其余命令落入注册表
/// 末尾的通用桥接兜底，因此本入口对合法命令恒返回展示名。
/// harness 派生字段（`provider_bridge`）与测试断言共用本入口。
pub fn detect_bridge_kind(command: &str, args: &[String]) -> Option<&'static str> {
    detect_bridge(command, args).map(|bridge| bridge.display_name())
}

/// 纯函数：命令是否命中指定 id（[`ProviderBridge::id`]）的桥接策略；
/// 调用方按 agent 类型分支（如 Kimi 会话目录解析）用它避免显示名耦合。
pub fn detect_bridge_is(command: &str, args: &[String], bridge_id: &str) -> bool {
    detect_bridge(command, args).is_some_and(|bridge| bridge.id() == bridge_id)
}

/// 读取表单里的模型 id；空值视为未选择。
fn requested_model(config: Option<&ModelConfig>) -> Option<&str> {
    config
        .and_then(|config| config.get("model"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

fn requested_reasoning(config: Option<&ModelConfig>) -> Option<&str> {
    config
        .and_then(|config| config.get("reasoningLevel"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

/// 准备桥接计划；不识别、未选模型或校验失败都在 spawn 前返回。
pub fn prepare_provider_bridge(
    harness: &CustomHarness,
    provider: &ApiProvider,
    config: Option<&ModelConfig>,
    session: Option<&RunSessionContext>,
) -> AppResult<Option<ProviderBridgePlan>> {
    let Some(bridge) = detect_bridge(&harness.command, &harness.args) else {
        return Ok(None);
    };
    let Some(model_id) = requested_model(config) else {
        return Ok(None);
    };
    let model = match provider.models.iter().find(|model| model.id == model_id) {
        Some(model) => model.clone(),
        None if bridge.requires_listed_model() => {
            return Err(AppError::validation(format!(
                "模型「{model_id}」不在供应商「{}」的模型列表中，请编辑智能体重新选择",
                provider.name
            )));
        }
        None => {
            // 兜底：模型 id 只进协议层协商，不写配置，无需供应商声明。
            ProviderModel {
                id: model_id.to_string(),
                name: model_id.to_string(),
                context_window: None,
                reasoning_levels: Vec::new(),
                input_types: Vec::new(),
            }
        }
    };

    if !bridge.supported_protocols().contains(&provider.protocol) {
        return Err(AppError::validation(format!(
            "{} 桥接只支持{}；请把供应商协议改为 {}，或为该智能体更换 ACP agent",
            bridge.display_name(),
            protocols_description(bridge.supported_protocols()),
            wanted_protocol(bridge.supported_protocols()),
        )));
    }

    let (home, cleanup) = match session {
        Some(session) => (
            Path::new(&session.storage_dir).join("acp-provider-home"),
            Cleanup(None),
        ),
        None => {
            let home = super::unique_temp_dir("moon-acp-provider-").map_err(|error| {
                AppError::with_source(
                    ErrorCode::HarnessRunFailed,
                    "无法创建 ACP 供应商配置目录",
                    error,
                )
            })?;
            (home.clone(), Cleanup(Some(home)))
        }
    };
    fs::create_dir_all(&home).map_err(|error| {
        AppError::with_source(
            ErrorCode::HarnessRunFailed,
            "无法创建 ACP 供应商配置目录",
            error,
        )
    })?;

    let reasoning = requested_reasoning(config);
    let BridgeOutputs {
        env,
        effective_model,
        model_via_env,
        extra_args,
    } = bridge.plan(&home, provider, &model, reasoning)?;

    Ok(Some(ProviderBridgePlan {
        kind: bridge.id(),
        env,
        effective_model,
        model_via_env,
        extra_args,
        _cleanup: cleanup,
    }))
}

/// 协议校验错误里的已支持协议描述：带前导空格接在「只支持」之后；
/// 多协议用「 / 」连接。
fn protocols_description(protocols: &[ProviderProtocol]) -> String {
    let names: Vec<&str> = protocols
        .iter()
        .map(|protocol| match protocol {
            ProviderProtocol::Anthropic => "Anthropic 兼容供应商",
            ProviderProtocol::Openai => "OpenAI 兼容供应商",
        })
        .collect();
    format!(" {}", names.join(" / "))
}

/// 协议校验错误里「请改为」的目标协议名：取自桥接支持列表。
///
/// 多协议桥接（如 Kimi 两种协议都接受）永远不会进入报错分支，
/// 因此列表首项就是要改的目标。
fn wanted_protocol(protocols: &[ProviderProtocol]) -> &'static str {
    match protocols.first() {
        Some(ProviderProtocol::Anthropic) => "Anthropic",
        Some(ProviderProtocol::Openai) => "OpenAI",
        None => "受支持的协议",
    }
}

impl ProviderBridge for ClaudeBridge {
    fn id(&self) -> &'static str {
        "claude"
    }

    fn display_name(&self) -> &'static str {
        "Claude Code ACP"
    }

    fn supported_protocols(&self) -> &'static [ProviderProtocol] {
        &[ProviderProtocol::Anthropic]
    }

    fn matches(&self, _command_name: &str, tokens: &[String]) -> bool {
        tokens
            .iter()
            .any(|token| token.contains("claude-agent-acp") || token.contains("claude-code-acp"))
    }

    fn plan(
        &self,
        home: &Path,
        provider: &ApiProvider,
        model: &ProviderModel,
        _reasoning: Option<&str>,
    ) -> AppResult<BridgeOutputs> {
        Ok(BridgeOutputs {
            env: claude_env(home, provider, &model.id),
            effective_model: Some(model.id.clone()),
            model_via_env: true,
            extra_args: Vec::new(),
        })
    }
}

impl ProviderBridge for CodexBridge {
    fn id(&self) -> &'static str {
        "codex"
    }

    fn display_name(&self) -> &'static str {
        "Codex ACP"
    }

    fn supported_protocols(&self) -> &'static [ProviderProtocol] {
        &[ProviderProtocol::Openai]
    }

    fn matches(&self, _command_name: &str, tokens: &[String]) -> bool {
        tokens.iter().any(|token| token.contains("codex-acp"))
    }

    fn plan(
        &self,
        home: &Path,
        provider: &ApiProvider,
        model: &ProviderModel,
        _reasoning: Option<&str>,
    ) -> AppResult<BridgeOutputs> {
        write_codex_config(home, provider, model)?;
        let mut env = vec![("CODEX_HOME".to_string(), home.to_string_lossy().to_string())];
        if !provider.api_key.trim().is_empty() {
            env.push((CODEX_PROVIDER_KEY_ENV.to_string(), provider.api_key.clone()));
        }
        Ok(BridgeOutputs {
            env,
            effective_model: Some(model.id.clone()),
            model_via_env: false,
            extra_args: Vec::new(),
        })
    }
}

impl ProviderBridge for KimiBridge {
    fn id(&self) -> &'static str {
        "kimi"
    }

    fn display_name(&self) -> &'static str {
        "Kimi Code"
    }

    fn supported_protocols(&self) -> &'static [ProviderProtocol] {
        &[ProviderProtocol::Openai, ProviderProtocol::Anthropic]
    }

    fn matches(&self, command_name: &str, tokens: &[String]) -> bool {
        let hits = |needle: &str| tokens.iter().any(|token| token.contains(needle));
        hits("kimi-code") || hits("kimi_code") || command_name.contains("kimi")
    }

    fn plan(
        &self,
        home: &Path,
        provider: &ApiProvider,
        model: &ProviderModel,
        reasoning: Option<&str>,
    ) -> AppResult<BridgeOutputs> {
        write_kimi_config(home, provider, model, reasoning)?;
        Ok(BridgeOutputs {
            env: vec![(
                "KIMI_CODE_HOME".to_string(),
                home.to_string_lossy().to_string(),
            )],
            effective_model: Some(kimi_model_id(provider.id, &model.id)),
            model_via_env: false,
            extra_args: Vec::new(),
        })
    }
}

impl ProviderBridge for QoderBridge {
    fn id(&self) -> &'static str {
        "qoder"
    }

    fn display_name(&self) -> &'static str {
        "Qoder CLI"
    }

    fn supported_protocols(&self) -> &'static [ProviderProtocol] {
        &[ProviderProtocol::Openai]
    }

    fn matches(&self, command_name: &str, tokens: &[String]) -> bool {
        let hits = |needle: &str| tokens.iter().any(|token| token.contains(needle));
        hits("qoder-ai/qodercli") || command_name.contains("qodercli")
    }

    fn plan(
        &self,
        home: &Path,
        provider: &ApiProvider,
        model: &ProviderModel,
        _reasoning: Option<&str>,
    ) -> AppResult<BridgeOutputs> {
        write_qoder_settings(home, provider, model)?;
        Ok(BridgeOutputs {
            env: Vec::new(),
            effective_model: Some(model.id.clone()),
            model_via_env: false,
            extra_args: vec![
                "--config-dir".to_string(),
                home.to_string_lossy().to_string(),
            ],
        })
    }
}

impl ProviderBridge for GenericBridge {
    fn id(&self) -> &'static str {
        "generic"
    }

    fn display_name(&self) -> &'static str {
        "通用桥接"
    }

    /// 双协议兜底：协议校验报错路径对兜底不可达——兜底不能让原本能跑的
    /// agent 变跑不了。
    fn supported_protocols(&self) -> &'static [ProviderProtocol] {
        &ProviderProtocol::ALL
    }

    /// 恒 true 兜底；识别能力由 BRIDGES 顺序保证（必须排在四类之后）。
    fn matches(&self, _command_name: &str, _tokens: &[String]) -> bool {
        true
    }

    /// 兜底只 env + 协商下发：允许手填/agent 宣告的任意模型 id，不要求
    /// 在供应商模型列表中（原「无桥接回退」路径对这些模型放行，兜底不得
    /// 让原本能跑的组合变报错）。
    fn requires_listed_model(&self) -> bool {
        false
    }

    /// 只 env 不写文件（ClaudeBridge 纯 env 形态先例）：env 与无桥接时的
    /// `provider_env_pairs` 回退等价（单一来源），不猜模型 env；
    /// `effective_model` 走协议层协商（命中宣告即下发，未宣告静默）。
    fn plan(
        &self,
        _home: &Path,
        provider: &ApiProvider,
        model: &ProviderModel,
        _reasoning: Option<&str>,
    ) -> AppResult<BridgeOutputs> {
        let env = provider_env_pairs(provider.protocol, &provider.base_url, &provider.api_key)
            .into_iter()
            .map(|(key, value)| (key.to_string(), value))
            .collect();
        Ok(BridgeOutputs {
            env,
            effective_model: Some(model.id.clone()),
            model_via_env: false,
            extra_args: Vec::new(),
        })
    }
}

/// Kimi 注册后的模型 id；协议层使用它精确命中 `session/set_config_option`。
fn kimi_model_id(provider_id: i64, model_id: &str) -> String {
    format!("moon-{provider_id}/{model_id}")
}

fn write_kimi_config(
    home: &Path,
    provider: &ApiProvider,
    model: &ProviderModel,
    reasoning: Option<&str>,
) -> AppResult<()> {
    let provider_key = format!("moon-{}", provider.id);
    let model_key = kimi_model_id(provider.id, &model.id);

    let mut lines = vec![
        format!("default_model = {}", toml_string(&model_key)),
        "telemetry = false".to_string(),
        String::new(),
        format!("[providers.{}]", toml_string(&provider_key)),
        format!("base_url = {}", toml_string(&provider.base_url)),
        format!("type = {}", toml_string(provider.protocol.as_str())),
    ];
    if !provider.api_key.trim().is_empty() {
        lines.push(format!("api_key = {}", toml_string(&provider.api_key)));
    }

    lines.push(String::new());
    lines.push(format!("[models.{}]", toml_string(&model_key)));
    lines.push(format!("provider = {}", toml_string(&provider_key)));
    lines.push(format!("model = {}", toml_string(&model.id)));
    lines.push(format!("display_name = {}", toml_string(&model.name)));
    lines.push(format!(
        "max_context_size = {}",
        model.context_window.unwrap_or(1_000_000)
    ));
    lines.push(format!(
        "capabilities = [{}]",
        kimi_capabilities(model)
            .iter()
            .map(|value| toml_string(value))
            .collect::<Vec<_>>()
            .join(", ")
    ));
    if !model.reasoning_levels.is_empty() {
        lines.push(format!(
            "support_efforts = [{}]",
            model
                .reasoning_levels
                .iter()
                .map(|value| toml_string(value))
                .collect::<Vec<_>>()
                .join(", ")
        ));
        if let Some(level) =
            reasoning.filter(|level| model.reasoning_levels.iter().any(|v| v == *level))
        {
            lines.push(format!("default_effort = {}", toml_string(level)));
        }
    }

    write_config(home, "Kimi Code", lines.join("\n") + "\n")
}

fn kimi_capabilities(model: &ProviderModel) -> Vec<&'static str> {
    let mut capabilities = vec!["tool_use"];
    if !model.reasoning_levels.is_empty() {
        capabilities.push("thinking");
    }
    if model.input_types.iter().any(|kind| kind == "image") {
        capabilities.push("image_in");
    }
    if model.input_types.iter().any(|kind| kind == "video") {
        capabilities.push("video_in");
    }
    capabilities
}

fn write_codex_config(home: &Path, provider: &ApiProvider, model: &ProviderModel) -> AppResult<()> {
    let mut lines = vec![
        format!("model = {}", toml_string(&model.id)),
        "model_provider = \"moon\"".to_string(),
        String::new(),
        "[model_providers.moon]".to_string(),
        format!("name = {}", toml_string(&format!("Moon {}", provider.name))),
        format!("base_url = {}", toml_string(&provider.base_url)),
        "wire_api = \"responses\"".to_string(),
    ];
    if !provider.api_key.trim().is_empty() {
        lines.push(format!("env_key = {}", toml_string(CODEX_PROVIDER_KEY_ENV)));
    }
    write_config(home, "Codex ACP", lines.join("\n") + "\n")
}

/// Claude Code 的 Anthropic SDK 会自行追加 `/v1/messages`，base 末尾的
/// `/v1` 必须去掉，否则网关会收到 `/v1/v1/messages`。
fn anthropic_base_url(raw: &str) -> String {
    let trimmed = raw.trim().trim_end_matches('/');
    trimmed.strip_suffix("/v1").unwrap_or(trimmed).to_string()
}

/// Qoder 隔离 settings.json：`providers.moon` 注册供应商与模型。
///
/// schema 来自 Qoder CLI settings 定义：`protocol`/`authType`/`baseUrl`/
/// `apiKey`/`displayName`/`models[]`；空密钥省略字段而不是写空串。
/// 模型 capabilities 按供应商模型推导：tools 恒真、thinking=有思考等级、
/// vision=支持图像输入；思考等级枚举本身无 schema 字段，只以布尔能力声明。
fn write_qoder_settings(
    home: &Path,
    provider: &ApiProvider,
    model: &ProviderModel,
) -> AppResult<()> {
    let mut capabilities = serde_json::json!({ "tools": true });
    if !model.reasoning_levels.is_empty() {
        capabilities["thinking"] = Value::Bool(true);
    }
    if model.input_types.iter().any(|kind| kind == "image") {
        capabilities["vision"] = Value::Bool(true);
    }
    let mut provider_entry = serde_json::json!({
        "protocol": "openai",
        "authType": "api-key",
        "baseUrl": provider.base_url,
        "displayName": moon_prefixed_name(&provider.name),
        "models": [{
            "model": model.id,
            "displayName": model.name,
            "capabilities": capabilities,
        }],
    });
    if !provider.api_key.trim().is_empty() {
        provider_entry["apiKey"] = Value::String(provider.api_key.clone());
    }
    let settings = serde_json::json!({ "providers": { "moon": provider_entry } });
    let text = serde_json::to_string_pretty(&settings)
        .map_err(|error| AppError::internal(format!("Qoder settings 序列化失败：{error}")))?;
    let path = home.join("settings.json");
    fs::write(&path, text).map_err(|error| {
        AppError::with_source(
            ErrorCode::HarnessRunFailed,
            format!("无法写入 Qoder CLI 的供应商配置：{}", path.display()),
            error,
        )
    })
}

fn claude_env(home: &Path, provider: &ApiProvider, model_id: &str) -> Vec<(String, String)> {
    let mut env = vec![
        (
            "CLAUDE_CONFIG_DIR".to_string(),
            home.to_string_lossy().to_string(),
        ),
        (
            "ANTHROPIC_BASE_URL".to_string(),
            anthropic_base_url(&provider.base_url),
        ),
        ("ANTHROPIC_MODEL".to_string(), model_id.to_string()),
    ];
    if !provider.api_key.trim().is_empty() {
        env.push(("ANTHROPIC_AUTH_TOKEN".to_string(), provider.api_key.clone()));
    }
    env
}

/// 字符串字面量转义：只处理 TOML 基本字符串需要的反斜杠与双引号。
fn toml_string(value: &str) -> String {
    let escaped = value.replace('\\', "\\\\").replace('"', "\\\"");
    format!("\"{escaped}\"")
}

fn write_config(home: &Path, agent: &str, content: String) -> AppResult<()> {
    let path = home.join("config.toml");
    fs::write(&path, content).map_err(|error| {
        AppError::with_source(
            ErrorCode::HarnessRunFailed,
            format!("无法写入 {agent} 的供应商配置：{}", path.display()),
            error,
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::provider::ProviderModel;
    use serde_json::json;
    use std::collections::BTreeMap;

    fn harness(name: &str, command: &str, args: &[&str]) -> CustomHarness {
        CustomHarness {
            id: 1,
            name: name.to_string(),
            command: command.to_string(),
            args: args.iter().map(|arg| arg.to_string()).collect(),
            env: BTreeMap::new(),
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

    fn provider(protocol: ProviderProtocol, api_key: &str) -> ApiProvider {
        ApiProvider {
            id: 7,
            name: "Moon Provider".to_string(),
            protocol,
            base_url: "https://opencode.ai/zen/go/v1".to_string(),
            api_key: api_key.to_string(),
            enabled: true,
            models: vec![ProviderModel {
                id: "deepseek-v4.1-flash".to_string(),
                name: "DeepSeek V4.1 Flash".to_string(),
                context_window: Some(400_000),
                reasoning_levels: vec!["high".to_string(), "max".to_string()],
                input_types: vec!["text".to_string(), "image".to_string()],
            }],
            agent_count: 0,
            created_at: 0,
            updated_at: 0,
        }
    }

    fn config(model: &str, reasoning: Option<&str>) -> ModelConfig {
        let mut config = ModelConfig::new();
        if !model.is_empty() {
            config.insert("model".to_string(), json!(model));
        }
        if let Some(level) = reasoning {
            config.insert("reasoningLevel".to_string(), json!(level));
        }
        config
    }

    fn temp_base(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "moon-acp-provider-test-{name}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        path
    }

    fn env_value<'a>(plan: &'a ProviderBridgePlan, key: &str) -> Option<&'a str> {
        plan.env
            .iter()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value.as_str())
    }

    #[test]
    fn detects_supported_agents_by_package_and_command() {
        assert_eq!(
            detect_bridge_kind(
                "npx.cmd",
                &[
                    "-y".to_string(),
                    "@moonshot-ai/kimi-code@2.6.2".to_string(),
                    "acp".to_string()
                ]
            ),
            Some("Kimi Code")
        );
        assert_eq!(
            detect_bridge_kind(
                "node",
                &[r"C:\cache\@zed-industries\codex-acp\bin\codex-acp.js".to_string()]
            ),
            Some("Codex ACP")
        );
        assert_eq!(
            detect_bridge_kind("claude-code-acp", &[]),
            Some("Claude Code ACP")
        );
        assert_eq!(
            detect_bridge_kind(
                "npx.cmd",
                &[
                    "-y".to_string(),
                    "@agentclientprotocol/claude-agent-acp@0.115.1".to_string()
                ]
            ),
            Some("Claude Code ACP")
        );
        assert_eq!(
            detect_bridge_kind(
                "npx.cmd",
                &[
                    "-y".to_string(),
                    "@qoder-ai/qodercli@1.1.107".to_string(),
                    "--acp".to_string()
                ]
            ),
            Some("Qoder CLI")
        );
        assert_eq!(
            detect_bridge_kind("qodercli", &[]),
            Some("Qoder CLI")
        );
        // 未识别 agent 落入末尾的通用桥接兜底（依赖 BRIDGES 顺序）。
        assert_eq!(
            detect_bridge_kind("npx", &["-y".to_string(), "some-agent".to_string()]),
            Some("通用桥接")
        );
        assert_eq!(
            detect_bridge_kind(
                "npx",
                &["-y".to_string(), "@google/gemini-cli".to_string()]
            ),
            Some("通用桥接")
        );
        assert_eq!(detect_bridge_kind("cursor-agent", &[]), Some("通用桥接"));
    }

    #[test]
    fn kimi_config_registers_provider_model_and_default() {
        let base = temp_base("kimi");
        let h = harness(
            "Kimi",
            "npx.cmd",
            &["-y", "@moonshot-ai/kimi-code@2.6.2", "acp"],
        );
        let plan = prepare_provider_bridge(
            &h,
            &provider(ProviderProtocol::Openai, "secret"),
            Some(&config("deepseek-v4.1-flash", Some("max"))),
            None,
        )
        .unwrap()
        .unwrap();
        assert_eq!(plan.kind, "kimi");
        assert_eq!(
            plan.effective_model.as_deref(),
            Some("moon-7/deepseek-v4.1-flash")
        );
        let home = env_value(&plan, "KIMI_CODE_HOME").unwrap().to_string();
        let text = fs::read_to_string(Path::new(&home).join("config.toml")).unwrap();
        assert!(text.contains("default_model = \"moon-7/deepseek-v4.1-flash\""));
        assert!(text.contains("[providers.\"moon-7\"]"));
        assert!(text.contains("type = \"openai\""));
        assert!(text.contains("api_key = \"secret\""));
        assert!(text.contains("[models.\"moon-7/deepseek-v4.1-flash\"]"));
        assert!(text.contains("max_context_size = 400000"));
        assert!(text.contains("\"thinking\""));
        assert!(text.contains("\"image_in\""));
        assert!(text.contains("default_effort = \"max\""));
        let _ = fs::remove_dir_all(base);
    }

    #[test]
    fn codex_config_uses_env_key_and_never_writes_secret() {
        let h = harness("Codex", "npx.cmd", &["-y", "@zed-industries/codex-acp"]);
        let plan = prepare_provider_bridge(
            &h,
            &provider(ProviderProtocol::Openai, "secret"),
            Some(&config("deepseek-v4.1-flash", None)),
            None,
        )
        .unwrap()
        .unwrap();
        assert_eq!(plan.kind, "codex");
        let home = env_value(&plan, "CODEX_HOME").unwrap().to_string();
        let text = fs::read_to_string(Path::new(&home).join("config.toml")).unwrap();
        assert!(text.contains("model = \"deepseek-v4.1-flash\""));
        assert!(text.contains("model_provider = \"moon\""));
        assert!(text.contains("wire_api = \"responses\""));
        assert!(text.contains("env_key = \"MOON_ACP_PROVIDER_KEY\""));
        assert!(!text.contains("secret"));
        assert_eq!(env_value(&plan, CODEX_PROVIDER_KEY_ENV), Some("secret"));
        assert_eq!(plan.effective_model.as_deref(), Some("deepseek-v4.1-flash"));
        assert!(!plan.model_via_env);
    }

    #[test]
    fn claude_env_isolates_config_and_normalizes_v1_base() {
        let h = harness(
            "Claude",
            "npx.cmd",
            &["-y", "@zed-industries/claude-code-acp"],
        );
        let plan = prepare_provider_bridge(
            &h,
            &provider(ProviderProtocol::Anthropic, "secret"),
            Some(&config("deepseek-v4.1-flash", None)),
            None,
        )
        .unwrap()
        .unwrap();
        assert_eq!(plan.kind, "claude");
        assert!(plan.model_via_env);
        assert_eq!(
            env_value(&plan, "ANTHROPIC_BASE_URL"),
            Some("https://opencode.ai/zen/go")
        );
        assert_eq!(
            env_value(&plan, "ANTHROPIC_MODEL"),
            Some("deepseek-v4.1-flash")
        );
        assert_eq!(env_value(&plan, "ANTHROPIC_AUTH_TOKEN"), Some("secret"));
        let home = env_value(&plan, "CLAUDE_CONFIG_DIR").unwrap();
        assert!(Path::new(home).is_dir());
    }

    #[test]
    fn qoder_bridge_writes_settings_json_with_config_dir() {
        let h = harness("Qoder", "npx.cmd", &["-y", "@qoder-ai/qodercli@1.1.107", "--acp"]);
        let plan = prepare_provider_bridge(
            &h,
            &provider(ProviderProtocol::Openai, "secret"),
            Some(&config("deepseek-v4.1-flash", Some("high"))),
            None,
        )
        .unwrap()
        .unwrap();
        assert_eq!(plan.kind, "qoder");
        assert_eq!(plan.effective_model.as_deref(), Some("deepseek-v4.1-flash"));
        assert!(!plan.model_via_env);
        assert!(plan.env.is_empty());
        assert_eq!(plan.extra_args.len(), 2);
        assert_eq!(plan.extra_args[0], "--config-dir");
        let home = PathBuf::from(&plan.extra_args[1]);
        assert!(home.is_dir());

        let text = fs::read_to_string(home.join("settings.json")).unwrap();
        let settings: Value = serde_json::from_str(&text).unwrap();
        let moon = &settings["providers"]["moon"];
        assert_eq!(moon["protocol"], "openai");
        assert_eq!(moon["authType"], "api-key");
        assert_eq!(moon["baseUrl"], "https://opencode.ai/zen/go/v1");
        assert_eq!(moon["displayName"], "Moon Provider");
        assert_eq!(moon["apiKey"], "secret");
        assert_eq!(moon["models"][0]["model"], "deepseek-v4.1-flash");
        assert_eq!(moon["models"][0]["displayName"], "DeepSeek V4.1 Flash");
        assert_eq!(moon["models"][0]["capabilities"]["tools"], true);
        assert_eq!(moon["models"][0]["capabilities"]["thinking"], true);
        assert_eq!(moon["models"][0]["capabilities"]["vision"], true);
    }

    #[test]
    fn qoder_capabilities_default_to_tools_only_without_reasoning_or_image() {
        let h = harness("Qoder", "npx.cmd", &["-y", "@qoder-ai/qodercli", "--acp"]);
        let mut minimal = provider(ProviderProtocol::Openai, "secret");
        minimal.models[0].reasoning_levels = Vec::new();
        minimal.models[0].input_types = vec!["text".to_string()];
        let plan = prepare_provider_bridge(
            &h,
            &minimal,
            Some(&config("deepseek-v4.1-flash", None)),
            None,
        )
        .unwrap()
        .unwrap();
        let home = PathBuf::from(&plan.extra_args[1]);
        let text = fs::read_to_string(home.join("settings.json")).unwrap();
        let settings: Value = serde_json::from_str(&text).unwrap();
        let capabilities = &settings["providers"]["moon"]["models"][0]["capabilities"];
        assert_eq!(capabilities["tools"], true);
        assert!(
            capabilities.get("thinking").is_none(),
            "无思考等级不得写 thinking：{capabilities}"
        );
        assert!(
            capabilities.get("vision").is_none(),
            "无图像输入不得写 vision：{capabilities}"
        );
    }

    #[test]
    fn qoder_bridge_omits_empty_api_key() {
        let h = harness("Qoder", "npx.cmd", &["-y", "@qoder-ai/qodercli", "--acp"]);
        let plan = prepare_provider_bridge(
            &h,
            &provider(ProviderProtocol::Openai, ""),
            Some(&config("deepseek-v4.1-flash", None)),
            None,
        )
        .unwrap()
        .unwrap();
        let home = PathBuf::from(&plan.extra_args[1]);
        let text = fs::read_to_string(home.join("settings.json")).unwrap();
        let settings: Value = serde_json::from_str(&text).unwrap();
        assert!(
            settings["providers"]["moon"].get("apiKey").is_none(),
            "空密钥不得写入 settings：{settings}"
        );
    }

    #[test]
    fn missing_model_keeps_env_only_and_unknown_agent_falls_back_to_generic() {
        let openai_provider = provider(ProviderProtocol::Openai, "secret");
        let kimi = harness("Kimi", "npx.cmd", &["@moonshot-ai/kimi-code"]);
        assert!(
            prepare_provider_bridge(&kimi, &openai_provider, Some(&config("", None)), None)
                .unwrap()
                .is_none(),
            "未选模型时保持无桥接（env-only 回退）"
        );

        // 未识别 agent 落入通用桥接：env 与 provider_env_pairs 等价、
        // 只 env 不写文件、协商语义保留（model_via_env=false）。
        let other = harness("Other", "npx.cmd", &["some-acp-agent"]);
        let plan = prepare_provider_bridge(
            &other,
            &openai_provider,
            Some(&config("deepseek-v4.1-flash", None)),
            None,
        )
        .unwrap()
        .expect("未知 agent 应落入通用桥接兜底");
        assert_eq!(plan.kind, "generic");
        assert_eq!(
            plan.env,
            vec![
                ("OPENAI_BASE_URL".to_string(), openai_provider.base_url.clone()),
                ("OPENAI_API_KEY".to_string(), "secret".to_string()),
            ]
        );
        assert_eq!(plan.effective_model.as_deref(), Some("deepseek-v4.1-flash"));
        assert!(!plan.model_via_env);
        // 不写文件：extra_args 为空（无 --config-dir 类参数）；会话 home
        // 空置，不落任何配置（目录由装配层统一创建，plan 无 fs 调用）。
        assert!(plan.extra_args.is_empty());
        let storage = temp_base("generic-session");
        let session = RunSessionContext {
            harness_session_id: None,
            storage_dir: storage.to_string_lossy().to_string(),
            last_context_message_id: 0,
            system_prompt_hash: None,
        };
        let session_plan = prepare_provider_bridge(
            &other,
            &openai_provider,
            Some(&config("deepseek-v4.1-flash", None)),
            Some(&session),
        )
        .unwrap()
        .expect("会话内兜底同样生效");
        let home = storage.join("acp-provider-home");
        assert!(home.is_dir(), "兜底沿用装配层创建的空 home");
        assert_eq!(
            fs::read_dir(&home).unwrap().count(),
            0,
            "通用桥接不得在隔离 home 写任何配置文件"
        );
        drop(session_plan);
        let _ = fs::remove_dir_all(storage);

        // Anthropic 协议同样注入 ANTHROPIC_* 且空密钥省略 key 项。
        let anthropic = harness("Other2", "npx.cmd", &["some-acp-agent"]);
        let anthropic_provider = provider(ProviderProtocol::Anthropic, "  ");
        let plan = prepare_provider_bridge(
            &anthropic,
            &anthropic_provider,
            Some(&config("deepseek-v4.1-flash", None)),
            None,
        )
        .unwrap()
        .expect("Anthropic 协议兜底同样生效");
        // 与 provider_env_pairs 严格等价：原样透传 base_url（/v1 归一化是
        // ClaudeBridge 的 agent 特化行为，兜底不猜测）。
        assert_eq!(
            plan.env,
            vec![(
                "ANTHROPIC_BASE_URL".to_string(),
                anthropic_provider.base_url.clone()
            )]
        );
    }

    #[test]
    fn writing_bridges_require_listed_model() {
        // `requires_listed_model` 默认 true：写配置的桥接必须拒绝列表外模型，
        // 否则会把未声明的 model 写进隔离配置。
        let codex = harness("Codex", "npx.cmd", &["@zed-industries/codex-acp"]);
        let error = prepare_provider_bridge(
            &codex,
            &provider(ProviderProtocol::Openai, "secret"),
            Some(&config("gpt-x", None)),
            None,
        )
        .unwrap_err();
        assert!(
            error.message.contains("不在供应商"),
            "写配置桥接应拒绝列表外模型：{}",
            error.message
        );
    }

    #[test]
    fn protocol_mismatch_fails_before_spawn_with_actionable_message() {
        let codex = harness("Codex", "npx.cmd", &["@zed-industries/codex-acp"]);
        let error = prepare_provider_bridge(
            &codex,
            &provider(ProviderProtocol::Anthropic, "secret"),
            Some(&config("deepseek-v4.1-flash", None)),
            None,
        )
        .unwrap_err();
        assert!(error.message.contains("OpenAI 兼容"));
        assert!(
            error.message.contains("请把供应商协议改为 OpenAI"),
            "目标协议必须指向桥接支持的协议而非当前被拒协议：{}",
            error.message
        );

        let claude = harness("Claude", "npx.cmd", &["@zed-industries/claude-code-acp"]);
        let error = prepare_provider_bridge(
            &claude,
            &provider(ProviderProtocol::Openai, "secret"),
            Some(&config("deepseek-v4.1-flash", None)),
            None,
        )
        .unwrap_err();
        assert!(error.message.contains("Anthropic 兼容"));
        assert!(error.message.contains("请把供应商协议改为 Anthropic"));

        let qoder = harness("Qoder", "npx.cmd", &["-y", "@qoder-ai/qodercli", "--acp"]);
        let error = prepare_provider_bridge(
            &qoder,
            &provider(ProviderProtocol::Anthropic, "secret"),
            Some(&config("deepseek-v4.1-flash", None)),
            None,
        )
        .unwrap_err();
        assert!(error.message.contains("Qoder CLI"));
        assert!(error.message.contains("请把供应商协议改为 OpenAI"));
    }

    #[test]
    fn session_home_persists_and_temp_home_is_removed() {
        let storage = temp_base("session");
        let session = RunSessionContext {
            harness_session_id: None,
            storage_dir: storage.to_string_lossy().to_string(),
            last_context_message_id: 0,
            system_prompt_hash: None,
        };
        let h = harness("Kimi", "npx.cmd", &["@moonshot-ai/kimi-code"]);
        let plan = prepare_provider_bridge(
            &h,
            &provider(ProviderProtocol::Openai, "secret"),
            Some(&config("deepseek-v4.1-flash", None)),
            Some(&session),
        )
        .unwrap()
        .unwrap();
        let home = env_value(&plan, "KIMI_CODE_HOME").unwrap().to_string();
        assert!(Path::new(&home).join("config.toml").exists());
        drop(plan);
        assert!(Path::new(&home).join("config.toml").exists());

        let temp = prepare_provider_bridge(
            &h,
            &provider(ProviderProtocol::Openai, "secret"),
            Some(&config("deepseek-v4.1-flash", None)),
            None,
        )
        .unwrap()
        .unwrap();
        let temp_home = env_value(&temp, "KIMI_CODE_HOME").unwrap().to_string();
        assert!(Path::new(&temp_home).exists());
        drop(temp);
        assert!(!Path::new(&temp_home).exists());
        let _ = fs::remove_dir_all(storage);
    }

    #[test]
    fn moon_prefixed_name_dedupes_moon_prefix() {
        assert_eq!(moon_prefixed_name("Moon Provider"), "Moon Provider");
        assert_eq!(moon_prefixed_name("  Moon "), "Moon");
        assert_eq!(moon_prefixed_name("OpenRouter"), "Moon OpenRouter");
        assert_eq!(moon_prefixed_name("月亮供应商"), "Moon 月亮供应商");
    }
}
