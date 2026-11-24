//! 任务薄路由：房间任务列表/创建、受控状态流转与任务 worktree 操作。

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, patch, post};
use axum::{Json, Router};

use crate::domain::task::Task;
use crate::error::AppResult;
use crate::routes::parse_json_body;
use crate::services::worktrees::WorktreeStatus;
use crate::AppState;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/rooms/{id}/tasks", get(list_tasks).post(create_task))
        .route("/api/tasks/{id}", patch(update_task))
        .route("/api/tasks/{id}/status", patch(transition_task))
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
