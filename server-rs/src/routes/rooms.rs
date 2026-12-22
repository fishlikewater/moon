//! 房间、成员与会话路由。

use std::collections::HashMap;

use axum::body::Bytes;
use axum::extract::{Extension, Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};

use crate::access::RemotePrincipal;
use crate::domain::room::{ArchivedFilter, ReadState, Room, RoomOverview, RoomType};
use crate::domain::run::ContextPreview;
use crate::domain::session::{AgentSession, RoomMemberSessionSettings, RoomSessionsResponse};
use crate::error::{AppError, AppResult};
use crate::queue::{QueueCancelError, QueueJob, QueueMoveDirection, QueueSnapshot};
use crate::routes::parse_json_body;
use crate::services::{parse_id_label, value_to_id_string};
use crate::AppState;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/rooms", get(list_rooms).post(create_room))
        .route("/api/rooms/overview", get(list_overview))
        .route(
            "/api/rooms/{id}",
            get(get_room).patch(update_room).delete(delete_room),
        )
        .route("/api/rooms/{id}/members", post(add_member))
        .route(
            "/api/rooms/{id}/members/{agent_id}",
            delete(remove_member),
        )
        .route("/api/rooms/{id}/sessions", get(list_sessions))
        .route("/api/rooms/{id}/context", get(context_preview))
        .route("/api/rooms/{id}/archive", post(archive_room))
        .route("/api/rooms/{id}/restore", post(restore_room))
        .route(
            "/api/rooms/{id}/read-state",
            get(get_read_state).patch(patch_read_state),
        )
        .route("/api/rooms/{id}/queue", get(get_queue))
        .route(
            "/api/rooms/{id}/queue/pause",
            put(set_queue_paused),
        )
        .route("/api/rooms/{id}/queue/step", post(step_queue))
        .route("/api/rooms/{id}/queue/stop-all", post(stop_all_queue))
        .route(
            "/api/rooms/{id}/queue/{job_id}",
            delete(cancel_queue_job).patch(edit_queue_job),
        )
        .route(
            "/api/rooms/{id}/queue/{job_id}/promote",
            post(promote_queue_job),
        )
        .route(
            "/api/rooms/{id}/queue/{job_id}/move",
            post(move_queue_job),
        )
        .route(
            "/api/rooms/{id}/members/{agent_id}/session-settings",
            put(set_reuse_session),
        )
        .route(
            "/api/rooms/{id}/sessions/{session_id}/archive",
            post(archive_session),
        )
        .route(
            "/api/rooms/{id}/sessions/{session_id}",
            delete(remove_session),
        )
}

/// 房间列表：默认只返回普通房间；`?kind=direct` 返回直聊房间。
async fn list_rooms(
    State(state): State<AppState>,
    Query(query): Query<HashMap<String, String>>,
) -> AppResult<Json<Vec<Room>>> {
    let room_type = match query.get("kind").map(String::as_str) {
        None | Some("group") => RoomType::Group,
        Some("direct") => RoomType::Direct,
        Some(other) => {
            return Err(AppError::validation(format!(
                "kind 必须是 group | direct：{other}"
            )))
        }
    };
    let archived = match query.get("archived").map(String::as_str) {
        None => ArchivedFilter::Active,
        Some(value) => ArchivedFilter::parse(value)
            .ok_or_else(|| AppError::validation("archived 必须是 0 | 1 | all"))?,
    };
    Ok(Json(
        state
            .room_service
            .list_filtered(room_type, archived)
            .await?,
    ))
}

/// 房间概览：一次返回状态阶梯、未读与交互计数；缺省 kind=group。
async fn list_overview(
    State(state): State<AppState>,
    Query(query): Query<HashMap<String, String>>,
) -> AppResult<Json<Vec<RoomOverview>>> {
    let room_type = match query.get("kind").map(String::as_str) {
        None | Some("group") => RoomType::Group,
        Some("direct") => RoomType::Direct,
        Some(other) => {
            return Err(AppError::validation(format!(
                "kind 必须是 group | direct：{other}"
            )))
        }
    };
    Ok(Json(state.room_service.overview(room_type).await?))
}

