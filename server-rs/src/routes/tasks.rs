//! 任务薄路由：房间任务列表/创建、受控状态流转、worktree 与话题订阅。

use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{get, patch, post};
use axum::{Json, Router};
use serde::Deserialize;

use crate::domain::task::{Task, TaskSubscription};
use crate::error::{AppError, AppResult};
use crate::routes::parse_json_body;
use crate::services::parse_id;
use crate::services::worktrees::WorktreeStatus;
use crate::store::{MessageStore, TaskStore};
use crate::AppState;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/rooms/{id}/tasks", get(list_tasks).post(create_task))
        .route(
            "/api/rooms/{id}/task-subscriptions",
            get(list_thread_subscriptions),
        )
        .route("/api/tasks/{id}", patch(update_task))
        .route("/api/tasks/{id}/status", patch(transition_task))
        .route(
            "/api/tasks/{id}/subscriptions",
            get(list_task_subscriptions).post(subscribe_thread),
        )
        .route(
            "/api/tasks/{id}/subscriptions/{thread_root_id}",
            axum::routing::delete(unsubscribe_thread),
        )
        .route(
            "/api/tasks/{id}/worktree",
            get(get_worktree).delete(cleanup_worktree),
        )
        .route("/api/tasks/{id}/worktree/merge", post(merge_worktree))
}

/// 任务 worktree 状态；未启用时 `exists=false`，由前端展示原因。
async fn get_worktree(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> AppResult<Json<WorktreeStatus>> {
    Ok(Json(state.task_service.worktree_status(&id).await?))
}

/// 合并任务分支；冲突、运行中或未启用返回 409。
async fn merge_worktree(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> AppResult<Json<serde_json::Value>> {
    state.task_service.merge_worktree(&id).await?;
    Ok(Json(serde_json::json!({ "merged": true })))
}

/// 清理任务 worktree 与分支；任务字段同时清空。
async fn cleanup_worktree(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> AppResult<Json<serde_json::Value>> {
    state.task_service.cleanup_worktree(&id).await?;
    Ok(Json(serde_json::json!({ "removed": true })))
}

async fn list_tasks(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> AppResult<Json<Vec<Task>>> {
    Ok(Json(state.task_service.list_by_room(&id).await?))
}

async fn create_task(
    State(state): State<AppState>,
    Path(id): Path<String>,
    body: Bytes,
) -> AppResult<(StatusCode, Json<Task>)> {
    let task = state
        .task_service
        .create(&id, parse_json_body(&body)?)
        .await?;
    Ok((StatusCode::CREATED, Json(task)))
}

async fn transition_task(
    State(state): State<AppState>,
    Path(id): Path<String>,
    body: Bytes,
) -> AppResult<Json<Task>> {
    Ok(Json(
        state
            .task_service
            .transition(&id, parse_json_body(&body)?)
            .await?,
    ))
}

async fn update_task(
    State(state): State<AppState>,
    Path(id): Path<String>,
    body: Bytes,
) -> AppResult<Json<Task>> {
    Ok(Json(
        state
            .task_service
            .update(&id, parse_json_body(&body)?)
            .await?,
    ))
}

#[derive(Debug, Deserialize)]
struct SubscribeThreadInput {
    #[serde(rename = "threadRootId")]
    thread_root_id: i64,
}

#[derive(Debug, Deserialize)]
struct ThreadSubscriptionQuery {
    #[serde(rename = "threadRootId")]
    thread_root_id: Option<i64>,
}

async fn subscribe_thread(
    State(state): State<AppState>,
    Path(id): Path<String>,
    body: Bytes,
) -> AppResult<Json<TaskSubscription>> {
    let task_id = parse_id(&id)?;
    let task = require_task(&state, task_id).await?;
    let input: SubscribeThreadInput = serde_json::from_value(parse_json_body(&body)?)
        .map_err(|_| AppError::validation("threadRootId 必须是正整数"))?;
    if input.thread_root_id <= 0 {
        return Err(AppError::validation("threadRootId 必须是正整数"));
    }
    require_thread_root(&state, task.room_id, input.thread_root_id).await?;
    let subscription = TaskStore::new(state.db.clone())
        .subscribe_thread(task_id, input.thread_root_id)
        .await?;
    Ok(Json(subscription))
}

async fn unsubscribe_thread(
    State(state): State<AppState>,
    Path((id, thread_root_id)): Path<(String, String)>,
) -> AppResult<Json<serde_json::Value>> {
    let task_id = parse_id(&id)?;
    require_task(&state, task_id).await?;
    let thread_root_id = parse_id(&thread_root_id)?;
    let removed = TaskStore::new(state.db.clone())
        .unsubscribe_thread(task_id, thread_root_id)
        .await?;
    Ok(Json(serde_json::json!({ "removed": removed })))
}

async fn list_task_subscriptions(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> AppResult<Json<Vec<TaskSubscription>>> {
    let task_id = parse_id(&id)?;
    require_task(&state, task_id).await?;
    Ok(Json(
        TaskStore::new(state.db.clone())
            .list_subscriptions(task_id)
            .await?,
    ))
}

async fn list_thread_subscriptions(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<ThreadSubscriptionQuery>,
) -> AppResult<Json<Vec<TaskSubscription>>> {
    let room_id = parse_id(&id)?;
    let thread_root_id = query
        .thread_root_id
        .filter(|id| *id > 0)
        .ok_or_else(|| AppError::validation("缺少 threadRootId"))?;
    if state.room_store.get_by_id(room_id).await?.is_none() {
        return Err(AppError::not_found(format!("房间不存在：{room_id}")));
    }
    require_thread_root(&state, room_id, thread_root_id).await?;
    Ok(Json(
        TaskStore::new(state.db.clone())
            .subscriptions_for_thread(thread_root_id)
            .await?,
    ))
}

async fn require_task(state: &AppState, task_id: i64) -> AppResult<Task> {
    TaskStore::new(state.db.clone())
        .get_by_id(task_id)
        .await?
        .ok_or_else(|| AppError::not_found(format!("任务不存在：{task_id}")))
}

async fn require_thread_root(
    state: &AppState,
    room_id: i64,
    thread_root_id: i64,
) -> AppResult<()> {
    let message = MessageStore::new(state.db.clone())
        .get_by_id(thread_root_id)
        .await?
        .filter(|message| message.room_id == room_id && message.deleted_at.is_none())
        .filter(|message| message.thread_root_id.is_none())
        .ok_or_else(|| AppError::validation("话题根消息不存在或不是同房间根消息"))?;
    let _ = message;
    Ok(())
}
