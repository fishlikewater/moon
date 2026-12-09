//! harness 模型目录契约与自定义 ACP agent 注册表模型。

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::domain::agent::HarnessKind;
use crate::error::{AppError, AppResult};

/// 注册表中的一个自定义 ACP agent：可执行的本地 ACP 程序。
///
/// `command` 是可执行文件路径或 PATH 可解析名称；`args` 原样传给进程，
/// Moon 不做占位符替换（ACP 的 prompt 经 stdin 传递，无需命令行参数）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomHarness {
    pub id: i64,
    pub name: String,
    pub command: String,
    pub args: Vec<String>,
    /// 环境变量覆盖；与父进程环境合并后传给子进程。
    pub env: BTreeMap<String, String>,
    pub created_at: i64,
    /// 引用该定义的智能体数量；查询时实时统计，不落库。
    pub agent_count: i64,
    /// 最近一次探测到的 ACP 能力快照；未探测为 `None`。
    pub capabilities: Option<AcpCapabilities>,
    /// 最近一次探测时间（epoch 毫秒）；未探测为 `None`。
    pub probed_at: Option<i64>,
    /// 最近一次探测失败的分类原因；成功或未探测为 `None`。
    pub probe_error: Option<String>,
    /// 最近一次探测失败时间（epoch 毫秒）；成功或未探测为 `None`。
    pub probe_failed_at: Option<i64>,
    /// 最近一次 initialize 宣告的认证方式；从未宣告为空数组。
    pub auth_methods: Vec<AcpAuthMethod>,
    /// 供应商桥接支持与展示名（如 "Qoder CLI"）；由 command/args 在查询时
    /// 实时计算，不落库；不可桥接为 `None`。反序列化缺字段按 `None` 读。
    #[serde(default)]
    pub provider_bridge: Option<String>,
}

/// `POST /api/custom-harnesses/:id/login` 响应：可见终端中的登录进程。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomHarnessLoginResponse {
    pub pid: u32,
    /// 供复制展示的完整登录命令。
    pub command: String,
}

/// 一次终端登录的启动参数与展示命令。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoginInvocation {
    pub args: Vec<String>,
    pub display: String,
}

/// agent 类型认证方式的终端登录预设：包名、启动参数中要丢弃的旗标、追加的子命令。
///
/// 只收已知包；未命中的 agent 方式不能擅自拼命令，必须走 ACP `authenticate`。
const LOGIN_PRESETS: &[(&str, &[&str], &[&str])] = &[(
    "@qoder-ai/qodercli",
    &["--acp"],
    &["login"],
)];

/// 从条目命令与认证方式派生终端登录参数；无法提出可靠命令时返回 `None`。
pub fn login_invocation(
    command: &str,
    args: &[String],
    method: &AcpAuthMethod,
) -> Option<LoginInvocation> {
    let login_args: Vec<String> = match method.kind {
        AcpAuthMethodKind::Terminal => {
            let mut combined = args.to_vec();
            combined.extend(method.args.iter().cloned());
            combined
        }
        AcpAuthMethodKind::Agent => {
            let (_, drop, append) = LOGIN_PRESETS
                .iter()
                .find(|(package, _, _)| args.iter().any(|arg| package_token_matches(arg, package)))
                .copied()?;
            let mut combined: Vec<String> = args
                .iter()
                .filter(|arg| !drop.contains(&arg.as_str()))
                .cloned()
                .collect();
            combined.extend(append.iter().map(|value| value.to_string()));
            combined
        }
    };
    let display = std::iter::once(command.to_string())
        .chain(login_args.iter().cloned())
        .map(quote_shell_arg)
        .collect::<Vec<_>>()
        .join(" ");
    Some(LoginInvocation {
        args: login_args,
        display,
    })
}

/// 参数里的包 token 允许带 `@version` 后缀，例如 `@qoder-ai/qodercli@1.1.98`。
fn package_token_matches(arg: &str, package: &str) -> bool {
    arg == package
        || arg
            .strip_prefix(package)
            .map(|rest| rest.starts_with('@'))
            .unwrap_or(false)
}

/// 展示用引号；只影响复制文本，执行仍用参数数组。
fn quote_shell_arg(value: String) -> String {
    if value.is_empty() {
        "\"\"".to_string()
    } else if value
        .chars()
        .any(|character| character.is_whitespace() || character == '"')
    {
        format!("\"{}\"", value.replace('"', "\\\""))
    } else {
        value
    }
}

