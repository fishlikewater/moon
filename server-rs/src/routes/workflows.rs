//! 工作流定义与运行端点。

use std::collections::HashMap;

use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use serde_json::Value;

use crate::domain::workflow::{
    WorkflowDefinition, WorkflowRun, WorkflowRunDetail, WorkflowTrigger, WorkflowTriggerCreated,
    WorkflowTriggerResult,
};
use crate::error::{AppError, AppResult};
use crate::routes::parse_json_body;
use crate::AppState;

/// 工作流触发器请求头；不进 URL，避免写入访问日志与代理历史。
pub const TRIGGER_TOKEN_HEADER: &str = "x-moon-trigger-token";
/// 可选投递幂等键。
pub const TRIGGER_DELIVERY_HEADER: &str = "x-moon-delivery";

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/workflows", get(list_definitions))
        .route("/api/workflows/runs", get(list_runs))
        .route("/api/workflows/runs/{id}", get(get_run))
        .route("/api/workflows/runs/{id}/resume", post(resume_run))
        .route("/api/workflows/runs/{id}/cancel", post(cancel_run))
        .route("/api/workflows/runs/{id}/answer", post(answer_run))
        .route("/api/workflows/runs/{id}/signal", post(signal_run))
        .route("/api/workflows/{name}/runs", post(start_run))
        .route("/api/workflows/trigger", post(trigger_workflow))
        .route(
            "/api/rooms/{id}/workflow-triggers",
            get(list_triggers).post(create_trigger),
        )
        .route("/api/workflow-triggers/{id}", delete(remove_trigger))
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

async fn answer_run(
    State(state): State<AppState>,
    Path(id): Path<String>,
    body: Bytes,
) -> AppResult<(StatusCode, Json<WorkflowRun>)> {
    Ok((
        StatusCode::ACCEPTED,
        Json(
            state
                .workflow_service
                .answer(&id, &parse_json_body(&body)?)
                .await?,
        ),
    ))
}

async fn signal_run(
    State(state): State<AppState>,
    Path(id): Path<String>,
    body: Bytes,
) -> AppResult<(StatusCode, Json<WorkflowRun>)> {
    Ok((
        StatusCode::ACCEPTED,
        Json(
            state
                .workflow_service
                .signal(&id, &parse_json_body(&body)?)
                .await?,
        ),
    ))
}

async fn create_trigger(
    State(state): State<AppState>,
    Path(id): Path<String>,
    body: Bytes,
) -> AppResult<(StatusCode, Json<WorkflowTriggerCreated>)> {
    Ok((
        StatusCode::CREATED,
        Json(
            state
                .workflow_trigger_service
                .create(&id, &parse_json_body(&body)?)
                .await?,
        ),
    ))
}

async fn list_triggers(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> AppResult<Json<Vec<WorkflowTrigger>>> {
    Ok(Json(state.workflow_trigger_service.list(&id).await?))
}

async fn remove_trigger(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> AppResult<StatusCode> {
    state.workflow_trigger_service.remove(&id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// 公开触发：凭据只从请求头读取；固定版本由 service 保证。
async fn trigger_workflow(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> AppResult<(StatusCode, Json<WorkflowTriggerResult>)> {
    let token = header_str(&headers, TRIGGER_TOKEN_HEADER)
        .ok_or_else(|| AppError::unauthorized("缺少或无效的触发器令牌"))?;
    let delivery = header_str(&headers, TRIGGER_DELIVERY_HEADER);
    let payload = parse_json_body(&body)?;
    let outcome = state
        .workflow_trigger_service
        .trigger(token, delivery, payload)
        .await?;
    let status = if outcome.duplicate {
        StatusCode::OK
    } else {
        StatusCode::ACCEPTED
    };
    Ok((status, Json(outcome)))
}

fn header_str<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers.get(name).and_then(|value| value.to_str().ok())
}
