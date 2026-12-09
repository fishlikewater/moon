//! 自定义 ACP agent 注册表访问层。

use sqlx::SqlitePool;

use crate::db::Db;
use crate::domain::harness::{
    login_invocation, AcpAuthMethod, AcpCapabilities, CreateCustomHarnessInput, CustomHarness,
    UpdateCustomHarnessInput,
};
use crate::domain::now_ms;
use crate::error::AppResult;

const CUSTOM_HARNESS_COLUMNS: &str = "h.id, h.name, h.command, h.args_json, h.env_json, h.created_at,
    h.capabilities_json, h.probed_at, h.probe_error, h.probe_failed_at, h.auth_methods_json,
    (SELECT COUNT(*) FROM agents a WHERE a.custom_harness_id = h.id) AS agent_count";

/// 派生供应商桥接展示名；`agent_count` 同类的查询期字段，不落库。
fn derive_provider_bridge(command: &str, args: &[String]) -> Option<String> {
    crate::adapters::acp_provider::detect_bridge_kind(command, args).map(str::to_string)
}

#[derive(Debug, Clone)]
pub struct CustomHarnessStore {
    db: Db,
}

impl CustomHarnessStore {
    pub fn new(db: Db) -> Self {
        Self { db }
    }

    fn pool(&self) -> &SqlitePool {
        self.db.pool()
    }

    pub async fn create(&self, input: CreateCustomHarnessInput) -> AppResult<CustomHarness> {
        let created_at = now_ms();
        let args_json = serde_json::to_string(&input.args)?;
        let env_json = serde_json::to_string(&input.env)?;
        let result = sqlx::query(
            "INSERT INTO custom_harnesses (name, command, args_json, env_json, created_at)
             VALUES (?, ?, ?, ?, ?)",
        )
        .bind(&input.name)
        .bind(&input.command)
        .bind(args_json)
        .bind(env_json)
        .bind(created_at)
        .execute(self.pool())
        .await?;

        Ok(CustomHarness {
            provider_bridge: derive_provider_bridge(&input.command, &input.args),
            id: result.last_insert_rowid(),
            name: input.name,
            command: input.command,
            args: input.args,
            env: input.env,
            created_at,
            agent_count: 0,
            capabilities: None,
            probed_at: None,
            probe_error: None,
            probe_failed_at: None,
            auth_methods: Vec::new(),
        })
    }

    pub async fn get_by_id(&self, id: i64) -> AppResult<Option<CustomHarness>> {
        let row = sqlx::query_as::<_, CustomHarnessRow>(&format!(
            "SELECT {CUSTOM_HARNESS_COLUMNS} FROM custom_harnesses h WHERE h.id = ?"
        ))
        .bind(id)
        .fetch_optional(self.pool())
        .await?;

        row.map(map_row).transpose()
    }

    pub async fn list(&self) -> AppResult<Vec<CustomHarness>> {
        let rows = sqlx::query_as::<_, CustomHarnessRow>(&format!(
            "SELECT {CUSTOM_HARNESS_COLUMNS} FROM custom_harnesses h ORDER BY h.id"
        ))
        .fetch_all(self.pool())
        .await?;

        rows.into_iter().map(map_row).collect()
    }

    pub async fn update(
        &self,
        id: i64,
        patch: UpdateCustomHarnessInput,
    ) -> AppResult<Option<CustomHarness>> {
        let Some(existing) = self.get_by_id(id).await? else {
            return Ok(None);
        };

        let name = patch.name.unwrap_or_else(|| existing.name.clone());
        let command = patch.command.unwrap_or_else(|| existing.command.clone());
        let args = patch.args.unwrap_or_else(|| existing.args.clone());
        let env = patch.env.unwrap_or_else(|| existing.env.clone());
        let args_json = serde_json::to_string(&args)?;
        let env_json = serde_json::to_string(&env)?;

        sqlx::query(
            "UPDATE custom_harnesses
                SET name = ?, command = ?, args_json = ?, env_json = ?
              WHERE id = ?",
        )
        .bind(&name)
        .bind(&command)
        .bind(args_json)
        .bind(env_json)
        .bind(id)
        .execute(self.pool())
        .await?;

        let agent_count = self.count_agents_referencing(id).await?;

        // 登录命令由当前 command/args 派生；更新后必须重算，否则 PATCH 响应
        // 的 loginCommand 与随后 GET 不一致。
        let mut auth_methods = existing.auth_methods;
        for method in &mut auth_methods {
            method.login_command =
                login_invocation(&command, &args, method).map(|invocation| invocation.display);
        }

        Ok(Some(CustomHarness {
            provider_bridge: derive_provider_bridge(&command, &args),
            id,
            name,
            command,
            args,
            env,
            created_at: existing.created_at,
            agent_count,
            capabilities: existing.capabilities,
            probed_at: existing.probed_at,
            probe_error: existing.probe_error,
            probe_failed_at: existing.probe_failed_at,
            auth_methods,
        }))
    }

