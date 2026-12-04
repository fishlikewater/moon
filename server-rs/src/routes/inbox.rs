//! 收件箱路由：列表、侧栏计数与 done/snooze 动作。
//!
//! 分区与动作合法性由 `InboxService` 判定；路由只解析路径与 `until`。

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::routing::{get, post};
use axum::{Json, Router};

use crate::domain::inbox::{InboxCounts, InboxItem, InboxResponse, SnoozeUntil};
use crate::error::{AppError, AppResult};
use crate::routes::parse_json_body;
use crate::AppState;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/inbox", get(list_inbox))
        .route("/api/inbox/counts", get(inbox_counts))
        .route("/api/inbox/{key}/done", post(mark_inbox_done))
        .route("/api/inbox/{key}/snooze", post(snooze_inbox_item))
}

async fn list_inbox(State(state): State<AppState>) -> AppResult<Json<InboxResponse>> {
    Ok(Json(state.inbox_service.list().await?))
}

async fn inbox_counts(State(state): State<AppState>) -> AppResult<Json<InboxCounts>> {
    Ok(Json(state.inbox_service.counts().await?))
}

async fn mark_inbox_done(
    State(state): State<AppState>,
    Path(key): Path<String>,
) -> AppResult<Json<InboxItem>> {
    Ok(Json(state.inbox_service.mark_done(&key).await?))
}

async fn snooze_inbox_item(
    State(state): State<AppState>,
    Path(key): Path<String>,
    body: Bytes,
) -> AppResult<Json<InboxItem>> {
    let payload = parse_json_body(&body)?;
    let raw = payload
        .get("until")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| AppError::validation("until 必须是 1h | tomorrow | next_week"))?;
    let until = SnoozeUntil::parse(raw)
        .ok_or_else(|| AppError::validation("until 必须是 1h | tomorrow | next_week"))?;
    Ok(Json(state.inbox_service.snooze(&key, until).await?))
}
