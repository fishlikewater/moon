//! 房间技能清单、按名读取与删除路由。

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};

use crate::error::AppResult;
use crate::services::parse_id;
use crate::services::skills::{self, RoomSkills, SkillContent};
use crate::AppState;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/rooms/{id}/skills", get(list_skills))
        .route(
            "/api/rooms/{id}/skills/{name}",
            get(read_skill).delete(delete_skill),
        )
}

async fn list_skills(
    State(state): State<AppState>,
    Path(raw_room_id): Path<String>,
) -> AppResult<Json<RoomSkills>> {
    let room_id = parse_id(&raw_room_id)?;
    Ok(Json(
        skills::list_room_skills(&state.room_store, room_id).await?,
    ))
}

async fn read_skill(
    State(state): State<AppState>,
    Path((raw_room_id, name)): Path<(String, String)>,
) -> AppResult<Json<SkillContent>> {
    let room_id = parse_id(&raw_room_id)?;
    Ok(Json(
        skills::read_room_skill(&state.room_store, room_id, &name).await?,
    ))
}

async fn delete_skill(
    State(state): State<AppState>,
    Path((raw_room_id, name)): Path<(String, String)>,
) -> AppResult<StatusCode> {
    let room_id = parse_id(&raw_room_id)?;
    skills::delete_room_skill(&state.room_store, room_id, &name).await?;
    Ok(StatusCode::NO_CONTENT)
}