    /// 写入最近一次探测结果；同时清空上一次失败标记。
    pub async fn save_capabilities(
        &self,
        id: i64,
        capabilities: &AcpCapabilities,
        probed_at: i64,
    ) -> AppResult<bool> {
        let capabilities_json = serde_json::to_string(capabilities)?;
        let auth_methods_json = serde_json::to_string(&capabilities.auth_methods)?;
        let result = sqlx::query(
            "UPDATE custom_harnesses
                SET capabilities_json = ?, probed_at = ?, probe_error = NULL, probe_failed_at = NULL,
                    auth_methods_json = ?
              WHERE id = ?",
        )
        .bind(capabilities_json)
        .bind(probed_at)
        .bind(auth_methods_json)
        .bind(id)
        .execute(self.pool())
        .await?;
        Ok(result.rows_affected() > 0)
    }

    /// 写入最近一次探测失败的分类原因；成功快照保持不变，便于对比修复效果。
    ///
    /// `auth_methods` 为 `None` 时保留旧声明（预检失败、握手超时没有新宣告）。
    pub async fn save_probe_failure(
        &self,
        id: i64,
        error: &str,
        failed_at: i64,
        auth_methods: Option<&[AcpAuthMethod]>,
    ) -> AppResult<bool> {
        let auth_methods_json = auth_methods
            .map(serde_json::to_string)
            .transpose()?;
        let result = sqlx::query(
            "UPDATE custom_harnesses
                SET probe_error = ?, probe_failed_at = ?,
                    auth_methods_json = COALESCE(?, auth_methods_json)
              WHERE id = ?",
        )
        .bind(error)
        .bind(failed_at)
        .bind(auth_methods_json)
        .bind(id)
        .execute(self.pool())
        .await?;
        Ok(result.rows_affected() > 0)
    }

    /// 只更新认证声明，不动探测成功/失败状态。
    pub async fn save_auth_methods(
        &self,
        id: i64,
        auth_methods: &[AcpAuthMethod],
    ) -> AppResult<bool> {
        let auth_methods_json = serde_json::to_string(auth_methods)?;
        let result = sqlx::query(
            "UPDATE custom_harnesses SET auth_methods_json = ? WHERE id = ?",
        )
        .bind(auth_methods_json)
        .bind(id)
        .execute(self.pool())
        .await?;
        Ok(result.rows_affected() > 0)
    }

    pub async fn delete(&self, id: i64) -> AppResult<bool> {
        let result = sqlx::query("DELETE FROM custom_harnesses WHERE id = ?")
            .bind(id)
            .execute(self.pool())
            .await?;
        Ok(result.rows_affected() > 0)
    }

    /// 引用该定义的智能体数量；删除前由服务层检查。
    pub async fn count_agents_referencing(&self, id: i64) -> AppResult<i64> {
        let count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM agents WHERE custom_harness_id = ?",
        )
        .bind(id)
        .fetch_one(self.pool())
        .await?;
        Ok(count)
    }
}

#[derive(sqlx::FromRow)]
struct CustomHarnessRow {
    id: i64,
    name: String,
    command: String,
    args_json: String,
    env_json: String,
    created_at: i64,
    capabilities_json: Option<String>,
    probed_at: Option<i64>,
    probe_error: Option<String>,
    probe_failed_at: Option<i64>,
    auth_methods_json: Option<String>,
    agent_count: i64,
}

fn map_row(row: CustomHarnessRow) -> AppResult<CustomHarness> {
    let args: Vec<String> = serde_json::from_str(&row.args_json).map_err(|_| {
        crate::error::AppError::internal(format!(
            "custom_harnesses.args_json 不是合法 JSON 数组：id={}",
            row.id
        ))
    })?;
    let env: std::collections::BTreeMap<String, String> =
        serde_json::from_str(&row.env_json).map_err(|_| {
            crate::error::AppError::internal(format!(
                "custom_harnesses.env_json 不是合法 JSON 对象：id={}",
                row.id
            ))
        })?;

    let capabilities = row
        .capabilities_json
        .as_deref()
        .map(serde_json::from_str::<AcpCapabilities>)
        .transpose()
        .map_err(|_| {
            crate::error::AppError::internal(format!(
                "custom_harnesses.capabilities_json 不是合法能力快照：id={}",
                row.id
            ))
        })?;

    let mut auth_methods = row
        .auth_methods_json
        .as_deref()
        .map(serde_json::from_str::<Vec<AcpAuthMethod>>)
        .transpose()
        .map_err(|_| {
            crate::error::AppError::internal(format!(
                "custom_harnesses.auth_methods_json 不是合法的认证方式数组：id={}",
                row.id
            ))
        })?
        .unwrap_or_default();
    for method in &mut auth_methods {
        method.login_command =
            login_invocation(&row.command, &args, method).map(|invocation| invocation.display);
    }
    let provider_bridge = derive_provider_bridge(&row.command, &args);

    Ok(CustomHarness {
        provider_bridge,
        id: row.id,
        name: row.name,
        command: row.command,
        args,
        env,
        created_at: row.created_at,
        agent_count: row.agent_count,
        capabilities,
        probed_at: row.probed_at,
        probe_error: row.probe_error,
        probe_failed_at: row.probe_failed_at,
        auth_methods,
    })
}
