//! 房间 webhook 管理与公开触发路由。

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{delete, get, post};
use axum::{Json, Router};

use crate::domain::webhook::{RoomWebhook, WebhookCreated, WebhookTriggerResult};
use crate::error::{AppError, AppResult};
use crate::routes::parse_json_body;
use crate::store::callbacks::CallbackDelivery;
use crate::AppState;

/// 触发凭据请求头；不进 URL，避免写入访问日志与代理历史。
pub const TOKEN_HEADER: &str = "x-moon-webhook-token";
/// 可选投递幂等键。
pub const DELIVERY_HEADER: &str = "x-moon-delivery";

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/rooms/{id}/webhooks", get(list_webhooks).post(create_webhook))
        .route("/api/webhooks/{id}", delete(remove_webhook))
        .route("/api/webhooks/trigger", post(trigger_webhook))
        .route("/api/rooms/{id}/callbacks", get(list_callbacks))
}

async fn create_webhook(
    State(state): State<AppState>,
    Path(id): Path<String>,
    body: Bytes,
) -> AppResult<(StatusCode, Json<WebhookCreated>)> {
    let created = state
        .webhook_service
        .create(&id, &parse_json_body(&body)?)
        .await?;
    Ok((StatusCode::CREATED, Json(created)))
}

async fn list_webhooks(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> AppResult<Json<Vec<RoomWebhook>>> {
    Ok(Json(state.webhook_service.list(&id).await?))
}

async fn remove_webhook(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> AppResult<StatusCode> {
    state.webhook_service.remove(&id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// 终态回调投递记录；只读，密钥字段已被序列化跳过。
async fn list_callbacks(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> AppResult<Json<Vec<CallbackDelivery>>> {
    let room_id = crate::services::parse_id(&id)?;
    if state.room_store.get_by_id(room_id).await?.is_none() {
        return Err(AppError::not_found(format!("房间不存在：{room_id}")));
    }
    Ok(Json(state.callback_service.list_by_room(&id).await?))
}

/// 公开触发：凭据只从请求头读取；成功后由路由启动编排。
async fn trigger_webhook(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> AppResult<(StatusCode, Json<WebhookTriggerResult>)> {
    let token = header_str(&headers, TOKEN_HEADER)
        .ok_or_else(|| AppError::unauthorized("缺少或无效的 webhook 令牌"))?;
    let delivery = header_str(&headers, DELIVERY_HEADER);
    let outcome = state
        .webhook_service
        .trigger(token, delivery, parse_json_body(&body)?)
        .await?;
    if outcome.duplicate {
        return Ok((StatusCode::OK, Json(outcome)));
    }
    state.orchestrator.start(outcome.task.id);
    Ok((StatusCode::ACCEPTED, Json(outcome)))
}

fn header_str<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers.get(name).and_then(|value| value.to_str().ok())
}
