//! 通知路由：按时间水位增量返回运行与交互提醒。

use std::collections::HashMap;

use axum::extract::{Query, State};
use axum::routing::get;
use axum::{Json, Router};

use crate::domain::notification::NotificationList;
use crate::error::{AppError, AppResult};
use crate::AppState;

pub fn router() -> Router<AppState> {
    Router::new().route("/api/notifications", get(list_notifications))
}

async fn list_notifications(
    State(state): State<AppState>,
    Query(query): Query<HashMap<String, String>>,
) -> AppResult<Json<NotificationList>> {
    let since = match query.get("since") {
        None => 0,
        Some(raw) => raw
            .parse::<i64>()
            .ok()
            .filter(|value| *value >= 0)
            .ok_or_else(|| AppError::validation("since 必须是非负整数"))?,
    };
    Ok(Json(state.notification_service.list(since).await?))
}
