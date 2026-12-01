//! 运行查询路由：最近运行列表、单次运行详情与人工审批应答。

use std::collections::HashMap;

use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::routing::get;
use axum::{Json, Router};
use serde_json::{json, Value};

use crate::domain::interaction::{InteractionDecision, InteractionRequest};
use crate::domain::run::{AgentRun, RunChanges, RunDetailResponse};
use crate::error::{AppError, AppResult};
use crate::routes::parse_json_body;
use crate::services::{parse_id, require_body, require_non_empty_string};
use crate::AppState;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/rooms/{id}/runs", get(list_runs))
        .route("/api/runs/active", get(list_active_runs))
        .route("/api/rooms/{id}/runs/{run_id}", get(get_run_detail))
        .route(
            "/api/rooms/{id}/runs/{run_id}/interactions",
            get(list_interactions).post(resolve_interaction),
        )
        .route(
            "/api/rooms/{id}/runs/{run_id}/cancel",
            axum::routing::post(cancel_run),
        )
        .route(
            "/api/rooms/{id}/runs/{run_id}/changes",
            get(get_run_changes),
        )
        .route(
            "/api/rooms/{id}/runs/{run_id}/revert",
            axum::routing::post(revert_run),
        )
}

async fn list_runs(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
) -> AppResult<Json<Vec<AgentRun>>> {
    Ok(Json(
        state
            .chat
            .list_runs(&id, query.get("limit").map(String::as_str))
            .await?,
    ))
}

/// 所有运行中的运行；只读，按 id 升序。
async fn list_active_runs(State(state): State<AppState>) -> AppResult<Json<Vec<AgentRun>>> {
    Ok(Json(state.chat.list_active_runs().await?))
}

async fn get_run_detail(
    State(state): State<AppState>,
    Path((id, run_id)): Path<(String, String)>,
) -> AppResult<Json<RunDetailResponse>> {
    Ok(Json(state.chat.get_run_detail(&id, &run_id).await?))
}

/// 该运行仍在等待的审批；运行结束或进程重启后返回空数组。
async fn list_interactions(
    State(state): State<AppState>,
    Path((id, run_id)): Path<(String, String)>,
) -> AppResult<Json<Vec<InteractionRequest>>> {
    let room_id = parse_id(&id)?;
    let run_id = parse_id(&run_id)?;
    Ok(Json(state.interactions.list(room_id, run_id)))
}

/// 请求停止运行；非 running 幂等返回当前记录。
async fn cancel_run(
    State(state): State<AppState>,
    Path((id, run_id)): Path<(String, String)>,
) -> AppResult<Json<AgentRun>> {
    Ok(Json(state.chat.cancel_run(&id, &run_id).await?))
}

/// 该运行的文件改动；无检查点时返回 `availability=unavailable`。
async fn get_run_changes(
    State(state): State<AppState>,
    Path((id, run_id)): Path<(String, String)>,
) -> AppResult<Json<RunChanges>> {
    Ok(Json(state.chat.get_run_changes(&id, &run_id).await?))
}

/// 回退到运行前快照；运行进行中或没有检查点返回 409。
async fn revert_run(
    State(state): State<AppState>,
    Path((id, run_id)): Path<(String, String)>,
) -> AppResult<Json<Value>> {
    let reverted = state.chat.revert_run(&id, &run_id).await?;
    Ok(Json(json!({ "reverted": reverted })))
}

async fn resolve_interaction(
    State(state): State<AppState>,
    Path((id, run_id)): Path<(String, String)>,
    body: Bytes,
) -> AppResult<Json<Value>> {
    let room_id = parse_id(&id)?;
    let run_id = parse_id(&run_id)?;
    let body = require_body(parse_json_body(&body)?)?;
    let interaction_id = require_non_empty_string(body.get("interactionId"), "interactionId")?;
    let action = require_non_empty_string(body.get("action"), "action")?;
    let decision = match action.as_str() {
        "select" => InteractionDecision::selected(require_non_empty_string(
            body.get("optionId"),
            "optionId",
        )?),
        "cancel" => InteractionDecision::Cancelled,
        other => {
            return Err(AppError::validation(format!(
                "未知的审批动作：{other}"
            )))
        }
    };
    state
        .interactions
        .resolve(room_id, run_id, &interaction_id, decision.clone())?;
    Ok(Json(json!({
        "resolved": true,
        "interactionId": interaction_id,
        "decision": decision,
    })))
}
