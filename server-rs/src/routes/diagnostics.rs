//! 本机诊断端点：只读聚合，远程设备不可访问。

use axum::extract::{Extension, State};
use axum::routing::get;
use axum::{Json, Router};

use crate::access::RemotePrincipal;
use crate::error::{AppError, AppResult};
use crate::services::diagnostics::DiagnosticsResponse;
use crate::AppState;

pub fn router() -> Router<AppState> {
    Router::new().route("/api/diagnostics", get(get_diagnostics))
}

async fn get_diagnostics(
    State(state): State<AppState>,
    principal: Option<Extension<RemotePrincipal>>,
) -> AppResult<Json<DiagnosticsResponse>> {
    // 诊断包含数据库路径与容量，只对本机主令牌开放。
    if matches!(
        principal,
        Some(Extension(RemotePrincipal::Device(_)))
    ) {
        return Err(AppError::forbidden("诊断信息仅本机可访问"));
    }
    let remote = state
        .remote_server
        .as_deref()
        .map(|server| server.status());
    let snapshot = state.diagnostics_service.snapshot(remote).await?;
    Ok(Json(snapshot))
}