/// POSIX shell 单引号转义：用于 macOS/Linux 终端登录脚本。
///
/// 单引号内除 `'` 外全部原样；`'` 写成 `'\''` 断开再续接，
/// 保证命令、参数、env 值与工作目录不会被 shell 二次解释。
pub fn quote_posix_arg(value: &str) -> String {
    let mut quoted = String::with_capacity(value.len() + 2);
    quoted.push('\'');
    for character in value.chars() {
        if character == '\'' {
            quoted.push_str("'\\''");
        } else {
            quoted.push(character);
        }
    }
    quoted.push('\'');
    quoted
}

/// ACP 认证方式类型：`agent` 由客户端调用 `authenticate`，`terminal` 在终端完成。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AcpAuthMethodKind {
    /// 客户端发送 `authenticate` 请求，由 agent 完成登录。
    #[default]
    Agent,
    /// 客户端运行已配置命令的交互式登录。
    Terminal,
}

/// agent 宣告的一种认证方式（来自 initialize 响应）。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AcpAuthMethod {
    pub id: String,
    pub name: String,
    /// 缺失 `type` 的旧声明按 `agent` 读取。
    #[serde(default)]
    pub kind: AcpAuthMethodKind,
    #[serde(default)]
    pub description: Option<String>,
    /// terminal 方式追加到已配置命令后的参数。
    #[serde(default)]
    pub args: Vec<String>,
    /// terminal 方式覆盖的环境变量。
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    /// 服务端派生的可复制登录命令；持久化时为空，读取时重算。
    #[serde(default)]
    pub login_command: Option<String>,
}

/// 探测失败：适配器保留 initialize 已宣告的认证方式，服务层负责落库。
#[derive(Debug)]
pub struct ProbeFailure {
    pub error: AppError,
    pub auth_methods: Vec<AcpAuthMethod>,
}

