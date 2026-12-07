//! 消息路由：发送返回 202，智能体回复经 WebSocket 推送。
//!
//! `POST /api/rooms/{id}/messages/cleanup` 同步清理聊天窗口历史，
//! 返回物理删除数与窗口隐藏数；任务/讨论/委派消息行保留在库中。

use std::collections::HashMap;

use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use serde::Serialize;

use crate::domain::message::{
    Message, MessageCleanupPreview, MessageCleanupResult, MessageReaction, ThreadMessages,
};
use crate::domain::suggestion::RoomSuggestion;
use crate::error::{AppError, AppResult};
use crate::routes::parse_json_body;
use crate::services::chat::HandleUserMessageResult;
use crate::AppState;

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/rooms/{id}/messages",
            get(list_messages).post(post_message),
        )
        .route("/api/rooms/{id}/messages/cleanup", post(cleanup_history))
        .route(
            "/api/rooms/{id}/messages/cleanup/preview",
            get(preview_cleanup),
        )
        .route("/api/rooms/{id}/suggestion", get(get_suggestion))
        .route(
            "/api/rooms/{id}/messages/{message_id}/thread",
            get(get_thread),
        )
        .route(
            "/api/rooms/{id}/messages/{message_id}",
            delete(delete_message),
        )
        .route(
            "/api/rooms/{id}/messages/{message_id}/restore",
            post(restore_message),
        )
        .route(
            "/api/rooms/{id}/messages/{message_id}/reactions",
            post(toggle_reaction),
        )
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ReactionListResponse {
    reactions: Vec<MessageReaction>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SuggestionResponse {
    /// 内存中当前建议；没有生成过或已被新运行取代时为 null。
    suggestion: Option<RoomSuggestion>,
}

async fn list_messages(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> AppResult<Json<Vec<Message>>> {
    Ok(Json(state.chat.list_messages(&id).await?))
}

async fn post_message(
    State(state): State<AppState>,
    Path(id): Path<String>,
    body: Bytes,
) -> AppResult<(StatusCode, Json<HandleUserMessageResult>)> {
    let result = state
        .chat
        .handle_user_message(&id, parse_json_body(&body)?)
        .await?;
    // 幂等重放没有新建消息，也没有重新入队，用 200 与 202 区分。
    let status = if result.idempotent_replay {
        StatusCode::OK
    } else {
        StatusCode::ACCEPTED
    };
    Ok((status, Json(result)))
}

async fn get_suggestion(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> AppResult<Json<SuggestionResponse>> {
    let room_id = id
        .parse::<i64>()
        .map_err(|_| AppError::validation("房间 id 必须是整数"))?;
    if state.room_store.get_by_id(room_id).await?.is_none() {
        return Err(AppError::not_found(format!("房间不存在：{room_id}")));
    }
    Ok(Json(SuggestionResponse {
        suggestion: state.suggestions.current(room_id).await,
    }))
}

async fn cleanup_history(
    State(state): State<AppState>,
    Path(id): Path<String>,
    body: Bytes,
) -> AppResult<Json<MessageCleanupResult>> {
    Ok(Json(
        state
            .history_service
            .cleanup(&id, &parse_json_body(&body)?)
            .await?,
    ))
}

async fn preview_cleanup(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
) -> AppResult<Json<MessageCleanupPreview>> {
    let keep_recent = match query.get("keepRecent") {
        Some(raw) => raw
            .parse::<i64>()
            .map_err(|_| AppError::validation("keepRecent 必须是整数"))?,
        None => 0,
    };
    Ok(Json(
        state.history_service.preview(&id, keep_recent).await?,
    ))
}

async fn get_thread(
    State(state): State<AppState>,
    Path((id, message_id)): Path<(String, String)>,
) -> AppResult<Json<ThreadMessages>> {
    Ok(Json(state.chat.get_thread(&id, &message_id).await?))
}

async fn delete_message(
    State(state): State<AppState>,
    Path((id, message_id)): Path<(String, String)>,
) -> AppResult<Json<Message>> {
    Ok(Json(
        state.chat.soft_delete_message(&id, &message_id).await?,
    ))
}

async fn restore_message(
    State(state): State<AppState>,
    Path((id, message_id)): Path<(String, String)>,
) -> AppResult<Json<Message>> {
    Ok(Json(
        state.chat.restore_message(&id, &message_id).await?,
    ))
}

async fn toggle_reaction(
    State(state): State<AppState>,
    Path((id, message_id)): Path<(String, String)>,
    body: Bytes,
) -> AppResult<Json<ReactionListResponse>> {
    let reactions = state
        .reaction_service
        .toggle(&id, &message_id, &parse_json_body(&body)?)
        .await?;
    Ok(Json(ReactionListResponse { reactions }))
}
