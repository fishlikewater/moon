//! 首次使用引导路由：完成度快照与示例房间创建。
//!
//! 计数与房间规则都在 service 层；这里只做状态转发。

use axum::extract::State;
use axum::routing::{get, post};
use axum::{Json, Router};

use crate::domain::onboarding::OnboardingStatus;
use crate::domain::room::Room;
use crate::error::AppResult;
use crate::AppState;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/onboarding/status", get(status))
        .route("/api/onboarding/sample-room", post(create_sample_room))
}

async fn status(State(state): State<AppState>) -> AppResult<Json<OnboardingStatus>> {
    Ok(Json(state.onboarding_service.status().await?))
}

async fn create_sample_room(State(state): State<AppState>) -> AppResult<Json<Room>> {
    Ok(Json(state.onboarding_service.create_sample_room().await?))
}