/// ACP agent 自报的模式与模型能力快照。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AcpCapabilities {
    /// 可用模型；来自 `category="model"` 的配置项或旧式 `models`。
    pub models: Vec<AcpModelOption>,
    pub current_model_id: Option<String>,
    pub modes: Vec<AcpMode>,
    pub current_mode_id: Option<String>,
    /// agent 宣告的全部会话配置项；前端展示与模型映射共同使用。
    pub config_options: Vec<AcpConfigOption>,
    /// initialize 宣告 `agentCapabilities.loadSession`；旧快照默认 false。
    pub load_session: bool,
    /// initialize 宣告 `sessionCapabilities.systemPrompt`；旧快照默认 false。
    pub native_system_prompt: bool,
    /// initialize 宣告的认证方式；旧快照默认空。
    pub auth_methods: Vec<AcpAuthMethod>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AcpMode {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AcpModelOption {
    pub value: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AcpConfigOption {
    pub id: String,
    pub name: String,
    pub category: Option<String>,
    /// ACP 的 `type` 字段；`select` 才带 options。
    pub option_type: Option<String>,
    pub current_value: Option<String>,
    pub options: Vec<AcpConfigChoice>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AcpConfigChoice {
    pub value: String,
    pub name: String,
}

impl AcpCapabilities {
    /// 模型类配置项：`category="model"` 或 id 不区分大小写等于 model。
    pub fn model_option(&self) -> Option<&AcpConfigOption> {
        self.config_options.iter().find(|option| {
            option.category.as_deref() == Some("model")
                || option.id.eq_ignore_ascii_case("model")
        })
    }

    /// 思考类配置项：category 或 id 不区分大小写含 think/reason/effort
    /// 或 thought_level。
    ///
    /// 与前端 `web/src/acpAgentCapabilities.ts` 的识别规则保持一致。
    pub fn reasoning_option(&self) -> Option<&AcpConfigOption> {
        self.config_options.iter().find(|option| {
            let id = option.id.to_lowercase();
            let category = option.category.as_deref().unwrap_or("").to_lowercase();
            id.contains("think")
                || id.contains("reason")
                || id.contains("effort")
                || category.contains("think")
                || category.contains("reason")
                || category.contains("thought_level")
        })
    }
}

/// `POST /api/custom-harnesses/:id/probe` 响应。
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AcpProbeResponse {
    pub models: Vec<AcpModelOption>,
    pub modes: Vec<AcpMode>,
    pub config_options: Vec<AcpConfigOption>,
    pub current_model_id: Option<String>,
    pub current_mode_id: Option<String>,
    pub load_session: bool,
    pub native_system_prompt: bool,
    pub auth_methods: Vec<AcpAuthMethod>,
    pub probed_at: i64,
}

impl AcpProbeResponse {
    pub fn new(capabilities: AcpCapabilities, probed_at: i64) -> Self {
        Self {
            models: capabilities.models,
            modes: capabilities.modes,
            config_options: capabilities.config_options,
            current_model_id: capabilities.current_model_id,
            current_mode_id: capabilities.current_mode_id,
            load_session: capabilities.load_session,
            native_system_prompt: capabilities.native_system_prompt,
            auth_methods: capabilities.auth_methods,
            probed_at,
        }
    }
}

/// 注册表创建入参。
#[derive(Debug, Clone)]
pub struct CreateCustomHarnessInput {
    pub name: String,
    pub command: String,
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
}

/// 注册表局部更新：未传入的字段保持原值。
#[derive(Debug, Clone, Default)]
pub struct UpdateCustomHarnessInput {
    pub name: Option<String>,
    pub command: Option<String>,
    pub args: Option<Vec<String>>,
    pub env: Option<BTreeMap<String, String>>,
}

impl CustomHarness {
    /// name 的非空约束；store 与路由共用同一份校验。
    pub fn validate_name(name: &str) -> AppResult<()> {
        if name.trim().is_empty() {
            return Err(AppError::validation("自定义 ACP agent 名称不能为空"));
        }
        Ok(())
    }

    /// command 的非空约束。
    pub fn validate_command(command: &str) -> AppResult<()> {
        if command.trim().is_empty() {
            return Err(AppError::validation("自定义 ACP agent 的启动命令不能为空"));
        }
        Ok(())
    }
}

/// 模型下拉中的一个可选项。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HarnessModelOption {
    /// 前端 option 的稳定值；按 providerId + modelId 生成。
    pub key: String,
    pub provider_id: String,
    pub provider_name: String,
    pub model_id: String,
    /// 该模型可选的思考等级；空数组表示未声明。
    pub reasoning_levels: Vec<String>,
    /// 模型默认思考等级；`None` 表示未声明。
    pub default_reasoning_level: Option<String>,
}

/// 模型目录响应。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HarnessModelCatalog {
    pub harness: HarnessKind,
    /// 是否成功读取到可选项；false 时仍可留空使用 harness 默认模型。
    pub available: bool,
    pub models: Vec<HarnessModelOption>,
    /// 不可用原因；正常为 `None`。
    pub message: Option<String>,
}

/// ACP registry 目录中的一个 agent（已按平台修剪）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AcpRegistryAgent {
    pub id: String,
    pub name: String,
    pub version: String,
    /// 一句话说明；CDN 缺失时为空串。
    pub summary: String,
    /// npx 分发：包名（含锁定版本）与附加参数。
    pub npx: Option<AcpRegistryNpx>,
    /// 当前平台二进制分发（按 `std::env::consts` 选择）。
    pub platform_binary: Option<AcpRegistryBinary>,
    /// windows-x86_64 二进制分发（供「需本机安装」类预设展示）。
    pub windows_binary: Option<AcpRegistryBinary>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AcpRegistryNpx {
    /// npm 包名，可含 `@version` 锁定。
    pub package: String,
    /// 启动 ACP 模式所需的附加参数。
    pub args: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AcpRegistryBinary {
    pub cmd: String,
    pub args: Vec<String>,
}

/// registry 目录数据来源。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RegistrySource {
    /// 本次调用真实拉取 CDN 成功。
    Network,
    /// 命中内存缓存或拉取失败后回退的最近一次成功结果。
    Cache,
    /// 无任何成功结果时回退的内置快照。
    Snapshot,
}

/// `GET /api/acp-registry` 响应。
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AcpRegistryPayload {
    pub agents: Vec<AcpRegistryAgent>,
    pub source: RegistrySource,
    /// 目录数据取得时间（epoch 毫秒）；快照回退为 0。
    pub fetched_at: i64,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn quote_posix_arg_wraps_and_escapes_single_quotes() {
        assert_eq!(quote_posix_arg("plain"), "'plain'");
        assert_eq!(quote_posix_arg(""), "''");
        assert_eq!(quote_posix_arg("two words"), "'two words'");
        assert_eq!(quote_posix_arg("it's"), "'it'\\''s'");
        assert_eq!(
            quote_posix_arg("line\nbreak"),
            "'line\nbreak'",
            "换行在单引号内原样保留"
        );
        assert_eq!(quote_posix_arg("$HOME `whoami`"), "'$HOME `whoami`'");
    }

    #[test]
    fn reasoning_option_recognizes_effort_and_thought_level() {
        let effort = AcpConfigOption {
            id: "effort".to_string(),
            name: "Effort".to_string(),
            category: Some("thought_level".to_string()),
            option_type: Some("select".to_string()),
            current_value: Some("high".to_string()),
            options: vec![
                AcpConfigChoice {
                    value: "low".to_string(),
                    name: "Low".to_string(),
                },
                AcpConfigChoice {
                    value: "high".to_string(),
                    name: "High".to_string(),
                },
            ],
        };
        let capabilities = AcpCapabilities {
            config_options: vec![effort],
            ..AcpCapabilities::default()
        };

        let option = capabilities
            .reasoning_option()
            .expect("effort / thought_level 应被识别为思考选项");
        assert_eq!(option.id, "effort");
        assert!(option.options.iter().any(|choice| choice.value == "high"));
    }

    #[test]
    fn acp_capabilities_defaults_auth_methods_for_old_snapshot() {
        let capabilities: AcpCapabilities =
            serde_json::from_value(json!({ "models": [], "modes": [] }))
                .expect("旧快照应可反序列化");

        assert!(capabilities.auth_methods.is_empty());
    }

    #[test]
    fn acp_auth_method_defaults_to_agent_for_old_declarations() {
        let method: AcpAuthMethod =
            serde_json::from_value(json!({ "id": "legacy", "name": "Legacy login" }))
                .expect("缺少 type 的旧声明应可反序列化");

        assert_eq!(method.kind, AcpAuthMethodKind::Agent);
        assert_eq!(method.description, None);
        assert!(method.args.is_empty());
        assert!(method.env.is_empty());
        assert_eq!(method.login_command, None);
    }

    #[test]
    fn acp_auth_method_roundtrips_terminal_declaration() {
        let method = AcpAuthMethod {
            id: "oauth".to_string(),
            name: "OAuth".to_string(),
            kind: AcpAuthMethodKind::Terminal,
            description: Some("在终端完成".to_string()),
            args: vec!["login".to_string()],
            env: BTreeMap::from([("AUTH_URL".to_string(), "https://example.test".to_string())]),
            login_command: None,
        };

        let value = serde_json::to_value(&method).expect("应可序列化");
        assert_eq!(value["kind"], "terminal");
        assert_eq!(value["args"][0], "login");

        let restored: AcpAuthMethod = serde_json::from_value(value).expect("应可反序列化");
        assert_eq!(restored, method);
    }

    fn auth_method(kind: AcpAuthMethodKind, args: &[&str]) -> AcpAuthMethod {
        AcpAuthMethod {
            id: "login".to_string(),
            name: "Login".to_string(),
            kind,
            args: args.iter().map(|value| value.to_string()).collect(),
            ..Default::default()
        }
    }

    #[test]
    fn login_invocation_appends_terminal_args() {
        let method = auth_method(AcpAuthMethodKind::Terminal, &["login"]);
        let invocation = login_invocation("node", &["agent.mjs".to_string()], &method)
            .expect("terminal 方式应可派生");

        assert_eq!(
            invocation.args,
            vec!["agent.mjs".to_string(), "login".to_string()]
        );
        assert_eq!(invocation.display, "node agent.mjs login");
    }

    #[test]
    fn login_invocation_uses_qoder_preset_and_keeps_version() {
        let method = auth_method(AcpAuthMethodKind::Agent, &[]);
        let args = vec![
            "-y".to_string(),
            "@qoder-ai/qodercli@1.1.98".to_string(),
            "--acp".to_string(),
        ];
        let invocation = login_invocation("npx.cmd", &args, &method).expect("qoder 预设应命中");

        assert_eq!(
            invocation.args,
            vec![
                "-y".to_string(),
                "@qoder-ai/qodercli@1.1.98".to_string(),
                "login".to_string()
            ]
        );
        assert_eq!(invocation.display, "npx.cmd -y @qoder-ai/qodercli@1.1.98 login");
        assert!(!invocation.args.iter().any(|arg| arg == "--acp"));
    }

    #[test]
    fn login_invocation_requires_known_agent_package() {
        let method = auth_method(AcpAuthMethodKind::Agent, &[]);
        assert!(login_invocation(
            "npx.cmd",
            &["-y".to_string(), "@acme/unknown@1.0.0".to_string()],
            &method
        )
        .is_none());

        let terminal = auth_method(AcpAuthMethodKind::Terminal, &[]);
        let invocation = login_invocation("agent", &[], &terminal).expect("terminal 无参数也可派生");
        assert_eq!(invocation.display, "agent");
    }

    #[test]
    fn login_invocation_quotes_arguments_with_spaces() {
        let method = auth_method(AcpAuthMethodKind::Terminal, &["--name", "hello world"]);
        let invocation = login_invocation("node", &[], &method).expect("应可派生");

        assert_eq!(invocation.display, "node --name \"hello world\"");
    }

    #[test]
    fn acp_probe_response_carries_auth_methods() {
        let capabilities = AcpCapabilities {
            auth_methods: vec![AcpAuthMethod {
                id: "gemini-api-key".to_string(),
                name: "Gemini API key".to_string(),
                ..Default::default()
            }],
            ..AcpCapabilities::default()
        };

        let response = AcpProbeResponse::new(capabilities, 42);

        assert_eq!(response.auth_methods.len(), 1);
        assert_eq!(response.auth_methods[0].id, "gemini-api-key");
    }
}
