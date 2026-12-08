//! 智能体工作方法与长期记忆路由。
//!
//! 只接受固定 section（`rules` / `memory`），不接受任何路径或文件名参数；
//! 读取、校验与写入全部由 `AgentProfileService` 承担。

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::routing::get;
use axum::{Json, Router};
use serde::Serialize;
use serde_json::{Map, Value};

use crate::domain::agent::Agent;
use crate::error::{AppError, AppResult};
use crate::routes::parse_json_body;
use crate::services::agent_profile::{AgentProfile, ProfileFile};
use crate::services::parse_id;
use crate::AppState;

pub fn router() -> Router<AppState> {
    Router::new().route(
        "/api/agents/{id}/profile",
        get(get_profile).put(put_profile),
    )
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AgentProfileResponse {
    agent_id: i64,
    agent_name: String,
    home_dir: String,
    rules: ProfileFile,
    memory: ProfileFile,
}

async fn get_profile(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> AppResult<Json<AgentProfileResponse>> {
    let agent = require_editable_agent(&state, &id).await?;
    let profile = state.agent_profile_service.load(agent.id).await?;
    Ok(Json(response(&state, &agent, profile)))
}

async fn put_profile(
    State(state): State<AppState>,
    Path(id): Path<String>,
    body: Bytes,
) -> AppResult<Json<AgentProfileResponse>> {
    let agent = require_editable_agent(&state, &id).await?;
    let body = match parse_json_body(&body)? {
        Value::Object(map) => map,
        _ => return Err(AppError::validation("请求体必须是 JSON 对象")),
    };
    let rules = optional_string(&body, "rules")?;
    let memory = optional_string(&body, "memory")?;
    if rules.is_none() && memory.is_none() {
        return Err(AppError::validation("至少提供 rules 或 memory"));
    }
    let profile = state
        .agent_profile_service
        .save(agent.id, rules, memory)
        .await?;
    Ok(Json(response(&state, &agent, profile)))
}

fn optional_string(body: &Map<String, Value>, key: &str) -> AppResult<Option<String>> {
    match body.get(key) {
        None => Ok(None),
        Some(Value::String(value)) => Ok(Some(value.clone())),
        Some(_) => Err(AppError::validation(format!("{key} 必须是字符串"))),
    }
}

pub(crate) async fn require_editable_agent(state: &AppState, raw_id: &str) -> AppResult<Agent> {
    let id = parse_id(raw_id)?;
    let agent = state
        .agent_service
        .list()
        .await?
        .into_iter()
        .find(|agent| agent.id == id)
        .ok_or_else(|| AppError::not_found(format!("智能体不存在：{id}")))?;
    if agent.builtin_role.is_some() {
        return Err(AppError::validation("内置主持人没有工作方法"));
    }
    Ok(agent)
}

fn response(state: &AppState, agent: &Agent, profile: AgentProfile) -> AgentProfileResponse {
    AgentProfileResponse {
        agent_id: agent.id,
        agent_name: agent.name.clone(),
        home_dir: state
            .agent_profile_service
            .home_dir(agent.id)
            .to_string_lossy()
            .into_owned(),
        rules: profile.rules,
        memory: profile.memory,
    }
}
