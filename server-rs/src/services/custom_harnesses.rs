//! 自定义 ACP agent 注册表业务规则。
//!
//! 入参形状校验、name/command 非空约束与「被引用删除 → 409」都在此层成立；
//! 路由只做参数转发与状态码编排，store 只负责持久化。

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Duration;

use serde_json::{Map, Value};

use crate::adapters::acp::{probe_capabilities, probe_capabilities_with_auth, AuthStep};
use crate::domain::harness::{
    login_invocation, AcpAuthMethod, AcpAuthMethodKind, AcpProbeResponse, CreateCustomHarnessInput,
    CustomHarness, CustomHarnessLoginResponse, ProbeFailure, UpdateCustomHarnessInput,
};
use crate::domain::now_ms;
use crate::error::{AppError, AppResult};
use crate::services::require_non_empty_string;
use crate::store::CustomHarnessStore;

/// 能力探测默认上限：npx 首次下载与 CLI 冷启动可能超过 15 秒，默认放宽到 120 秒。
pub const PROBE_TIMEOUT_SECS: u64 = 120;
/// 显式 `timeoutSecs` 的硬上限，与默认值一致。
pub const MAX_PROBE_TIMEOUT_SECS: u64 = 120;
/// 客户端认证步骤默认上限；部分 agent（Qoder 实测）会挂起，超时后降级到终端登录。
pub const AUTH_TIMEOUT_SECS: u64 = 60;
/// 显式认证超时上限。
pub const MAX_AUTH_TIMEOUT_SECS: u64 = 60;

pub struct CustomHarnessService {
    store: CustomHarnessStore,
}

impl CustomHarnessService {
    pub fn new(store: CustomHarnessStore) -> Self {
        Self { store }
    }

    pub async fn list(&self) -> AppResult<Vec<CustomHarness>> {
        self.store.list().await
    }

    pub async fn get(&self, id: i64) -> AppResult<CustomHarness> {
        self.store
            .get_by_id(id)
            .await?
            .ok_or_else(|| AppError::not_found(format!("自定义 ACP agent 不存在：{id}")))
    }

    pub async fn create(&self, body: Map<String, Value>) -> AppResult<CustomHarness> {
        let name = require_non_empty_string(body.get("name"), "name")?;
        let command = require_non_empty_string(body.get("command"), "command")?;
        CustomHarness::validate_name(&name)?;
        CustomHarness::validate_command(&command)?;
        let args = parse_args(body.get("args"))?;
        let env = parse_env(body.get("env"))?;

        self.store
            .create(CreateCustomHarnessInput {
                name,
                command,
                args,
                env,
            })
            .await
    }

    pub async fn update(&self, id: i64, body: Map<String, Value>) -> AppResult<CustomHarness> {
        let mut patch = UpdateCustomHarnessInput::default();
        if let Some(value) = body.get("name") {
            let name = require_non_empty_string(Some(value), "name")?;
            CustomHarness::validate_name(&name)?;
            patch.name = Some(name);
        }
        if let Some(value) = body.get("command") {
            let command = require_non_empty_string(Some(value), "command")?;
            CustomHarness::validate_command(&command)?;
            patch.command = Some(command);
        }
        if let Some(value) = body.get("args") {
            patch.args = Some(parse_args(Some(value))?);
        }
        if let Some(value) = body.get("env") {
            patch.env = Some(parse_env(Some(value))?);
        }

        self.store
            .update(id, patch)
            .await?
            .ok_or_else(|| AppError::not_found(format!("自定义 ACP agent 不存在：{id}")))
    }

    /// 删除被智能体引用的定义时返回 409。
    pub async fn remove(&self, id: i64) -> AppResult<()> {
        let referenced = self.store.count_agents_referencing(id).await?;
        if referenced > 0 {
            return Err(AppError::constraint(format!(
                "自定义 ACP agent 正被 {referenced} 个智能体引用，请先修改对应智能体的 harness"
            )));
        }
        let deleted = self.store.delete(id).await?;
        if !deleted {
            return Err(AppError::not_found(format!(
                "自定义 ACP agent 不存在：{id}"
            )));
        }
        Ok(())
    }

