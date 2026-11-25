//! 工作流定义与运行端点。

use std::collections::HashMap;

use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::Value;

use crate::domain::workflow::{WorkflowDefinition, WorkflowRun, WorkflowRunDetail};
use crate::error::{AppError, AppResult};
use crate::routes::parse_json_body;
use crate::AppState;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/workflows", get(list_definitions))
        .route("/api/workflows/runs", get(list_runs))
        .route("/api/workflows/runs/{id}", get(get_run))
        .route("/api/workflows/runs/{id}/resume", post(resume_run))
        .route("/api/workflows/runs/{id}/cancel", post(cancel_run))
        .route("/api/workflows/{name}/runs", post(start_run))
}

async fn list_definitions(State(state): State<AppState>) -> Json<Vec<WorkflowDefinition>> {
    Json(state.workflow_service.definitions().await)
}

async fn start_run(
    State(state): State<AppState>,
    Path(name): Path<String>,
    body: Bytes,
) -> AppResult<(StatusCode, Json<WorkflowRun>)> {
    let body = parse_json_body(&body)?;
    let room_id = match body.get("roomId") {
        Some(Value::Number(number)) => number.to_string(),
        Some(Value::String(value)) => value.clone(),
        Some(_) => return Err(AppError::validation("roomId 必须是正整数")),
        None => return Err(AppError::validation("roomId 必填")),
    };
    let payload = body.get("payload").cloned().unwrap_or(Value::Null);
    let run = state
        .workflow_service
        .start(&name, &room_id, payload)
        .await?;
    Ok((StatusCode::CREATED, Json(run)))
}

async fn list_runs(
    State(state): State<AppState>,
    Query(query): Query<HashMap<String, String>>,
) -> AppResult<Json<Vec<WorkflowRun>>> {
    Ok(Json(
        state
            .workflow_service
            .list_runs(
                query.get("roomId").map(String::as_str),
                query.get("limit").map(String::as_str),
            )
            .await?,
    ))
}

async fn get_run(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> AppResult<Json<WorkflowRunDetail>> {
    Ok(Json(state.workflow_service.get_run(&id).await?))
}

async fn resume_run(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> AppResult<(StatusCode, Json<WorkflowRun>)> {
    Ok((
        StatusCode::ACCEPTED,
        Json(state.workflow_service.resume(&id).await?),
    ))
}

async fn cancel_run(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> AppResult<(StatusCode, Json<WorkflowRun>)> {
    Ok((
        StatusCode::ACCEPTED,
        Json(state.workflow_service.cancel(&id).await?),
    ))
}
