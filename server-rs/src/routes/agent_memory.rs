//! 受控记忆条目路由。
//!
//! 写入、审计列表与撤销；校验与上限由 `AgentMemoryService` 承担。
//! 只接受固定字段，不接受任意路径或文件名。

use std::collections::HashMap;

use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{Map, Value};

use crate::domain::memory::AgentMemoryEntry;
use crate::error::{AppError, AppResult};
use crate::routes::agent_profile::require_editable_agent;
use crate::routes::parse_json_body;
use crate::services::parse_id;
use crate::AppState;

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/agents/{id}/memories",
            get(list_memories).post(add_memory),
        )
        .route(
            "/api/agents/{id}/memories/{entry_id}/revoke",
            post(revoke_memory),
        )
}

async fn list_memories(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
) -> AppResult<Json<Vec<AgentMemoryEntry>>> {
    let agent = require_editable_agent(&state, &id).await?;
    let include_revoked = matches!(
        query.get("includeRevoked").map(String::as_str),
        Some("1" | "true")
    );
    let entries = state
        .agent_memory_service
        .list(agent.id, include_revoked)
        .await?;
    Ok(Json(entries))
}

async fn add_memory(
    State(state): State<AppState>,
    Path(id): Path<String>,
    body: Bytes,
) -> AppResult<(StatusCode, Json<AgentMemoryEntry>)> {
    let agent = require_editable_agent(&state, &id).await?;
    let body = match parse_json_body(&body)? {
        Value::Object(map) => map,
        _ => return Err(AppError::validation("请求体必须是 JSON 对象")),
    };
    let content = required_string(&body, "content")?;
    let source = optional_string(&body, "source")?;
    let run_id = optional_id(&body, "runId")?;
    let created_by = optional_string(&body, "createdBy")?;
    let entry = state
        .agent_memory_service
        .add(agent.id, content, source, run_id, created_by)
        .await?;
    Ok((StatusCode::CREATED, Json(entry)))
}

async fn revoke_memory(
    State(state): State<AppState>,
    Path((id, entry_id)): Path<(String, String)>,
    body: Bytes,
) -> AppResult<Json<AgentMemoryEntry>> {
    let agent = require_editable_agent(&state, &id).await?;
    let entry_id = parse_id(&entry_id)?;
    let body = match parse_json_body(&body)? {
        Value::Object(map) => map,
        _ => return Err(AppError::validation("请求体必须是 JSON 对象")),
    };
    let reason = optional_string(&body, "reason")?;
    let entry = state
        .agent_memory_service
        .revoke(agent.id, entry_id, reason)
        .await?;
    Ok(Json(entry))
}

fn required_string<'a>(body: &'a Map<String, Value>, key: &str) -> AppResult<&'a str> {
    match body.get(key) {
        Some(Value::String(value)) => Ok(value),
        Some(_) => Err(AppError::validation(format!("{key} 必须是字符串"))),
        None => Err(AppError::validation(format!("缺少 {key}"))),
    }
}

fn optional_string<'a>(body: &'a Map<String, Value>, key: &str) -> AppResult<Option<&'a str>> {
    match body.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(value)) => Ok(Some(value)),
        Some(_) => Err(AppError::validation(format!("{key} 必须是字符串"))),
    }
}

fn optional_id(body: &Map<String, Value>, key: &str) -> AppResult<Option<i64>> {
    match body.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(number)) => number
            .as_i64()
            .filter(|value| *value > 0)
            .map(Some)
            .ok_or_else(|| AppError::validation(format!("{key} 必须是正整数"))),
        Some(_) => Err(AppError::validation(format!("{key} 必须是正整数"))),
    }
}