    /// 探测 agent 自报的模型与模式；预检失败不 spawn，失败原因（含分类）落库。
    ///
    /// `timeout_secs` 缺省 120 秒，显式值钳制在 1–120 秒（npx 冷启动场景）。
    /// 成功清空失败标记；失败统一在本层落库，保留旧能力快照。
    pub async fn probe(
        &self,
        id: i64,
        timeout_secs: Option<u64>,
    ) -> AppResult<AcpProbeResponse> {
        let harness = self.get(id).await?;
        match self.probe_inner(&harness, timeout_secs).await {
            Ok(response) => Ok(response),
            Err(failure) => {
                let message = truncate_probe_error(&failure.error.message);
                let declarations = (!failure.auth_methods.is_empty())
                    .then_some(failure.auth_methods.as_slice());
                self.store
                    .save_probe_failure(id, &message, now_ms(), declarations)
                    .await?;
                Err(failure.error)
            }
        }
    }

    async fn probe_inner(
        &self,
        harness: &CustomHarness,
        timeout_secs: Option<u64>,
    ) -> Result<AcpProbeResponse, ProbeFailure> {
        // 预检失败不需要启动 agent：秒级返回结构化原因（issues 数组）。
        let preflight = crate::adapters::acp_preflight::check_command(&harness.command);
        if !preflight.is_ok() {
            let issues = serde_json::to_value(&preflight.issues).unwrap_or(Value::Null);
            let message = truncate_probe_error(&preflight.message());
            return Err(ProbeFailure {
                error: AppError::validation(message).with_details(serde_json::json!({
                    "issues": issues,
                })),
                auth_methods: Vec::new(),
            });
        }
        let timeout = Duration::from_secs(probe_timeout_secs(timeout_secs));
        let workspace_dir = std::env::current_dir()
            .map(|path| path.to_string_lossy().into_owned())
            .unwrap_or_else(|_| ".".to_string());
        let capabilities = probe_capabilities(harness, &workspace_dir, timeout).await?;
        let probed_at = now_ms();
        let declarations = capabilities.auth_methods.clone();
        self.store
            .save_capabilities(harness.id, &capabilities, probed_at)
            .await
            .map_err(|error| ProbeFailure {
                error,
                auth_methods: declarations,
            })?;
        Ok(AcpProbeResponse::new(capabilities, probed_at))
    }

    /// 在可见终端中运行登录命令；命令只从条目声明派生，不接受调用方参数。
    pub async fn login(&self, id: i64, method_id: &str) -> AppResult<CustomHarnessLoginResponse> {
        let harness = self.get(id).await?;
        let method = harness
            .auth_methods
            .iter()
            .find(|method| method.id == method_id)
            .ok_or_else(|| {
                AppError::validation(format!("该条目未声明认证方式：{method_id}"))
            })?;
        let invocation = login_invocation(&harness.command, &harness.args, method).ok_or_else(
            || {
                AppError::constraint(
                    "该认证方式没有可用的终端登录命令，请按认证方式描述手动登录",
                )
            },
        )?;
        let (program, source) = crate::adapters::acp::resolved_program(&harness.command);
        let workspace_dir = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        let child = crate::process::spawn_visible(
            &program,
            &invocation.args,
            &harness.env,
            &workspace_dir,
        )
        .map_err(|error| {
            AppError::harness_run_failed(format!(
                "无法打开登录终端（程序 {program}，来源 {source}）：{error}"
            ))
        })?;
        let pid = child.id().unwrap_or(0);
        // 不等待用户完成登录；后台回收子进程，避免僵尸。
        tokio::spawn(async move {
            let mut child = child;
            let _ = child.wait().await;
        });
        Ok(CustomHarnessLoginResponse {
            pid,
            command: invocation.display,
        })
    }

    /// 让 agent 在客户端内完成认证，随后在同一进程内创建会话并落库能力。
    pub async fn authenticate(
        &self,
        id: i64,
        method_id: Option<&str>,
        timeout_secs: Option<u64>,
    ) -> AppResult<AcpProbeResponse> {
        let harness = self.get(id).await?;
        let method = select_agent_method(&harness, method_id)?;
        let auth_timeout = Duration::from_secs(auth_timeout_secs(timeout_secs));
        let workspace_dir = std::env::current_dir()
            .map(|path| path.to_string_lossy().into_owned())
            .unwrap_or_else(|_| ".".to_string());
        let capabilities = match probe_capabilities_with_auth(
            &harness,
            &workspace_dir,
            Duration::from_secs(probe_timeout_secs(None)),
            Some(AuthStep {
                method_id: method.id.clone(),
                timeout: auth_timeout,
            }),
        )
        .await
        {
            Ok(capabilities) => capabilities,
            Err(failure) => {
                // 认证失败不落探测失败快照；但 initialize 已宣告的认证方式要保留，
                // 否则引导按钮会消失，重试只能靠再探测一次。
                if !failure.auth_methods.is_empty() {
                    let _ = self
                        .store
                        .save_auth_methods(harness.id, &failure.auth_methods)
                        .await;
                }
                return Err(failure.error);
            }
        };
        let probed_at = now_ms();
        self.store
            .save_capabilities(harness.id, &capabilities, probed_at)
            .await?;
        Ok(AcpProbeResponse::new(capabilities, probed_at))
    }
}