/// 单房间读取：归档房间仍可直接打开。
async fn get_room(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> AppResult<Json<Room>> {
    Ok(Json(state.room_service.get(&id).await?))
}

async fn create_room(
    State(state): State<AppState>,
    principal: Option<Extension<RemotePrincipal>>,
    body: Bytes,
) -> AppResult<(StatusCode, Json<Room>)> {
    let payload = parse_json_body(&body)?;
    forbid_operable_full(principal.as_ref(), &payload)?;
    let room = state.room_service.create(payload).await?;
    Ok((StatusCode::CREATED, Json(room)))
}

async fn update_room(
    State(state): State<AppState>,
    principal: Option<Extension<RemotePrincipal>>,
    Path(id): Path<String>,
    body: Bytes,
) -> AppResult<Json<Room>> {
    let payload = parse_json_body(&body)?;
    forbid_operable_full(principal.as_ref(), &payload)?;
    let permission_changed = payload.get("permissionMode").is_some();
    let room = state.room_service.update(&id, payload).await?;
    if permission_changed {
        state
            .interactions
            .apply_room_permission_mode(room.id, room.permission_mode)
            .await;
    }
    Ok(Json(room))
}

/// 可操作设备不能把房间切到 full；只读设备的写请求已在守卫拦截。
fn forbid_operable_full(
    principal: Option<&Extension<RemotePrincipal>>,
    payload: &serde_json::Value,
) -> AppResult<()> {
    let Some(Extension(principal)) = principal else {
        return Ok(());
    };
    let RemotePrincipal::Device(scope) = *principal else {
        return Ok(());
    };
    if !scope.is_full()
        && payload
            .get("permissionMode")
            .and_then(|value| value.as_str())
            == Some("full")
    {
        return Err(AppError::forbidden("当前设备权限不允许把房间切到完全访问"));
    }
    Ok(())
}

async fn delete_room(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> AppResult<StatusCode> {
    state.room_service.remove(&id).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn add_member(
    State(state): State<AppState>,
    Path(id): Path<String>,
    body: Bytes,
) -> AppResult<(StatusCode, Json<Room>)> {
    let payload = parse_json_body(&body)?;
    let agent_id = value_to_id_string(payload.get("agentId"));
    let room = state.room_service.add_member(&id, &agent_id).await?;
    Ok((StatusCode::CREATED, Json(room)))
}

async fn remove_member(
    State(state): State<AppState>,
    Path((id, agent_id)): Path<(String, String)>,
) -> AppResult<Json<Room>> {
    let room = state.room_service.remove_member(&id, &agent_id).await?;
    Ok(Json(room))
}

async fn list_sessions(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> AppResult<Json<RoomSessionsResponse>> {
    Ok(Json(state.session_service.list(&id).await?))
}

async fn archive_room(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> AppResult<Json<Room>> {
    Ok(Json(state.room_service.archive(&id).await?))
}

async fn restore_room(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> AppResult<Json<Room>> {
    Ok(Json(state.room_service.restore(&id).await?))
}

async fn get_read_state(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> AppResult<Json<ReadState>> {
    Ok(Json(state.room_service.read_state(&id).await?))
}

/// 只接受主线消息 id；seq 与未读数由服务端回填。
async fn patch_read_state(
    State(state): State<AppState>,
    Path(id): Path<String>,
    body: Bytes,
) -> AppResult<Json<ReadState>> {
    let payload = parse_json_body(&body)?;
    let message_id = payload
        .get("lastReadMessageId")
        .and_then(serde_json::Value::as_i64)
        .filter(|id| *id > 0)
        .ok_or_else(|| AppError::validation("lastReadMessageId 必须是正整数"))?;
    Ok(Json(
        state.room_service.mark_read_state(&id, message_id).await?,
    ))
}

async fn context_preview(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
) -> AppResult<Json<ContextPreview>> {
    Ok(Json(state.chat.context_preview(&id, &query).await?))
}

async fn get_queue(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> AppResult<Json<QueueSnapshot>> {
    let room_id = parse_id_label(&id, "房间")?;
    if state.room_store.get_by_id(room_id).await?.is_none() {
        return Err(AppError::not_found(format!("房间不存在：{room_id}")));
    }
    Ok(Json(state.queue.snapshot(room_id)))
}

async fn set_queue_paused(
    State(state): State<AppState>,
    Path(id): Path<String>,
    body: Bytes,
) -> AppResult<Json<QueueSnapshot>> {
    let room_id = parse_id_label(&id, "房间")?;
    if state.room_store.get_by_id(room_id).await?.is_none() {
        return Err(AppError::not_found(format!("房间不存在：{room_id}")));
    }
    let body = parse_json_body(&body)?;
    let paused = body
        .get("paused")
        .and_then(serde_json::Value::as_bool)
        .ok_or_else(|| AppError::validation("paused 必须是布尔值"))?;
    Ok(Json(state.queue.set_paused(room_id, paused).await?))
}

async fn cancel_queue_job(
    State(state): State<AppState>,
    Path((id, job_id)): Path<(String, String)>,
) -> AppResult<StatusCode> {
    let room_id = parse_id_label(&id, "房间")?;
    if state.room_store.get_by_id(room_id).await?.is_none() {
        return Err(AppError::not_found(format!("房间不存在：{room_id}")));
    }
    let job_id = parse_id_label(&job_id, "队列任务")? as u64;
    match state.queue.cancel(room_id, job_id).await {
        Ok(()) => Ok(StatusCode::NO_CONTENT),
        Err(QueueCancelError::NotFound) => Err(AppError::not_found(format!(
            "队列任务不存在：{job_id}"
        ))),
        Err(QueueCancelError::Running) => {
            Err(AppError::constraint("该任务已开始运行，不能从队列取消"))
        }
        Err(QueueCancelError::NotCancelable) => Err(AppError::constraint(
            "该任务类型不支持队列取消，请使用对应的停止入口",
        )),
    }
}

/// 编辑排队中的用户消息；只同步纯文本正文与队列指令。
async fn edit_queue_job(
    State(state): State<AppState>,
    Path((id, job_id)): Path<(String, String)>,
    body: Bytes,
) -> AppResult<Json<QueueJob>> {
    let room_id = parse_id_label(&id, "房间")?;
    if state.room_store.get_by_id(room_id).await?.is_none() {
        return Err(AppError::not_found(format!("房间不存在：{room_id}")));
    }
    let job_id = parse_id_label(&job_id, "队列任务")? as u64;
    let body = parse_json_body(&body)?;
    let content = body
        .get("content")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| AppError::validation("content 必须是字符串"))?;
    Ok(Json(
        state
            .chat
            .update_queued_message(room_id, job_id, content)
            .await?,
    ))
}

/// 把排队中的聊天/主持人任务移到队首。
async fn promote_queue_job(
    State(state): State<AppState>,
    Path((id, job_id)): Path<(String, String)>,
) -> AppResult<Json<QueueSnapshot>> {
    let room_id = parse_id_label(&id, "房间")?;
    if state.room_store.get_by_id(room_id).await?.is_none() {
        return Err(AppError::not_found(format!("房间不存在：{room_id}")));
    }
    let job_id = parse_id_label(&job_id, "队列任务")? as u64;
    Ok(Json(
        state.chat.promote_queued_job(room_id, job_id).await?,
    ))
}

/// 继续下一位：暂停状态下只放行一条任务。
async fn step_queue(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> AppResult<Json<QueueSnapshot>> {
    let room_id = parse_id_label(&id, "房间")?;
    if state.room_store.get_by_id(room_id).await?.is_none() {
        return Err(AppError::not_found(format!("房间不存在：{room_id}")));
    }
    Ok(Json(state.queue.step(room_id).await?))
}

/// 停止全部：取消本房间活动运行、清空等待队列并取消暂停。
async fn stop_all_queue(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> AppResult<Json<QueueSnapshot>> {
    let room_id = parse_id_label(&id, "房间")?;
    if state.room_store.get_by_id(room_id).await?.is_none() {
        return Err(AppError::not_found(format!("房间不存在：{room_id}")));
    }
    Ok(Json(state.chat.stop_room_queue(room_id).await?))
}

/// 等待任务上移/下移一位。
async fn move_queue_job(
    State(state): State<AppState>,
    Path((id, job_id)): Path<(String, String)>,
    body: Bytes,
) -> AppResult<Json<QueueSnapshot>> {
    let room_id = parse_id_label(&id, "房间")?;
    if state.room_store.get_by_id(room_id).await?.is_none() {
        return Err(AppError::not_found(format!("房间不存在：{room_id}")));
    }
    let job_id = parse_id_label(&job_id, "队列任务")? as u64;
    let body = parse_json_body(&body)?;
    let direction = body
        .get("direction")
        .and_then(serde_json::Value::as_str)
        .and_then(QueueMoveDirection::parse)
        .ok_or_else(|| AppError::validation("direction 必须是 up | down"))?;
    Ok(Json(
        state
            .chat
            .move_queued_job(room_id, job_id, direction)
            .await?,
    ))
}

async fn set_reuse_session(
    State(state): State<AppState>,
    Path((id, agent_id)): Path<(String, String)>,
    body: Bytes,
) -> AppResult<Json<RoomMemberSessionSettings>> {
    let settings = state
        .session_service
        .set_reuse_session(&id, &agent_id, parse_json_body(&body)?)
        .await?;
    Ok(Json(settings))
}

async fn archive_session(
    State(state): State<AppState>,
    Path((id, session_id)): Path<(String, String)>,
) -> AppResult<Json<AgentSession>> {
    Ok(Json(
        state.session_service.archive(&id, &session_id).await?,
    ))
}

async fn remove_session(
    State(state): State<AppState>,
    Path((id, session_id)): Path<(String, String)>,
) -> AppResult<StatusCode> {
    state.session_service.remove(&id, &session_id).await?;
    Ok(StatusCode::NO_CONTENT)
}
