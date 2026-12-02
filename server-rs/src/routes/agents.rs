//! 智能体路由。

use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{get, patch};
use axum::{Json, Router};
use serde::Deserialize;

use crate::domain::agent::Agent;
use crate::domain::room::Room;
use crate::domain::routine::AgentRoutine;
use crate::error::{AppError, AppResult};
use crate::routes::parse_json_body;
use crate::services::agents::AgentSkills;
use crate::AppState;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/agents", get(list_agents).post(create_agent))
        .route(
            "/api/agents/{id}",
            patch(update_agent).delete(delete_agent),
        )
        .route(
            "/api/agents/{id}/skills",
            get(get_agent_skills).put(update_agent_skills),
        )
        .route(
            "/api/agents/{id}/direct-chat",
            get(get_direct_chat).post(create_direct_chat),
        )
        .route(
            "/api/agents/{id}/routines",
            get(list_routines).post(create_routine),
        )
        .route(
            "/api/agents/{id}/routines/{routine_id}",
            patch(update_routine).delete(delete_routine),
        )
}

async fn list_routines(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> AppResult<Json<Vec<AgentRoutine>>> {
    Ok(Json(state.routine_service.list(&id).await?))
}

async fn create_routine(
    State(state): State<AppState>,
    Path(id): Path<String>,
    body: Bytes,
) -> AppResult<(StatusCode, Json<AgentRoutine>)> {
    let routine = state
        .routine_service
        .create(&id, parse_json_body(&body)?)
        .await?;
    Ok((StatusCode::CREATED, Json(routine)))
}

async fn update_routine(
    State(state): State<AppState>,
    Path((id, routine_id)): Path<(String, String)>,
    body: Bytes,
) -> AppResult<Json<AgentRoutine>> {
    let routine = state
        .routine_service
        .update(&id, &routine_id, parse_json_body(&body)?)
        .await?;
    Ok(Json(routine))
}

async fn delete_routine(
    State(state): State<AppState>,
    Path((id, routine_id)): Path<(String, String)>,
) -> AppResult<StatusCode> {
    state.routine_service.delete(&id, &routine_id).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AgentSkillsQuery {
    room_id: Option<String>,
}

/// 只读查询：智能体已有直聊时返回房间，否则 404（渲染路径不产生写操作）。
async fn get_direct_chat(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> AppResult<Json<Room>> {
    let Some(room) = state.room_service.get_direct_chat(&id).await? else {
        return Err(crate::error::AppError::not_found("该智能体还没有直聊"));
    };
    Ok(Json(room))
}

/// 幂等创建：已存在返回 200，新建返回 201。
async fn create_direct_chat(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> AppResult<(StatusCode, Json<Room>)> {
    let (room, created) = state.room_service.ensure_direct_chat(&id).await?;
    Ok((
        if created {
            StatusCode::CREATED
        } else {
            StatusCode::OK
        },
        Json(room),
    ))
}

async fn list_agents(State(state): State<AppState>) -> AppResult<Json<Vec<Agent>>> {
    Ok(Json(state.agent_service.list().await?))
}

async fn get_agent_skills(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<AgentSkillsQuery>,
) -> AppResult<Json<AgentSkills>> {
    let room_id = query
        .room_id
        .ok_or_else(|| AppError::validation("缺少 roomId"))?;
    Ok(Json(state.agent_service.agent_skills(&id, &room_id).await?))
}

async fn update_agent_skills(
    State(state): State<AppState>,
    Path(id): Path<String>,
    body: Bytes,
) -> AppResult<Json<Agent>> {
    let agent = state
        .agent_service
        .update_skills(&id, parse_json_body(&body)?)
        .await?;
    Ok(Json(agent))
}

async fn create_agent(
    State(state): State<AppState>,
    body: Bytes,
) -> AppResult<(StatusCode, Json<Agent>)> {
    let agent = state
        .agent_service
        .create(parse_json_body(&body)?)
        .await?;
    Ok((StatusCode::CREATED, Json(agent)))
}

async fn update_agent(
    State(state): State<AppState>,
    Path(id): Path<String>,
    body: Bytes,
) -> AppResult<Json<Agent>> {
    let agent = state
        .agent_service
        .update(&id, parse_json_body(&body)?)
        .await?;
    Ok(Json(agent))
}

async fn delete_agent(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> AppResult<StatusCode> {
    state.agent_service.delete(&id).await?;
    Ok(StatusCode::NO_CONTENT)
}