/// 选定可自动认证的 agent 方式：显式 id 必须已声明且不是 terminal；
/// 省略 id 时要求恰好一个 agent 方式。
fn select_agent_method<'a>(
    harness: &'a CustomHarness,
    method_id: Option<&str>,
) -> AppResult<&'a AcpAuthMethod> {
    match method_id {
        Some(id) => {
            let method = harness
                .auth_methods
                .iter()
                .find(|method| method.id == id)
                .ok_or_else(|| AppError::validation(format!("该条目未声明认证方式：{id}")))?;
            if method.kind != AcpAuthMethodKind::Agent {
                return Err(AppError::validation(
                    "该认证方式需要在终端完成，请使用终端登录",
                ));
            }
            Ok(method)
        }
        None => {
            let mut agents = harness
                .auth_methods
                .iter()
                .filter(|method| method.kind == AcpAuthMethodKind::Agent);
            let Some(first) = agents.next() else {
                return Err(AppError::validation("该条目没有可自动完成的认证方式"));
            };
            if agents.next().is_some() {
                return Err(AppError::validation("该条目有多个认证方式，请指定 methodId"));
            }
            Ok(first)
        }
    }
}

fn auth_timeout_secs(raw: Option<u64>) -> u64 {
    raw.unwrap_or(AUTH_TIMEOUT_SECS)
        .clamp(1, MAX_AUTH_TIMEOUT_SECS)
}

fn parse_args(value: Option<&Value>) -> AppResult<Vec<String>> {
    match value {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(items)) => {
            let mut args = Vec::with_capacity(items.len());
            for item in items {
                let Some(raw) = item.as_str() else {
                    return Err(AppError::validation("args 必须是字符串数组"));
                };
                args.push(raw.to_string());
            }
            Ok(args)
        }
        Some(_) => Err(AppError::validation("args 必须是字符串数组")),
    }
}

fn parse_env(value: Option<&Value>) -> AppResult<BTreeMap<String, String>> {
    match value {
        None | Some(Value::Null) => Ok(BTreeMap::new()),
        Some(Value::Object(map)) => {
            let mut env = BTreeMap::new();
            for (key, item) in map {
                let Some(raw) = item.as_str() else {
                    return Err(AppError::validation(format!(
                        "env 的值必须是字符串：{key}"
                    )));
                };
                env.insert(key.clone(), raw.to_string());
            }
            Ok(env)
        }
        Some(_) => Err(AppError::validation("env 必须是字符串到字符串的对象")),
    }
}

/// 探测失败文案截断：按字符截断到 200，避免 stderr 摘要撑爆徽标与列表。
/// 运行认证失败回写复用同一契约。
pub(crate) fn truncate_probe_error(message: &str) -> String {
    const LIMIT: usize = 200;
    let trimmed = message.trim();
    if trimmed.chars().count() <= LIMIT {
        return trimmed.to_string();
    }
    let truncated: String = trimmed.chars().take(LIMIT).collect();
    format!("{truncated}…")
}

/// 探测超时钳制：缺省 120 秒，下界 1 秒、上界 120 秒。
fn probe_timeout_secs(raw: Option<u64>) -> u64 {
    raw.unwrap_or(PROBE_TIMEOUT_SECS)
        .clamp(1, MAX_PROBE_TIMEOUT_SECS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn probe_timeout_secs_clamps_to_bounds() {
        assert_eq!(probe_timeout_secs(None), 120);
        assert_eq!(probe_timeout_secs(Some(0)), 1);
        assert_eq!(probe_timeout_secs(Some(90)), 90);
        assert_eq!(probe_timeout_secs(Some(999)), 120);
    }

    #[test]
    fn auth_timeout_secs_defaults_to_60_and_clamps() {
        assert_eq!(auth_timeout_secs(None), 60);
        assert_eq!(auth_timeout_secs(Some(0)), 1);
        assert_eq!(auth_timeout_secs(Some(5)), 5);
        assert_eq!(auth_timeout_secs(Some(999)), 60);
    }

    #[test]
    fn truncate_probe_error_keeps_first_200_chars() {
        let long = "长".repeat(260);
        let truncated = truncate_probe_error(&long);
        assert!(truncated.chars().count() == 201, "200 字符 + 省略号");
        assert!(truncated.ends_with('…'));
    }
}
