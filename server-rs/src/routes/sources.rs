//! 来源与候选薄路由：房间来源 CRUD、立即检查与候选决策。

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{json, Value};

use crate::domain::source::{IntakeCandidate, Source};
use crate::error::AppResult;
use crate::routes::parse_json_body;
use crate::AppState;

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/rooms/{id}/sources",
            get(list_sources).post(create_source),
        )
        .route(
            "/api/sources/{id}",
            axum::routing::patch(update_source).delete(delete_source),
        )
        .route("/api/sources/{id}/poll", post(poll_source))
        .route("/api/sources/{id}/candidates", get(list_candidates))
        .route("/api/intake-candidates/{id}/accept", post(accept_candidate))
        .route("/api/intake-candidates/{id}/ignore", post(ignore_candidate))
}

async fn list_sources(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> AppResult<Json<Vec<Source>>> {
    Ok(Json(state.source_service.list(&id).await?))
}

async fn create_source(
    State(state): State<AppState>,
    Path(id): Path<String>,
    body: Bytes,
) -> AppResult<(StatusCode, Json<Source>)> {
    let source = state
        .source_service
        .create(&id, parse_json_body(&body)?)
        .await?;
    Ok((StatusCode::CREATED, Json(source)))
}

async fn update_source(
    State(state): State<AppState>,
    Path(id): Path<String>,
    body: Bytes,
) -> AppResult<Json<Source>> {
    Ok(Json(
        state
            .source_service
            .update(&id, parse_json_body(&body)?)
            .await?,
    ))
}

async fn delete_source(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> AppResult<Json<Value>> {
    state.source_service.remove(&id).await?;
    Ok(Json(json!({ "removed": true })))
}

async fn poll_source(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> AppResult<Json<Value>> {
    let (source, report) = state.source_service.poll(&id).await?;
    Ok(Json(json!({ "source": source, "report": report })))
}

async fn list_candidates(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> AppResult<Json<Vec<IntakeCandidate>>> {
    Ok(Json(state.source_service.list_candidates(&id).await?))
}

async fn accept_candidate(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> AppResult<Json<Value>> {
    let decision = state.source_service.accept_candidate(&id).await?;
    Ok(Json(serde_json::to_value(decision)?))
}

async fn ignore_candidate(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> AppResult<Json<Value>> {
    let decision = state.source_service.ignore_candidate(&id).await?;
    Ok(Json(serde_json::to_value(decision)?))
}
